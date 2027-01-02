use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER};
use windows_sys::Win32::Security::Cryptography::{
    BCryptDecrypt, BCryptDeriveKeyPBKDF2, BCryptDestroyKey, BCryptEncrypt, BCryptGenRandom,
    BCryptGenerateSymmetricKey, BCryptOpenAlgorithmProvider, BCryptSetProperty,
    BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_ALG_HANDLE_HMAC_FLAG,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
    BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALGORITHM, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};
use windows_sys::Win32::Storage::Compression::{
    CloseCompressor, CloseDecompressor, Compress, CreateCompressor, CreateDecompressor, Decompress,
    ResetCompressor, ResetDecompressor, COMPRESSOR_HANDLE, COMPRESS_ALGORITHM_MSZIP,
    DECOMPRESSOR_HANDLE,
};

use crate::cng::{nt_ok, zeroize_bytes, AlgGuard};
use crate::fs_ops::is_reparse_point;
use crate::win::{to_long_path, to_wide, validate_safe_rel_path, CancelToken};

pub const ENCRYPTED_ARCHIVE_FILE: &str = "snapshot.rrbak";
const FILE_MAGIC: &[u8; 8] = b"RRBAK002"; // legacy v2 (read-compatible; chunk AAD omits file header)
const FILE_MAGIC_V3: &[u8; 8] = b"RRBAK003"; // current v3 (binds full 44-byte header into chunk AAD)
const STREAM_MAGIC: &[u8; 8] = b"RRARC001";
const FILE_HEADER_LEN: usize = 44; // magic(8) + flags(4) + iterations(4) + salt(16) + base_nonce(12)
const HEADER_FLAGS_MSZIP_OPTIONAL: u32 = 1; // flags: per-chunk MSZIP optional
pub const PBKDF2_ITERATIONS: u32 = 600_000;
pub const MIN_PBKDF2_ITERATIONS: u32 = 100_000;
pub const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;
const CHUNK_MAX_PLAIN: usize = 4 * 1024 * 1024; // 4 MiB per authenticated chunk
const MAX_STORED_CHUNK: usize = CHUNK_MAX_PLAIN + 1024 * 1024;
const SKIP_TOP_FILES: &[&str] = &[
    "backup_manifest.json",
    "BACKUP_SUMMARY.txt",
    ENCRYPTED_ARCHIVE_FILE,
    "snapshot.rrbak.tmp",
    ".backup_in_progress",
    ".inc_staging",
    ".rr.lock",
];

#[derive(Debug, Default, Clone)]
pub struct ArchiveStats {
    pub files: usize,
    pub raw_bytes: u64,
    pub archive_bytes: u64,
}

fn random_bytes(buf: &mut [u8]) -> Result<()> {
    // SAFETY: `buf` is a mutable byte slice; `BCryptGenRandom` fills it via system RNG.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    nt_ok(status, "BCryptGenRandom")
}

struct KeyGuard(BCRYPT_KEY_HANDLE);
impl Drop for KeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was returned by `BCryptGenerateSymmetricKey` and not destroyed yet.
            unsafe {
                BCryptDestroyKey(self.0);
            }
        }
    }
}

struct CompressorGuard(COMPRESSOR_HANDLE);
impl CompressorGuard {
    fn create_mszip() -> Option<Self> {
        let mut handle: COMPRESSOR_HANDLE = std::ptr::null_mut();
        // SAFETY: Allocates an MSZIP compressor handle cleaned up on Drop.
        if unsafe { CreateCompressor(COMPRESS_ALGORITHM_MSZIP, std::ptr::null(), &mut handle) } == 0
        {
            return None;
        }
        Some(Self(handle))
    }

    fn compress(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if data.is_empty() || self.0.is_null() {
            return None;
        }
        // SAFETY: Resets internal MSZIP stream state before compressing an independent chunk.
        let _ = unsafe { ResetCompressor(self.0) };

        let mut needed: usize = 0;
        // SAFETY: Queries required output capacity with null destination buffer.
        let ok = unsafe {
            Compress(
                self.0,
                data.as_ptr().cast(),
                data.len(),
                std::ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        if ok == 0 && unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
        if needed == 0 {
            return None;
        }

        let mut out = vec![0u8; needed];
        let mut actual: usize = 0;
        // SAFETY: `out` has capacity `needed`; `actual` receives compressed byte count.
        if unsafe {
            Compress(
                self.0,
                data.as_ptr().cast(),
                data.len(),
                out.as_mut_ptr().cast(),
                out.len(),
                &mut actual,
            )
        } == 0
        {
            zeroize_bytes(&mut out);
            return None;
        }
        if actual >= data.len() {
            zeroize_bytes(&mut out);
            return None;
        }
        zeroize_bytes(&mut out[actual..]);
        out.truncate(actual);
        Some(out)
    }
}
impl Drop for CompressorGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was created by `CreateCompressor`.
            unsafe {
                CloseCompressor(self.0);
            }
        }
    }
}

struct DecompressorGuard(DECOMPRESSOR_HANDLE);
impl DecompressorGuard {
    fn create_mszip() -> Result<Self> {
        let mut handle: DECOMPRESSOR_HANDLE = std::ptr::null_mut();
        // SAFETY: Allocates an MSZIP decompressor handle cleaned up on Drop.
        if unsafe { CreateDecompressor(COMPRESS_ALGORITHM_MSZIP, std::ptr::null(), &mut handle) }
            == 0
        {
            bail!("CreateDecompressor failed (err {})", unsafe {
                GetLastError()
            });
        }
        Ok(Self(handle))
    }

    fn decompress(&mut self, data: &[u8], expected_len: usize) -> Result<Vec<u8>> {
        // SAFETY: Resets MSZIP decompressor state before decompressing an independent chunk.
        let _ = unsafe { ResetDecompressor(self.0) };
        let mut out = vec![0u8; expected_len];
        let mut actual: usize = 0;
        // SAFETY: `out` is sized to `expected_len`; `Decompress` validates stream bounds.
        if unsafe {
            Decompress(
                self.0,
                data.as_ptr().cast(),
                data.len(),
                out.as_mut_ptr().cast(),
                out.len(),
                &mut actual,
            )
        } == 0
        {
            zeroize_bytes(&mut out);
            bail!("Decompress failed (err {})", unsafe { GetLastError() });
        }
        if actual != expected_len {
            zeroize_bytes(&mut out);
            bail!("Decompressed size mismatch: expected {expected_len}, got {actual}");
        }
        Ok(out)
    }
}
impl Drop for DecompressorGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was created by `CreateDecompressor`.
            unsafe {
                CloseDecompressor(self.0);
            }
        }
    }
}

struct AesGcmKey {
    _alg: AlgGuard,
    key: KeyGuard,
}

