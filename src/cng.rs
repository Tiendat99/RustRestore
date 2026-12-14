use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::atomic::{compiler_fence, Ordering};

use anyhow::{bail, Context, Result};
use windows_sys::Win32::Foundation::{LocalFree, NTSTATUS};
use windows_sys::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
    BCryptGetProperty, BCryptHashData, BCryptOpenAlgorithmProvider, CryptProtectData,
    CryptUnprotectData, BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_OBJECT_LENGTH,
    BCRYPT_SHA256_ALGORITHM, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::win::to_wide;

pub fn nt_ok(status: NTSTATUS, op: &str) -> Result<()> {
    if status >= 0 {
        Ok(())
    } else {
        bail!("{op} failed (NTSTATUS 0x{:08X})", status as u32);
    }
}

pub fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` points to a valid mutable element of `buf`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

pub fn zeroize_string(s: &mut String) {
    // SAFETY: Overwriting the full allocated capacity `0..cap` with `0u8` leaves valid NUL bytes
    // across both active text and spare capacity before `clear()` resets `len` to 0.
    unsafe {
        let vec = s.as_mut_vec();
        let cap = vec.capacity();
        let ptr = vec.as_mut_ptr();
        for i in 0..cap {
            std::ptr::write_volatile(ptr.add(i), 0);
        }
    }
    compiler_fence(Ordering::SeqCst);
    s.clear();
}

struct LocalAllocGuard {
    ptr: *mut u8,
    len: usize,
    zeroize: bool,
}

impl Drop for LocalAllocGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was returned by DPAPI (`LocalAlloc`) and `len` matches `cbData`.
            unsafe {
                if self.zeroize && self.len > 0 {
                    zeroize_bytes(std::slice::from_raw_parts_mut(self.ptr, self.len));
                }
                LocalFree(self.ptr.cast());
            }
        }
    }
}

/// Wrapper for sensitive text that scrubs its heap buffer on drop.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(s: String) -> Self {
        Self(s)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretString(***)")
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        zeroize_string(&mut self.0);
    }
}

pub struct AlgGuard(pub BCRYPT_ALG_HANDLE);
impl Drop for AlgGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was opened by `BCryptOpenAlgorithmProvider` and has not been closed yet.
            unsafe {
                BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }
}

pub struct HashGuard(pub BCRYPT_HASH_HANDLE);
impl Drop for HashGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was created by `BCryptCreateHash` and has not been destroyed yet.
            unsafe {
                BCryptDestroyHash(self.0);
            }
        }
    }
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let file = File::open(path)
        .with_context(|| format!("Failed to open {} for SHA-256", path.display()))?;
    let mut reader = BufReader::new(file);

    let mut alg_raw: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
    // SAFETY: Standard CNG algorithm provider initialization with null-terminated constant.
    nt_ok(
        unsafe {
            BCryptOpenAlgorithmProvider(&mut alg_raw, BCRYPT_SHA256_ALGORITHM, std::ptr::null(), 0)
        },
        "BCryptOpenAlgorithmProvider(SHA256)",
    )?;
    let alg = AlgGuard(alg_raw);

    let mut obj_len: u32 = 0;
    let mut cb_res: u32 = 0;
    // SAFETY: `alg.0` is an open CNG SHA-256 algorithm handle and `obj_len` is a valid out buffer.
    nt_ok(
        unsafe {
            BCryptGetProperty(
                alg.0 as _,
                BCRYPT_OBJECT_LENGTH,
                (&mut obj_len as *mut u32).cast::<u8>(),
                std::mem::size_of::<u32>() as u32,
                &mut cb_res,
                0,
            )
        },
        "BCryptGetProperty(ObjectLength)",
    )?;

    let mut hash_obj = vec![0u8; obj_len as usize];
    let mut hash_raw: BCRYPT_HASH_HANDLE = std::ptr::null_mut();
    // SAFETY: `hash_obj` remains alive for the lifetime of `HashGuard`, which is dropped before `hash_obj`.
    nt_ok(
        unsafe {
            BCryptCreateHash(
                alg.0,
                &mut hash_raw,
                hash_obj.as_mut_ptr(),
                obj_len,
                std::ptr::null(),
                0,
                0,
            )
        },
        "BCryptCreateHash(SHA256)",
    )?;
    let hash = HashGuard(hash_raw);

    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        // SAFETY: `hash.0` is valid and `buf[..n]` is initialized.
        nt_ok(
            unsafe { BCryptHashData(hash.0, buf.as_ptr(), n as u32, 0) },
            "BCryptHashData",
        )?;
    }

    let mut digest = [0u8; 32];
    // SAFETY: `digest` is 32 bytes, matching SHA-256 digest length.
    nt_ok(
        unsafe { BCryptFinishHash(hash.0, digest.as_mut_ptr(), digest.len() as u32, 0) },
        "BCryptFinishHash",
    )?;

    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

/// Protect a secret UTF-8 string using current-user Windows DPAPI and encode as Base64.
pub fn dpapi_protect_str(secret: &str) -> Result<String> {
    if secret.is_empty() {
        bail!("Cannot DPAPI-protect empty secret");
    }
    let mut raw = secret.as_bytes().to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: raw.len() as u32,
        pbData: raw.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let desc = to_wide("RustRestoreAutoBackup");
    // SAFETY: `in_blob` points to `raw`, `out_blob` receives a `LocalAlloc`-allocated buffer freed by `_guard`.
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            desc.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    zeroize_bytes(&mut raw);
    if ok == 0 || out_blob.pbData.is_null() {
        bail!("CryptProtectData failed");
    }
    let _guard = LocalAllocGuard {
        ptr: out_blob.pbData,
        len: out_blob.cbData as usize,
        zeroize: false,
    };
    // SAFETY: `out_blob.pbData` is valid for `out_blob.cbData` bytes until `_guard` drops.
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    Ok(b64_encode(slice))
}

/// Unprotect a Base64-encoded Windows DPAPI blob back into a `SecretString`.
pub fn dpapi_unprotect_str(encoded: &str) -> Result<SecretString> {
    let mut cipher = b64_decode(encoded).context("Invalid Base64 DPAPI blob")?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: `in_blob` points to `cipher`; `out_blob` receives a `LocalAlloc` plaintext buffer.
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    zeroize_bytes(&mut cipher);
    if ok == 0 || out_blob.pbData.is_null() {
        bail!("CryptUnprotectData failed");
    }
    let _guard = LocalAllocGuard {
        ptr: out_blob.pbData,
        len: out_blob.cbData as usize,
        zeroize: true,
    };
    // SAFETY: `out_blob.pbData` is valid for `out_blob.cbData` bytes; `_guard` zeroizes and frees it.
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    match String::from_utf8(slice.to_vec()) {
        Ok(text) => Ok(SecretString::new(text)),
        Err(err) => {
            let mut bad_bytes = err.into_bytes();
            zeroize_bytes(&mut bad_bytes);
            bail!("DPAPI payload is not UTF-8")
        }
    }
}

const B64_ALPHA: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHA[(n >> 18) & 0x3F] as char);
        out.push(B64_ALPHA[(n >> 12) & 0x3F] as char);
        out.push(if chunk.len() > 1 {
            B64_ALPHA[(n >> 6) & 0x3F] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_ALPHA[n & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

pub fn b64_decode(raw: &str) -> Result<Vec<u8>> {
    let clean: Vec<u8> = raw.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        bail!("Invalid Base64 length");
    }
    let val = |b: u8| -> Result<u8> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => bail!("Invalid Base64 character"),
        }
    };
    let chunks = clean.as_chunks::<4>().0;
    let chunk_count = chunks.len();
    let mut out = Vec::with_capacity(chunk_count * 3);
    for (idx, chunk) in chunks.iter().enumerate() {
        let pad = usize::from(chunk[2] == b'=') + usize::from(chunk[3] == b'=');
        if chunk[0] == b'='
            || chunk[1] == b'='
            || (chunk[2] == b'=' && chunk[3] != b'=')
            || (pad > 0 && idx + 1 != chunk_count)
        {
            bail!("Invalid Base64 padding");
        }
        let v0 = val(chunk[0])? as u32;
        let v1 = val(chunk[1])? as u32;
        let v2 = if chunk[2] == b'=' {
            0
        } else {
            val(chunk[2])? as u32
        };
        let v3 = if chunk[3] == b'=' {
            0
        } else {
            val(chunk[3])? as u32
        };
        let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        if (pad == 1 && (n & 0xFF) != 0) || (pad == 2 && (n & 0xFFFF) != 0) {
            bail!("Non-canonical Base64 padding bits");
        }
        out.push(((n >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if pad == 0 {
            out.push((n & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_file_matches_standard_nist_vectors() {
        let base = std::env::temp_dir().join(format!("rr_cng_sha256_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&base);
        let empty = base.join("empty.bin");
        let abc = base.join("abc.bin");
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&abc, b"abc").unwrap();

        assert_eq!(
            sha256_file(&empty).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_file(&abc).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn base64_and_dpapi_roundtrip_work() {
        for sample in [
            b"".as_slice(),
            b"f",
            b"fo",
            b"foo",
            b"foobar",
            b"\x00\xff\x7f",
        ] {
            let enc = b64_encode(sample);
            let dec = b64_decode(&enc).unwrap();
            assert_eq!(dec, sample);
        }
        assert!(b64_decode("abc").is_err());
        assert!(b64_decode("ab=d").is_err());

        let secret = "P@ssw0rd!_TiếngViệt_2026";
        let blob = dpapi_protect_str(secret).unwrap();
        assert_ne!(blob, secret);
        let back = dpapi_unprotect_str(&blob).unwrap();
        assert_eq!(back.as_str(), secret);
        assert!(dpapi_protect_str("").is_err());
    }

    #[test]
    fn secret_string_debug_redacts_and_zeroize_clears_buffer() {
        let s = SecretString::new("top-secret-password".into());
        assert_eq!(format!("{s:?}"), "SecretString(***)");
        let mut raw = String::from("Sensitive123!");
        zeroize_string(&mut raw);
        assert!(raw.is_empty());
    }

    #[test]
    fn secret_string_clone_is_empty_and_zeroize_bytes_work() {
        let empty = SecretString::default();
        assert!(empty.as_str().is_empty());
        assert_eq!(empty.as_str(), "");

        let s1 = SecretString::new("AlphaSecret#99".into());
        assert!(!s1.as_str().is_empty());
        let s2 = s1.clone();
        assert_eq!(s2.as_str(), "AlphaSecret#99");
        assert_eq!(format!("{s2:?}"), "SecretString(***)");

        let mut empty_slice: [u8; 0] = [];
        zeroize_bytes(&mut empty_slice);

        let mut buf = vec![0xAAu8, 0x55, 0xFF, 0x01];
        zeroize_bytes(&mut buf);
        assert!(buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn sha256_file_multibuffer_and_missing_error() {
        let base = std::env::temp_dir().join(format!("rr_cng_multi_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        assert!(sha256_file(&base.join("does_not_exist.bin")).is_err());

        let big = base.join("big.bin");
        let payload: Vec<u8> = (0..300_000usize).map(|i| (i % 251) as u8).collect();
        std::fs::write(&big, &payload).unwrap();
        let h1 = sha256_file(&big).unwrap();
        let h2 = sha256_file(&big).unwrap();
        assert_eq!(h1.len(), 64);
        assert_eq!(h1, h2);
        assert!(h1.chars().all(|c| c.is_ascii_hexdigit()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn base64_lengths_whitespace_and_invalid_inputs() {
        for len in 0..=16usize {
            let input: Vec<u8> = (0..len).map(|i| (i * 19 + 7) as u8).collect();
            let enc = b64_encode(&input);
            let spaced = format!("  {enc}\r\n");
            assert_eq!(b64_decode(&spaced).unwrap(), input);
        }
        assert!(b64_decode("==== ").is_err());
        assert!(b64_decode("ab$=").is_err());
        assert!(b64_decode("a===").is_err());
        assert!(b64_decode("=abc").is_err());
        assert!(b64_decode("AA==AAAA").is_err());
        assert!(b64_decode("AB==").is_err());
        assert!(b64_decode("AAB=").is_err());
    }

    #[test]
    fn dpapi_unprotect_rejects_tampered_and_invalid_payloads() {
        assert!(dpapi_unprotect_str("").is_err());
        assert!(dpapi_unprotect_str("not-valid-base64!").is_err());
        let valid = dpapi_protect_str("SecretValue42").unwrap();
        let mut raw = b64_decode(&valid).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0x55;
        let corrupted = b64_encode(&raw);
        assert!(dpapi_unprotect_str(&corrupted).is_err());
    }

    #[test]
    fn nt_ok_maps_nonnegative_and_negative_statuses() {
        assert!(nt_ok(0, "ok_op").is_ok());
        assert!(nt_ok(1, "info_op").is_ok());
        let err = nt_ok(-1073741811_i32, "fail_op").unwrap_err().to_string();
        assert!(err.contains("fail_op") && err.contains("C000000D"));
    }
}