impl AesGcmKey {
    fn derive(password: &str, salt: &[u8], iterations: u32) -> Result<Self> {
        let mut prf_alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
        // SAFETY: Opens SHA-256 HMAC algorithm provider for PBKDF2.
        nt_ok(
            unsafe {
                BCryptOpenAlgorithmProvider(
                    &mut prf_alg,
                    BCRYPT_SHA256_ALGORITHM,
                    std::ptr::null(),
                    BCRYPT_ALG_HANDLE_HMAC_FLAG,
                )
            },
            "BCryptOpenAlgorithmProvider(SHA256 HMAC)",
        )?;
        let _prf_guard = AlgGuard(prf_alg);

        let mut derived = [0u8; 32];
        let pw = password.as_bytes();
        // SAFETY: `prf_alg` is valid HMAC-SHA256 provider; `pw`, `salt`, and `derived` are valid slices.
        nt_ok(
            unsafe {
                BCryptDeriveKeyPBKDF2(
                    prf_alg,
                    pw.as_ptr(),
                    pw.len() as u32,
                    salt.as_ptr(),
                    salt.len() as u32,
                    u64::from(iterations),
                    derived.as_mut_ptr(),
                    derived.len() as u32,
                    0,
                )
            },
            "BCryptDeriveKeyPBKDF2",
        )?;

        let mut aes_alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
        // SAFETY: Opens AES provider for GCM encryption/decryption.
        if let Err(e) = nt_ok(
            unsafe {
                BCryptOpenAlgorithmProvider(&mut aes_alg, BCRYPT_AES_ALGORITHM, std::ptr::null(), 0)
            },
            "BCryptOpenAlgorithmProvider(AES)",
        ) {
            zeroize_bytes(&mut derived);
            return Err(e);
        }
        let alg_guard = AlgGuard(aes_alg);

        let chain_prop = to_wide("ChainingMode");
        let gcm_mode = to_wide("ChainingModeGCM");
        // SAFETY: `chain_prop` and `gcm_mode` are NUL-terminated UTF-16 strings.
        if let Err(e) = nt_ok(
            unsafe {
                BCryptSetProperty(
                    aes_alg,
                    chain_prop.as_ptr(),
                    gcm_mode.as_ptr() as *const u8,
                    (gcm_mode.len() * 2) as u32,
                    0,
                )
            },
            "BCryptSetProperty(ChainingModeGCM)",
        ) {
            zeroize_bytes(&mut derived);
            return Err(e);
        }

        let mut key_handle: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
        // SAFETY: `aes_alg` is configured in GCM mode; `derived` holds 256-bit key material.
        let gen_res = nt_ok(
            unsafe {
                BCryptGenerateSymmetricKey(
                    aes_alg,
                    &mut key_handle,
                    std::ptr::null_mut(),
                    0,
                    derived.as_ptr(),
                    derived.len() as u32,
                    0,
                )
            },
            "BCryptGenerateSymmetricKey",
        );
        zeroize_bytes(&mut derived);
        gen_res?;

        Ok(Self {
            _alg: alg_guard,
            key: KeyGuard(key_handle),
        })
    }

    fn encrypt_chunk(
        &self,
        nonce: &[u8; 12],
        aad: &[u8],
        plain: &[u8],
    ) -> Result<(Vec<u8>, [u8; 16])> {
        let mut nonce_buf = *nonce;
        let mut aad_buf = aad.to_vec();
        let mut tag = [0u8; 16];
        let mut out = vec![0u8; plain.len()];
        let mut written: u32 = 0;

        let mut auth_info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pbNonce: nonce_buf.as_mut_ptr(),
            cbNonce: nonce_buf.len() as u32,
            pbAuthData: if aad_buf.is_empty() {
                std::ptr::null_mut()
            } else {
                aad_buf.as_mut_ptr()
            },
            cbAuthData: aad_buf.len() as u32,
            pbTag: tag.as_mut_ptr(),
            cbTag: tag.len() as u32,
            pbMacContext: std::ptr::null_mut(),
            cbMacContext: 0,
            cbAAD: 0,
            cbData: 0,
            dwFlags: 0,
        };

        // SAFETY: `auth_info` points to stack/heap buffers live for the duration of `BCryptEncrypt`.
        nt_ok(
            unsafe {
                BCryptEncrypt(
                    self.key.0,
                    plain.as_ptr(),
                    plain.len() as u32,
                    (&mut auth_info as *mut BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast(),
                    std::ptr::null_mut(),
                    0,
                    out.as_mut_ptr(),
                    out.len() as u32,
                    &mut written,
                    0,
                )
            },
            "BCryptEncrypt(AES-GCM)",
        )?;
        out.truncate(written as usize);
        Ok((out, tag))
    }

    fn decrypt_chunk(
        &self,
        nonce: &[u8; 12],
        aad: &[u8],
        cipher: &[u8],
        tag: &[u8; 16],
    ) -> Result<Vec<u8>> {
        let mut nonce_buf = *nonce;
        let mut aad_buf = aad.to_vec();
        let mut tag_buf = *tag;
        let mut out = vec![0u8; cipher.len()];
        let mut written: u32 = 0;

        let mut auth_info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pbNonce: nonce_buf.as_mut_ptr(),
            cbNonce: nonce_buf.len() as u32,
            pbAuthData: if aad_buf.is_empty() {
                std::ptr::null_mut()
            } else {
                aad_buf.as_mut_ptr()
            },
            cbAuthData: aad_buf.len() as u32,
            pbTag: tag_buf.as_mut_ptr(),
            cbTag: tag_buf.len() as u32,
            pbMacContext: std::ptr::null_mut(),
            cbMacContext: 0,
            cbAAD: 0,
            cbData: 0,
            dwFlags: 0,
        };

        // SAFETY: `auth_info` points to valid nonce, AAD, and GCM tag buffers; `out` has `cipher.len()` bytes.
        let status = unsafe {
            BCryptDecrypt(
                self.key.0,
                cipher.as_ptr(),
                cipher.len() as u32,
                (&mut auth_info as *mut BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast(),
                std::ptr::null_mut(),
                0,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut written,
                0,
            )
        };
        if status < 0 {
            zeroize_bytes(&mut out);
            bail!("Invalid password or corrupted backup archive");
        }
        out.truncate(written as usize);
        Ok(out)
    }
}

fn derive_chunk_nonce(base: &[u8; 12], chunk_index: u64) -> [u8; 12] {
    let mut out = *base;
    let tail = u64::from_be_bytes([
        base[4], base[5], base[6], base[7], base[8], base[9], base[10], base[11],
    ]);
    out[4..12].copy_from_slice(&(tail ^ chunk_index).to_be_bytes());
    out
}

fn build_file_header(
    magic: &[u8; 8],
    flags: u32,
    iterations: u32,
    salt: &[u8; 16],
    base_nonce: &[u8; 12],
) -> [u8; FILE_HEADER_LEN] {
    let mut header = [0u8; FILE_HEADER_LEN];
    header[0..8].copy_from_slice(magic);
    header[8..12].copy_from_slice(&flags.to_le_bytes());
    header[12..16].copy_from_slice(&iterations.to_le_bytes());
    header[16..32].copy_from_slice(salt);
    header[32..44].copy_from_slice(base_nonce);
    header
}

fn build_chunk_aad(
    chunk_index: u64,
    is_final: u8,
    compressed: u8,
    plain_len: u32,
    stored_len: u32,
) -> [u8; 18] {
    let mut aad = [0u8; 18];
    aad[0..8].copy_from_slice(&chunk_index.to_le_bytes());
    aad[8] = is_final;
    aad[9] = compressed;
    aad[10..14].copy_from_slice(&plain_len.to_le_bytes());
    aad[14..18].copy_from_slice(&stored_len.to_le_bytes());
    aad
}

fn build_chunk_aad_v3(
    header: &[u8; FILE_HEADER_LEN],
    chunk_index: u64,
    is_final: u8,
    compressed: u8,
    plain_len: u32,
    stored_len: u32,
) -> [u8; FILE_HEADER_LEN + 18] {
    let mut aad = [0u8; FILE_HEADER_LEN + 18];
    aad[..FILE_HEADER_LEN].copy_from_slice(header);
    aad[FILE_HEADER_LEN..].copy_from_slice(&build_chunk_aad(
        chunk_index,
        is_final,
        compressed,
        plain_len,
        stored_len,
    ));
    aad
}

struct ZeroizeBufGuard<'a>(&'a mut [u8]);
impl Drop for ZeroizeBufGuard<'_> {
    fn drop(&mut self) {
        zeroize_bytes(self.0);
    }
}

struct ChunkEncryptWriter<W: Write> {
    inner: Option<W>,
    key: AesGcmKey,
    compressor: Option<CompressorGuard>,
    header_aad: Option<[u8; FILE_HEADER_LEN]>,
    base_nonce: [u8; 12],
    chunk_index: u64,
    buf: Vec<u8>,
}

impl<W: Write> Drop for ChunkEncryptWriter<W> {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.buf);
    }
}

impl<W: Write> ChunkEncryptWriter<W> {
    fn create_with_iterations(inner: W, password: &str, iterations: u32) -> Result<Self> {
        Self::create_inner(inner, password, iterations, true)
    }

    #[cfg(test)]
    fn create_legacy_v2_with_iterations(inner: W, password: &str, iterations: u32) -> Result<Self> {
        Self::create_inner(inner, password, iterations, false)
    }

    fn create_inner(mut inner: W, password: &str, iterations: u32, is_v3: bool) -> Result<Self> {
        if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&iterations) {
            bail!(
                "Invalid KDF iteration count {iterations} (must be {MIN_PBKDF2_ITERATIONS}..={MAX_PBKDF2_ITERATIONS})"
            );
        }
        let mut salt = [0u8; 16];
        let mut base_nonce = [0u8; 12];
        random_bytes(&mut salt)?;
        random_bytes(&mut base_nonce)?;

        let key = AesGcmKey::derive(password, &salt, iterations)?;
        let magic = if is_v3 { FILE_MAGIC_V3 } else { FILE_MAGIC };
        let header = build_file_header(
            magic,
            HEADER_FLAGS_MSZIP_OPTIONAL,
            iterations,
            &salt,
            &base_nonce,
        );
        inner.write_all(&header)?;

        Ok(Self {
            inner: Some(inner),
            key,
            compressor: CompressorGuard::create_mszip(),
            header_aad: if is_v3 { Some(header) } else { None },
            base_nonce,
            chunk_index: 0,
            buf: Vec::with_capacity(CHUNK_MAX_PLAIN),
        })
    }

    fn emit_chunk(&mut self, is_final: bool) -> Result<()> {
        let compressed_opt = self.compressor.as_mut().and_then(|c| c.compress(&self.buf));
        let (compressed_flag, mut owned_comp): (u8, Option<Vec<u8>>) = match compressed_opt {
            Some(c) => (1, Some(c)),
            None => (0, None),
        };
        let payload: &[u8] = owned_comp.as_deref().unwrap_or(&self.buf);

        let plain_len = self.buf.len() as u32;
        let stored_len = payload.len() as u32;
        let final_flag = u8::from(is_final);
        let nonce = derive_chunk_nonce(&self.base_nonce, self.chunk_index);
        let v2_aad;
        let v3_aad;
        let aad: &[u8] = match &self.header_aad {
            Some(hdr) => {
                v3_aad = build_chunk_aad_v3(
                    hdr,
                    self.chunk_index,
                    final_flag,
                    compressed_flag,
                    plain_len,
                    stored_len,
                );
                &v3_aad
            }
            None => {
                v2_aad = build_chunk_aad(
                    self.chunk_index,
                    final_flag,
                    compressed_flag,
                    plain_len,
                    stored_len,
                );
                &v2_aad
            }
        };
        let enc_res = self.key.encrypt_chunk(&nonce, aad, payload);
        if let Some(ref mut c) = owned_comp {
            zeroize_bytes(c);
        }
        let (cipher, tag) = enc_res?;

        let inner = self
            .inner
            .as_mut()
            .context("Archive writer already finished")?;
        inner.write_all(&[final_flag, compressed_flag])?;
        inner.write_all(&plain_len.to_le_bytes())?;
        inner.write_all(&stored_len.to_le_bytes())?;
        inner.write_all(&tag)?;
        inner.write_all(&cipher)?;

        self.chunk_index += 1;
        zeroize_bytes(&mut self.buf);
        self.buf.clear();
        Ok(())
    }

    fn finish(mut self) -> Result<W> {
        self.emit_chunk(true)?;
        let mut inner = self
            .inner
            .take()
            .context("Archive writer already finished")?;
        inner.flush()?;
        Ok(inner)
    }
}

impl<W: Write> Write for ChunkEncryptWriter<W> {
    fn write(&mut self, mut src: &[u8]) -> io::Result<usize> {
        let total = src.len();
        while !src.is_empty() {
            let space = CHUNK_MAX_PLAIN - self.buf.len();
            let take = src.len().min(space);
            self.buf.extend_from_slice(&src[..take]);
            src = &src[take..];
            if self.buf.len() == CHUNK_MAX_PLAIN {
                self.emit_chunk(false).map_err(io::Error::other)?;
            }
        }
        Ok(total)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(ref mut inner) = self.inner {
            inner.flush()
        } else {
            Ok(())
        }
    }
}

struct CountingReader<R> {
    inner: R,
    bytes_read: u64,
}

impl<R> CountingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            bytes_read: 0,
        }
    }
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(dst)?;
        self.bytes_read = self.bytes_read.saturating_add(n as u64);
        Ok(n)
    }
}

struct ChunkDecryptReader<R: Read> {
    inner: R,
    key: AesGcmKey,
    decompressor: DecompressorGuard,
    header_aad: Option<[u8; FILE_HEADER_LEN]>,
    base_nonce: [u8; 12],
    chunk_index: u64,
    plain_buf: Vec<u8>,
    pos: usize,
    saw_final: bool,
}

impl<R: Read> Drop for ChunkDecryptReader<R> {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.plain_buf);
    }
}

impl<R: Read> ChunkDecryptReader<R> {
    fn open(mut inner: R, password: &str) -> Result<Self> {
        let mut header = [0u8; FILE_HEADER_LEN];
        inner
            .read_exact(&mut header)
            .context("Failed to read encrypted archive header")?;

        let magic = &header[0..8];
        let is_v3 = if magic == FILE_MAGIC_V3 {
            true
        } else if magic == FILE_MAGIC {
            false
        } else {
            bail!("Unsupported or corrupted encrypted snapshot header");
        };

        let flags = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
        if flags != HEADER_FLAGS_MSZIP_OPTIONAL {
            bail!("Unsupported or corrupted archive header flags: {flags}");
        }

        let iterations = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
        if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&iterations) {
            bail!("Invalid KDF iteration count in archive");
        }

        let mut salt = [0u8; 16];
        salt.copy_from_slice(&header[16..32]);
        let mut base_nonce = [0u8; 12];
        base_nonce.copy_from_slice(&header[32..44]);

        let key = AesGcmKey::derive(password, &salt, iterations)?;
        let decompressor = DecompressorGuard::create_mszip()?;
        Ok(Self {
            inner,
            key,
            decompressor,
            header_aad: if is_v3 { Some(header) } else { None },
            base_nonce,
            chunk_index: 0,
            plain_buf: Vec::new(),
            pos: 0,
            saw_final: false,
        })
    }

    fn next_chunk(&mut self) -> Result<bool> {
        if self.saw_final {
            return Ok(false);
        }

        let mut hdr = [0u8; 26]; // 2 flags + 4 plain + 4 stored + 16 tag
        self.inner
            .read_exact(&mut hdr)
            .context("Encrypted archive is truncated")?;
        let final_flag = hdr[0];
        let compressed_flag = hdr[1];
        let plain_len = u32::from_le_bytes([hdr[2], hdr[3], hdr[4], hdr[5]]) as usize;
        let stored_len = u32::from_le_bytes([hdr[6], hdr[7], hdr[8], hdr[9]]) as usize;
        if plain_len > CHUNK_MAX_PLAIN || stored_len > MAX_STORED_CHUNK {
            bail!("Invalid chunk length in encrypted archive");
        }
        let mut tag = [0u8; 16];
        tag.copy_from_slice(&hdr[10..26]);

        let mut cipher = vec![0u8; stored_len];
        self.inner
            .read_exact(&mut cipher)
            .context("Encrypted archive payload truncated")?;

        let nonce = derive_chunk_nonce(&self.base_nonce, self.chunk_index);
        let v2_aad;
        let v3_aad;
        let aad: &[u8] = match &self.header_aad {
            Some(header) => {
                v3_aad = build_chunk_aad_v3(
                    header,
                    self.chunk_index,
                    final_flag,
                    compressed_flag,
                    plain_len as u32,
                    stored_len as u32,
                );
                &v3_aad
            }
            None => {
                v2_aad = build_chunk_aad(
                    self.chunk_index,
                    final_flag,
                    compressed_flag,
                    plain_len as u32,
                    stored_len as u32,
                );
                &v2_aad
            }
        };
        let mut decrypted = self.key.decrypt_chunk(&nonce, aad, &cipher, &tag)?;
        let plain = if compressed_flag == 1 {
            let dec_res = self.decompressor.decompress(&decrypted, plain_len);
            zeroize_bytes(&mut decrypted);
            dec_res?
        } else {
            if decrypted.len() != plain_len {
                zeroize_bytes(&mut decrypted);
                bail!("Plain chunk length mismatch");
            }
            decrypted
        };

        zeroize_bytes(&mut self.plain_buf);
        self.chunk_index += 1;
        self.saw_final = final_flag != 0;
        self.plain_buf = plain;
        self.pos = 0;

        if self.saw_final {
            let mut trailing = [0u8; 1];
            if self.inner.read(&mut trailing)? != 0 {
                zeroize_bytes(&mut self.plain_buf);
                self.plain_buf.clear();
                bail!("Unexpected trailing bytes after final encrypted chunk");
            }
        }
        Ok(true)
    }
}

impl<R: Read> Read for ChunkDecryptReader<R> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.plain_buf.len() {
            if self.saw_final {
                return Ok(0);
            }
            if !self.next_chunk().map_err(io::Error::other)? {
                return Ok(0);
            }
        }
        let avail = &self.plain_buf[self.pos..];
        let take = avail.len().min(dst.len());
        dst[..take].copy_from_slice(&avail[..take]);
        self.pos += take;
        Ok(take)
    }
}

struct ArchiveEntry {
    rel: String,
    full_path: Option<PathBuf>,
}

const DIR_ENTRY_MARKER: u64 = u64::MAX;

fn remove_path_force(path: &Path) -> Result<()> {
    let long = to_long_path(path);
    let meta = match fs::symlink_metadata(&long) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("stat {}", path.display())),
    };
    if is_reparse_point(&meta) {
        if meta.is_dir() {
            fs::remove_dir(&long).with_context(|| format!("remove junction {}", path.display()))?;
        } else {
            fs::remove_file(&long).with_context(|| format!("remove symlink {}", path.display()))?;
        }
        return Ok(());
    }
    if meta.is_dir() {
        for entry in fs::read_dir(&long).with_context(|| format!("read_dir {}", path.display()))? {
            let entry = entry?;
            remove_path_force(&entry.path())?;
        }
        if let Err(e) = fs::remove_dir(&long) {
            if e.kind() == io::ErrorKind::PermissionDenied {
                let mut perms = meta.permissions();
                if perms.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(&long, perms);
                }
                fs::remove_dir(&long).with_context(|| format!("remove dir {}", path.display()))?;
            } else {
                return Err(e).with_context(|| format!("remove dir {}", path.display()));
            }
        }
    } else if let Err(e) = fs::remove_file(&long) {
        if e.kind() == io::ErrorKind::PermissionDenied {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(&long, perms);
            }
            fs::remove_file(&long).with_context(|| format!("remove file {}", path.display()))?;
        } else {
            return Err(e).with_context(|| format!("remove file {}", path.display()));
        }
    }
    Ok(())
}

fn collect_snapshot_files(root: &Path, cur: &Path, out: &mut Vec<ArchiveEntry>) -> Result<()> {
    let entries =
        fs::read_dir(to_long_path(cur)).with_context(|| format!("read_dir {}", cur.display()))?;
    let mut sorted: Vec<_> = entries.flatten().collect();
    sorted.sort_by_key(|e| e.file_name());

    let before_len = out.len();
    for entry in sorted {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(to_long_path(&p)) else {
            continue;
        };
        if is_reparse_point(&meta) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if cur == root && SKIP_TOP_FILES.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            continue;
        }
        if meta.is_dir() {
            collect_snapshot_files(root, &p, out)?;
        } else if meta.is_file() {
            let rel = p
                .strip_prefix(root)
                .context("strip_prefix")?
                .to_string_lossy()
                .replace('\\', "/");
            out.push(ArchiveEntry {
                rel,
                full_path: Some(p),
            });
        }
    }
    if cur != root && out.len() == before_len {
        let rel = cur
            .strip_prefix(root)
            .context("strip_prefix")?
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.is_empty() {
            out.push(ArchiveEntry {
                rel,
                full_path: None,
            });
        }
    }
    Ok(())
}

fn normalize_subdir_filters(subdirs: &[String]) -> Vec<String> {
    subdirs
        .iter()
        .map(|s| {
            s.trim_matches(['/', '\\'])
                .replace('\\', "/")
                .to_ascii_lowercase()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn rel_matches_subdirs(rel_str: &str, filters: &[String]) -> bool {
    let low = rel_str.trim_matches('/').to_ascii_lowercase();
    filters
        .iter()
        .any(|f| low == *f || low.starts_with(&format!("{f}/")))
}

/// Compress and AES-256-GCM encrypt all backed-up payload directories/files inside `snapshot_dir`
/// into `snapshot.rrbak`, keeping `backup_manifest.json` and `BACKUP_SUMMARY.txt` readable.
#[cfg(test)]
pub fn encrypt_snapshot_dir(snapshot_dir: &Path, password: &str) -> Result<ArchiveStats> {
    encrypt_snapshot_dir_with_progress(snapshot_dir, password, PBKDF2_ITERATIONS, None, |_, _| {})
}

pub fn encrypt_snapshot_dir_with_progress(
    snapshot_dir: &Path,
    password: &str,
    iterations: u32,
    cancel: Option<&CancelToken>,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<ArchiveStats> {
    if password.is_empty() {
        bail!("Password cannot be empty");
    }
    if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&iterations) {
        bail!(
            "Invalid KDF iteration count {iterations} (must be {MIN_PBKDF2_ITERATIONS}..={MAX_PBKDF2_ITERATIONS})"
        );
    }
    let archive_path = snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE);
    if archive_path.exists() {
        bail!(
            "Encrypted archive {} already exists; refusing to overwrite",
            archive_path.display()
        );
    }

    let mut files = Vec::new();
    collect_snapshot_files(snapshot_dir, snapshot_dir, &mut files)?;
    let total_raw: u64 = files
        .iter()
        .filter_map(|e| e.full_path.as_ref())
        .filter_map(|p| fs::metadata(to_long_path(p)).ok().map(|m| m.len()))
        .sum();

    let tmp_path = snapshot_dir.join("snapshot.rrbak.tmp");
    let _ = fs::remove_file(&tmp_path);

    let mut stats = ArchiveStats::default();
    let enc_res: Result<()> = (|| {
        let out_file = BufWriter::new(File::create(&tmp_path)?);
        let mut enc = ChunkEncryptWriter::create_with_iterations(out_file, password, iterations)?;
        enc.write_all(STREAM_MAGIC)?;

        let mut io_buf = vec![0u8; 64 * 1024];
        let io_guard = ZeroizeBufGuard(&mut io_buf);
        let mut processed = 0u64;
        for entry in &files {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                bail!("Operation cancelled");
            }
            let rel_bytes = entry.rel.as_bytes();
            if rel_bytes.len() > u16::MAX as usize {
                bail!("Path too long for archive: {}", entry.rel);
            }
            match &entry.full_path {
                None => {
                    enc.write_all(&(rel_bytes.len() as u16).to_le_bytes())?;
                    enc.write_all(rel_bytes)?;
                    enc.write_all(&DIR_ENTRY_MARKER.to_le_bytes())?;
                }
                Some(full_path) => {
                    let mut src_f = File::open(to_long_path(full_path))?;
                    let file_len = src_f.metadata()?.len();

                    enc.write_all(&(rel_bytes.len() as u16).to_le_bytes())?;
                    enc.write_all(rel_bytes)?;
                    enc.write_all(&file_len.to_le_bytes())?;

                    let mut remaining = file_len;
                    while remaining > 0 {
                        if cancel.is_some_and(CancelToken::is_cancelled) {
                            bail!("Operation cancelled");
                        }
                        let want = remaining.min(io_guard.0.len() as u64) as usize;
                        let n = src_f.read(&mut io_guard.0[..want])?;
                        if n == 0 {
                            bail!("Unexpected EOF reading {}", full_path.display());
                        }
                        enc.write_all(&io_guard.0[..n])?;
                        remaining -= n as u64;
                        processed += n as u64;
                        on_progress(processed, total_raw);
                    }
                    stats.files += 1;
                    stats.raw_bytes += file_len;
                }
            }
        }
        drop(io_guard);
        enc.write_all(&0u16.to_le_bytes())?;
        let bw = enc.finish()?;
        let inner_file = bw
            .into_inner()
            .map_err(|e| anyhow::anyhow!("flush archive buffer: {}", e.error()))?;
        inner_file.sync_all().context("sync encrypted archive")?;
        Ok(())
    })();

    if let Err(e) = enc_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    fs::rename(&tmp_path, &archive_path)?;
    stats.archive_bytes = fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0);

    // Clean up plaintext payload folders/files now that snapshot.rrbak is safely committed
    let entries = fs::read_dir(snapshot_dir)
        .with_context(|| format!("list {} for plaintext cleanup", snapshot_dir.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| {
            format!("enumerate {} for plaintext cleanup", snapshot_dir.display())
        })?;
        let name = entry.file_name().to_string_lossy().to_string();
        if SKIP_TOP_FILES.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            continue;
        }
        remove_path_force(&entry.path()).with_context(|| {
            format!(
                "Encrypted archive created, but failed to clean up plaintext '{}'",
                entry.path().display()
            )
        })?;
    }

    Ok(stats)
}

/// Decrypt & decompress `rrbak_path` into `dest_dir` after verifying password and GCM tags.
#[cfg(test)]
pub fn decrypt_snapshot_archive(
    rrbak_path: &Path,
    dest_dir: &Path,
    password: &str,
) -> Result<ArchiveStats> {
    decrypt_snapshot_archive_filtered(rrbak_path, dest_dir, password, None, None, |_, _| {})
}

/// Selectively decrypt only entries matching `subdir_filter` (while still authenticating every chunk in the stream).
pub fn decrypt_snapshot_archive_filtered(
    rrbak_path: &Path,
    dest_dir: &Path,
    password: &str,
    subdir_filter: Option<&[String]>,
    cancel: Option<&CancelToken>,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<ArchiveStats> {
    process_archive_stream(
        rrbak_path,
        Some(dest_dir),
        password,
        subdir_filter,
        cancel,
        &mut on_progress,
    )
}

/// Verify password, stream format, all GCM authentication tags, and trailing bytes without writing to disk.
pub fn verify_snapshot_archive(
    rrbak_path: &Path,
    password: &str,
    cancel: Option<&CancelToken>,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<ArchiveStats> {
    process_archive_stream(rrbak_path, None, password, None, cancel, &mut on_progress)
}

fn process_archive_stream(
    rrbak_path: &Path,
    dest_dir: Option<&Path>,
    password: &str,
    subdir_filter: Option<&[String]>,
    cancel: Option<&CancelToken>,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<ArchiveStats> {
    if password.is_empty() {
        bail!("Password cannot be empty");
    }
    let archive_bytes = fs::metadata(rrbak_path).map(|m| m.len()).unwrap_or(0);
    let file = CountingReader::new(BufReader::new(
        File::open(rrbak_path).with_context(|| format!("Cannot open {}", rrbak_path.display()))?,
    ));
    let mut dec = ChunkDecryptReader::open(file, password)?;

    let mut smagic = [0u8; 8];
    dec.read_exact(&mut smagic)
        .context("Failed to read archive stream header")?;
    if &smagic != STREAM_MAGIC {
        bail!("Invalid archive stream header");
    }

    if let Some(dir) = dest_dir {
        fs::create_dir_all(dir)?;
    }

    let normalized_filters = subdir_filter.map(normalize_subdir_filters);
    let mut stats = ArchiveStats {
        archive_bytes,
        ..Default::default()
    };

    let mut io_buf = vec![0u8; 64 * 1024];
    let io_guard = ZeroizeBufGuard(&mut io_buf);
    loop {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            bail!("Operation cancelled");
        }
        let mut len_buf = [0u8; 2];
        dec.read_exact(&mut len_buf)?;
        let path_len = u16::from_le_bytes(len_buf) as usize;
        if path_len == 0 {
            break;
        }
        let mut path_bytes = vec![0u8; path_len];
        dec.read_exact(&mut path_bytes)?;
        let rel_str = String::from_utf8(path_bytes).context("Non-UTF8 path in archive")?;
        let rel_path = validate_safe_rel_path(&rel_str)?;

        let mut size_buf = [0u8; 8];
        dec.read_exact(&mut size_buf)?;
        let file_len = u64::from_le_bytes(size_buf);

        let should_write = match (&dest_dir, &normalized_filters) {
            (Some(_), Some(filters)) => rel_matches_subdirs(&rel_str, filters),
            (Some(_), None) => true,
            (None, _) => false,
        };

        if file_len == DIR_ENTRY_MARKER {
            if let (true, Some(dir)) = (should_write, dest_dir) {
                fs::create_dir_all(to_long_path(&dir.join(&rel_path)))?;
            }
            on_progress(dec.inner.bytes_read.min(archive_bytes), archive_bytes);
            continue;
        }

        let mut out_f = if let (true, Some(dir)) = (should_write, dest_dir) {
            let out_path = to_long_path(&dir.join(&rel_path));
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let created = match File::create(&out_path) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied && out_path.exists() => {
                    if let Ok(m) = fs::symlink_metadata(&out_path) {
                        if !is_reparse_point(&m) && m.permissions().readonly() {
                            let mut perms = m.permissions();
                            #[allow(clippy::permissions_set_readonly_false)]
                            perms.set_readonly(false);
                            let _ = fs::set_permissions(&out_path, perms);
                        }
                    }
                    File::create(&out_path)?
                }
                Err(e) => return Err(e.into()),
            };
            Some(BufWriter::new(created))
        } else {
            None
        };

        let mut remaining = file_len;
        while remaining > 0 {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                bail!("Operation cancelled");
            }
            let want = remaining.min(io_guard.0.len() as u64) as usize;
            dec.read_exact(&mut io_guard.0[..want])?;
            if let Some(ref mut w) = out_f {
                w.write_all(&io_guard.0[..want])?;
            }
            remaining -= want as u64;
            on_progress(dec.inner.bytes_read.min(archive_bytes), archive_bytes);
        }
        if let Some(mut w) = out_f {
            w.flush()?;
        }

        if dest_dir.is_none() || should_write {
            stats.files += 1;
            stats.raw_bytes += file_len;
        }
    }
    drop(io_guard);

    // Drain to ensure final chunk authentication tag & EOF check always execute
    let mut eof_probe = [0u8; 1];
    if dec.read(&mut eof_probe)? != 0 {
        bail!("Unexpected trailing stream data in archive");
    }

    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_relative_archive_path_rejects_traversal_and_absolute_paths() {
        assert!(validate_safe_rel_path("Dev/SSH/id_ed25519").is_ok());
        assert!(validate_safe_rel_path("../escape").is_err());
        assert!(validate_safe_rel_path("a/../b").is_err());
        assert!(validate_safe_rel_path("/abs/path").is_err());
        assert!(validate_safe_rel_path(r"a\b").is_err());
        assert!(validate_safe_rel_path("C:/evil").is_err());
        assert!(validate_safe_rel_path("Dev/NUL.txt").is_err());
        assert!(validate_safe_rel_path("").is_err());
    }

    #[test]
    fn encrypt_and_decrypt_round_trip_preserves_files_and_rejects_bad_password_or_tamper() {
        let base = std::env::temp_dir().join(format!("rr_crypto_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        let restore_out = base.join("out");
        fs::create_dir_all(snap.join("Dev").join("SSH")).unwrap();
        fs::create_dir_all(snap.join("UserFolders").join("Desktop")).unwrap();
        fs::write(snap.join("backup_manifest.json"), b"{\"items\":[]}").unwrap();
        fs::write(snap.join("BACKUP_SUMMARY.txt"), b"summary").unwrap();

        let key_bytes = b"-----BEGIN OPENSSH PRIVATE KEY-----\nsecret-line\n";
        let empty_bytes = b"";
        let big_bytes: Vec<u8> = (0..(5 * 1024 * 1024 + 321))
            .map(|i| ((i % 26) as u8) + b'a')
            .collect();

        fs::write(snap.join("Dev").join("SSH").join("id_ed25519"), key_bytes).unwrap();
        fs::write(snap.join("Dev").join("SSH").join("empty.txt"), empty_bytes).unwrap();
        fs::write(
            snap.join("UserFolders").join("Desktop").join("large.txt"),
            &big_bytes,
        )
        .unwrap();

        // Use explicit fast iteration count in unit tests where needed, and verify default is 600k
        assert_eq!(PBKDF2_ITERATIONS, 600_000);
        let stats = encrypt_snapshot_dir(&snap, "MyS3cretPass!").unwrap();
        assert_eq!(stats.files, 3);
        let rrbak = snap.join(ENCRYPTED_ARCHIVE_FILE);
        assert!(rrbak.is_file());
        assert!(snap.join("backup_manifest.json").is_file());
        assert!(snap.join("BACKUP_SUMMARY.txt").is_file());
        assert!(!snap.join("Dev").exists());
        assert!(stats.archive_bytes < stats.raw_bytes);

        // Guard: re-encrypting an already-encrypted snapshot dir must fail instead of wiping
        assert!(encrypt_snapshot_dir(&snap, "MyS3cretPass!").is_err());
        assert!(rrbak.is_file());

        // Verify without extracting
        let v_stats = verify_snapshot_archive(&rrbak, "MyS3cretPass!", None, |_, _| {}).unwrap();
        assert_eq!(v_stats.files, 3);
        assert!(verify_snapshot_archive(&rrbak, "WrongPass", None, |_, _| {}).is_err());

        // Wrong password must fail before creating files
        let bad_dir = base.join("bad_out");
        assert!(decrypt_snapshot_archive(&rrbak, &bad_dir, "WrongPass").is_err());
        assert!(!bad_dir.join("Dev").exists());

        // Selective decryption only extracts matching subdir
        let sel_out = base.join("sel_out");
        let sel_stats = decrypt_snapshot_archive_filtered(
            &rrbak,
            &sel_out,
            "MyS3cretPass!",
            Some(&[r"Dev\SSH".into()]),
            None,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(sel_stats.files, 2);
        assert!(sel_out.join("Dev").join("SSH").join("id_ed25519").is_file());
        assert!(!sel_out.join("UserFolders").exists());

        // Full restore preserves byte-for-byte
        let dec_stats = decrypt_snapshot_archive(&rrbak, &restore_out, "MyS3cretPass!").unwrap();
        assert_eq!(dec_stats.files, 3);
        assert_eq!(
            fs::read(restore_out.join("Dev").join("SSH").join("id_ed25519")).unwrap(),
            key_bytes
        );
        assert_eq!(
            fs::read(restore_out.join("Dev").join("SSH").join("empty.txt")).unwrap(),
            empty_bytes
        );
        assert_eq!(
            fs::read(
                restore_out
                    .join("UserFolders")
                    .join("Desktop")
                    .join("large.txt")
            )
            .unwrap(),
            big_bytes
        );

        // Tamper a ciphertext byte and confirm GCM tag rejection
        let mut raw = fs::read(&rrbak).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xFF;
        let tampered = base.join("tampered.rrbak");
        fs::write(&tampered, &raw).unwrap();
        assert!(decrypt_snapshot_archive(&tampered, &base.join("t_out"), "MyS3cretPass!").is_err());

        // Appending trailing garbage after final chunk must also be rejected
        let mut trailing = fs::read(&rrbak).unwrap();
        trailing.push(0xAA);
        let trail_path = base.join("trailing.rrbak");
        fs::write(&trail_path, &trailing).unwrap();
        assert!(verify_snapshot_archive(&trail_path, "MyS3cretPass!", None, |_, _| {}).is_err());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn exact_4mib_chunk_boundary_legacy_iterations_unicode_and_cancel_work() {
        let base = std::env::temp_dir().join(format!("rr_crypto_edge_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        let unicode_dir = snap.join("UserFolders").join("Tài liệu_日本語");
        fs::create_dir_all(&unicode_dir).unwrap();

        // Write files whose serialized stream crosses >8 MiB and exact chunk boundary
        let exact_payload = vec![0x42u8; CHUNK_MAX_PLAIN];
        fs::write(unicode_dir.join("chặn_4m.bin"), &exact_payload).unwrap();
        // Also incompressible pseudo-random bytes > 4 MiB to hit stored (uncompressed) chunk branch
        let mut prng = 0x1234_5678u32;
        let mut randomish = vec![0u8; 4 * 1024 * 1024 + 123];
        for b in &mut randomish {
            prng = prng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *b = (prng >> 24) as u8;
        }
        fs::write(unicode_dir.join("random.bin"), &randomish).unwrap();

        // Encrypt using legacy 100_000 iterations to prove backward-compatible decryption
        let st =
            encrypt_snapshot_dir_with_progress(&snap, "pw123", 100_000, None, |_, _| {}).unwrap();
        assert_eq!(st.files, 2);

        let rrbak = snap.join(ENCRYPTED_ARCHIVE_FILE);
        let out = base.join("out");
        decrypt_snapshot_archive(&rrbak, &out, "pw123").unwrap();
        assert_eq!(
            fs::read(
                out.join("UserFolders")
                    .join("Tài liệu_日本語")
                    .join("chặn_4m.bin")
            )
            .unwrap(),
            exact_payload
        );
        assert_eq!(
            fs::read(
                out.join("UserFolders")
                    .join("Tài liệu_日本語")
                    .join("random.bin")
            )
            .unwrap(),
            randomish
        );

        // Pre-cancelled token must abort cleanly without leaving temp files
        let snap2 = base.join("snap2");
        fs::create_dir_all(snap2.join("A")).unwrap();
        fs::write(snap2.join("A").join("x.txt"), b"hello").unwrap();
        let tok = CancelToken::new();
        tok.cancel();
        assert!(encrypt_snapshot_dir_with_progress(
            &snap2,
            "pw123",
            MIN_PBKDF2_ITERATIONS,
            Some(&tok),
            |_, _| {},
        )
        .is_err());
        assert!(!snap2.join("snapshot.rrbak.tmp").exists());
        assert!(!snap2.join(ENCRYPTED_ARCHIVE_FILE).exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn encrypt_snapshot_dir_refuses_existing_archive() {
        let base = std::env::temp_dir().join(format!("rr_crypto_exist_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        fs::create_dir_all(&snap).unwrap();
        fs::write(snap.join(ENCRYPTED_ARCHIVE_FILE), b"existing-vault").unwrap();

        let err = encrypt_snapshot_dir(&snap, "SecretPass!99");
        assert!(err.is_err());
        assert_eq!(
            fs::read(snap.join(ENCRYPTED_ARCHIVE_FILE)).unwrap(),
            b"existing-vault"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn archive_preserves_zero_byte_files_empty_dirs_and_unicode_names() {
        let base = std::env::temp_dir().join(format!("rr_crypto_zero_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        fs::create_dir_all(snap.join("EmptyFolder").join("Sub")).unwrap();
        fs::create_dir_all(snap.join("Custom").join("Hồ sơ")).unwrap();
        fs::write(snap.join("Custom").join("empty.txt"), b"").unwrap();
        fs::write(snap.join("Custom").join("Hồ sơ").join("chữ_ký.bin"), b"sig").unwrap();

        let stats = encrypt_snapshot_dir_with_progress(
            &snap,
            "UniPass#1",
            MIN_PBKDF2_ITERATIONS,
            None,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(stats.files, 2);

        let rrbak = snap.join(ENCRYPTED_ARCHIVE_FILE);
        let out = base.join("out");
        let dec_stats =
            decrypt_snapshot_archive_filtered(&rrbak, &out, "UniPass#1", None, None, |_, _| {})
                .unwrap();
        assert_eq!(dec_stats.files, 2);
        assert_eq!(fs::read(out.join("Custom").join("empty.txt")).unwrap(), b"");
        assert_eq!(
            fs::read(out.join("Custom").join("Hồ sơ").join("chữ_ký.bin")).unwrap(),
            b"sig"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn wrong_password_and_empty_snapshot_and_mixed_streams_work() {
        let base = std::env::temp_dir().join(format!("rr_crypto_mix_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        fs::create_dir_all(snap.join("Dev")).unwrap();
        fs::write(
            snap.join("Dev").join("text.log"),
            "repeat_line\n".repeat(1024),
        )
        .unwrap();
        fs::write(
            snap.join("Dev").join("bin.dat"),
            (0..=255u8).cycle().take(65536).collect::<Vec<_>>(),
        )
        .unwrap();

        let st = encrypt_snapshot_dir_with_progress(
            &snap,
            "RightPw!7",
            MIN_PBKDF2_ITERATIONS,
            None,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(st.files, 2);
        let rrbak = snap.join(ENCRYPTED_ARCHIVE_FILE);
        assert!(verify_snapshot_archive(&rrbak, "WrongPw!7", None, |_, _| {}).is_err());

        let out = base.join("out");
        decrypt_snapshot_archive(&rrbak, &out, "RightPw!7").unwrap();
        assert_eq!(
            fs::read(out.join("Dev").join("text.log")).unwrap(),
            "repeat_line\n".repeat(1024).as_bytes()
        );

        // Snapshot containing only metadata files (0 payload files) encrypts cleanly
        let empty_snap = base.join("empty_snap");
        fs::create_dir_all(&empty_snap).unwrap();
        fs::write(empty_snap.join("backup_manifest.json"), b"{\"items\":[]}").unwrap();
        let st_empty = encrypt_snapshot_dir_with_progress(
            &empty_snap,
            "RightPw!7",
            MIN_PBKDF2_ITERATIONS,
            None,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(st_empty.files, 0);
        verify_snapshot_archive(
            &empty_snap.join(ENCRYPTED_ARCHIVE_FILE),
            "RightPw!7",
            None,
            |_, _| {},
        )
        .unwrap();

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn tamper_magic_salt_and_truncation_rejected() {
        let base = std::env::temp_dir().join(format!("rr_crypto_tamp_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        fs::create_dir_all(snap.join("Dev")).unwrap();
        fs::write(
            snap.join("Dev").join("a.txt"),
            b"payload-data-for-tamper-check",
        )
        .unwrap();

        encrypt_snapshot_dir_with_progress(
            &snap,
            "TamperPw#1",
            MIN_PBKDF2_ITERATIONS,
            None,
            |_, _| {},
        )
        .unwrap();
        let raw = fs::read(snap.join(ENCRYPTED_ARCHIVE_FILE)).unwrap();

        // Corrupt magic header
        let mut bad_magic = raw.clone();
        bad_magic[0] ^= 0xFF;
        let p_magic = base.join("bad_magic.rrbak");
        fs::write(&p_magic, &bad_magic).unwrap();
        assert!(verify_snapshot_archive(&p_magic, "TamperPw#1", None, |_, _| {}).is_err());

        // Corrupt salt byte (header[16..32]) -> derived key and v3 AAD mismatch
        let mut bad_salt = raw.clone();
        bad_salt[20] ^= 0x01;
        let p_salt = base.join("bad_salt.rrbak");
        fs::write(&p_salt, &bad_salt).unwrap();
        assert!(verify_snapshot_archive(&p_salt, "TamperPw#1", None, |_, _| {}).is_err());

        // Truncate archive mid-chunk
        let p_trunc = base.join("trunc.rrbak");
        fs::write(&p_trunc, &raw[..raw.len() - 8]).unwrap();
        assert!(verify_snapshot_archive(&p_trunc, "TamperPw#1", None, |_, _| {}).is_err());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn validate_safe_rel_path_blocks_all_windows_reserved_and_unc() {
        for bad in [
            "CON",
            "Dev/PRN",
            "Dev/AUX.txt",
            "NUL",
            "COM1/a.txt",
            "LPT9.log",
            "dir/trailing.",
            "dir/trailing ",
            "//server/share/file",
            r"\\server\share",
            "C:relative.txt",
            "./ok/../bad",
        ] {
            assert!(
                validate_safe_rel_path(bad).is_err(),
                "should reject unsafe rel path: {bad}"
            );
        }
        assert!(validate_safe_rel_path("Dev/CONFIG/app.toml").is_ok());
        assert!(validate_safe_rel_path("Custom/0_Tools/console.log").is_ok());
    }

    #[test]
    fn filtered_decrypt_still_verifies_full_stream_and_cancel_cleans_up() {
        let base = std::env::temp_dir().join(format!("rr_crypto_filt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        fs::create_dir_all(snap.join("A")).unwrap();
        fs::create_dir_all(snap.join("B")).unwrap();
        fs::write(snap.join("A").join("a.txt"), vec![b'a'; 64 * 1024]).unwrap();
        fs::write(snap.join("B").join("b.txt"), vec![b'b'; 64 * 1024]).unwrap();

        encrypt_snapshot_dir_with_progress(
            &snap,
            "FiltPw!99",
            MIN_PBKDF2_ITERATIONS,
            None,
            |_, _| {},
        )
        .unwrap();
        let rrbak = snap.join(ENCRYPTED_ARCHIVE_FILE);

        let out_a = base.join("out_a");
        let stats = decrypt_snapshot_archive_filtered(
            &rrbak,
            &out_a,
            "FiltPw!99",
            Some(&["A".to_string()]),
            None,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(stats.files, 1);
        assert!(out_a.join("A").join("a.txt").is_file());
        assert!(!out_a.join("B").exists());

        // Pre-cancelled decrypt fails without extracting files
        let tok = CancelToken::new();
        tok.cancel();
        let out_cancel = base.join("out_cancel");
        assert!(decrypt_snapshot_archive_filtered(
            &rrbak,
            &out_cancel,
            "FiltPw!99",
            None,
            Some(&tok),
            |_, _| {},
        )
        .is_err());
        assert!(!out_cancel.join("A").exists());

        // Empty password must be rejected cleanly
        assert!(verify_snapshot_archive(&rrbak, "", None, |_, _| {}).is_err());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn v3_header_tamper_flags_iterations_salt_nonce_and_kdf_bounds_rejected() {
        let base = std::env::temp_dir().join(format!("rr_crypto_v3_tamp_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("snap");
        fs::create_dir_all(snap.join("Dev")).unwrap();
        fs::write(snap.join("Dev").join("secret.txt"), b"v3-header-aad-test").unwrap();

        // Writer rejects out-of-bounds PBKDF2 iteration counts
        assert!(encrypt_snapshot_dir_with_progress(
            &snap,
            "V3Pass#1",
            MIN_PBKDF2_ITERATIONS - 1,
            None,
            |_, _| {}
        )
        .is_err());
        assert!(encrypt_snapshot_dir_with_progress(
            &snap,
            "V3Pass#1",
            MAX_PBKDF2_ITERATIONS + 1,
            None,
            |_, _| {}
        )
        .is_err());

        encrypt_snapshot_dir_with_progress(
            &snap,
            "V3Pass#1",
            MIN_PBKDF2_ITERATIONS,
            None,
            |_, _| {},
        )
        .unwrap();
        let rrbak = snap.join(ENCRYPTED_ARCHIVE_FILE);
        let raw = fs::read(&rrbak).unwrap();
        assert_eq!(&raw[0..8], FILE_MAGIC_V3);
        assert_eq!(
            u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]),
            HEADER_FLAGS_MSZIP_OPTIONAL
        );

        // Verify v3 AAD binds all 44 header bytes + 18 chunk bytes = 62 bytes
        let hdr: [u8; FILE_HEADER_LEN] = raw[..FILE_HEADER_LEN].try_into().unwrap();
        let aad = build_chunk_aad_v3(&hdr, 0, 1, 0, 18, 18);
        assert_eq!(aad.len(), 62);
        assert_eq!(&aad[..FILE_HEADER_LEN], &hdr);
        assert_eq!(&aad[FILE_HEADER_LEN..], &build_chunk_aad(0, 1, 0, 18, 18));
        for i in 0..FILE_HEADER_LEN {
            let mut flipped = hdr;
            flipped[i] ^= 0x01;
            assert_ne!(build_chunk_aad_v3(&flipped, 0, 1, 0, 18, 18), aad);
        }

        let check_rejected = |name: &str, mutated: &[u8]| {
            let p = base.join(name);
            fs::write(&p, mutated).unwrap();
            assert!(
                verify_snapshot_archive(&p, "V3Pass#1", None, |_, _| {}).is_err(),
                "expected rejection for {name}"
            );
        };

        // Tampered flags (0 and 2)
        for bad_flags in [0u32, 2u32, 0xFFFF_FFFFu32] {
            let mut buf = raw.clone();
            buf[8..12].copy_from_slice(&bad_flags.to_le_bytes());
            check_rejected(&format!("bad_flags_{bad_flags}.rrbak"), &buf);
        }

        // Tampered iterations: below minimum, zero, above maximum, and valid-range mismatch
        for bad_iters in [
            0u32,
            1u32,
            MIN_PBKDF2_ITERATIONS - 1,
            MAX_PBKDF2_ITERATIONS + 1,
            5_000_000u32,
            MIN_PBKDF2_ITERATIONS + 1,
        ] {
            let mut buf = raw.clone();
            buf[12..16].copy_from_slice(&bad_iters.to_le_bytes());
            check_rejected(&format!("bad_iters_{bad_iters}.rrbak"), &buf);
        }

        // Tampered salt
        let mut bad_salt = raw.clone();
        bad_salt[20] ^= 0x80;
        check_rejected("bad_salt.rrbak", &bad_salt);

        // Tampered base_nonce
        let mut bad_nonce = raw.clone();
        bad_nonce[35] ^= 0x01;
        check_rejected("bad_nonce.rrbak", &bad_nonce);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn legacy_v2_archive_roundtrip_and_strict_flags() {
        let base = std::env::temp_dir().join(format!("rr_crypto_v2_compat_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let mut enc = ChunkEncryptWriter::create_legacy_v2_with_iterations(
            Vec::new(),
            "LegacyPw#1",
            MIN_PBKDF2_ITERATIONS,
        )
        .unwrap();
        enc.write_all(STREAM_MAGIC).unwrap();
        let rel = b"Dev/legacy.txt";
        let payload = b"legacy-v2-payload-bytes";
        enc.write_all(&(rel.len() as u16).to_le_bytes()).unwrap();
        enc.write_all(rel).unwrap();
        enc.write_all(&(payload.len() as u64).to_le_bytes())
            .unwrap();
        enc.write_all(payload).unwrap();
        enc.write_all(&0u16.to_le_bytes()).unwrap();
        let v2_bytes = enc.finish().unwrap();
        assert_eq!(&v2_bytes[0..8], FILE_MAGIC);

        let v2_path = base.join("legacy.rrbak");
        fs::write(&v2_path, &v2_bytes).unwrap();
        let v_stats = verify_snapshot_archive(&v2_path, "LegacyPw#1", None, |_, _| {}).unwrap();
        assert_eq!(v_stats.files, 1);

        let out = base.join("out");
        let dec_stats = decrypt_snapshot_archive(&v2_path, &out, "LegacyPw#1").unwrap();
        assert_eq!(dec_stats.files, 1);
        assert_eq!(
            fs::read(out.join("Dev").join("legacy.txt")).unwrap(),
            payload
        );

        // Mutated flags must be rejected even on legacy RRBAK002
        let mut bad_flags = v2_bytes.clone();
        bad_flags[8..12].copy_from_slice(&2u32.to_le_bytes());
        let bad_flags_path = base.join("legacy_bad_flags.rrbak");
        fs::write(&bad_flags_path, &bad_flags).unwrap();
        assert!(verify_snapshot_archive(&bad_flags_path, "LegacyPw#1", None, |_, _| {}).is_err());

        // Out-of-bounds KDF iterations must be rejected on legacy RRBAK002
        let mut bad_low = v2_bytes.clone();
        bad_low[12..16].copy_from_slice(&(MIN_PBKDF2_ITERATIONS - 1).to_le_bytes());
        let bad_low_path = base.join("legacy_bad_low.rrbak");
        fs::write(&bad_low_path, &bad_low).unwrap();
        assert!(verify_snapshot_archive(&bad_low_path, "LegacyPw#1", None, |_, _| {}).is_err());

        let mut bad_high = v2_bytes;
        bad_high[12..16].copy_from_slice(&(MAX_PBKDF2_ITERATIONS + 1).to_le_bytes());
        let bad_high_path = base.join("legacy_bad_high.rrbak");
        fs::write(&bad_high_path, &bad_high).unwrap();
        assert!(verify_snapshot_archive(&bad_high_path, "LegacyPw#1", None, |_, _| {}).is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
