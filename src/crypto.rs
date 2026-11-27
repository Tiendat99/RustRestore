use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER, NTSTATUS};
use windows_sys::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptDecrypt, BCryptDeriveKeyPBKDF2, BCryptDestroyKey,
    BCryptEncrypt, BCryptGenRandom, BCryptGenerateSymmetricKey, BCryptOpenAlgorithmProvider,
    BCryptSetProperty, BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_ALG_HANDLE_HMAC_FLAG,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
    BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALGORITHM, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};
use windows_sys::Win32::Storage::Compression::{
    CloseCompressor, CloseDecompressor, Compress, CreateCompressor, CreateDecompressor, Decompress,
    COMPRESSOR_HANDLE, COMPRESS_ALGORITHM_MSZIP, DECOMPRESSOR_HANDLE,
};

use crate::fs_ops::is_reparse_point;
use crate::win::to_wide;

pub const ENCRYPTED_ARCHIVE_FILE: &str = "snapshot.rrbak";
const FILE_MAGIC: &[u8; 8] = b"RRBAK002";
const STREAM_MAGIC: &[u8; 8] = b"RRARC001";
const PBKDF2_ITERATIONS: u32 = 100_000;
const CHUNK_MAX_PLAIN: usize = 4 * 1024 * 1024; // 4 MiB per authenticated chunk
const MAX_STORED_CHUNK: usize = CHUNK_MAX_PLAIN + 1024 * 1024;
const SKIP_TOP_FILES: &[&str] = &[
    "backup_manifest.json",
    "BACKUP_SUMMARY.txt",
    ENCRYPTED_ARCHIVE_FILE,
    "snapshot.rrbak.tmp",
];

#[derive(Debug, Default, Clone)]
pub struct ArchiveStats {
    pub files: usize,
    pub raw_bytes: u64,
    pub archive_bytes: u64,
}

fn nt_ok(status: NTSTATUS, op: &str) -> Result<()> {
    if status >= 0 {
        Ok(())
    } else {
        bail!("{op} failed (NTSTATUS 0x{:08X})", status as u32);
    }
}

fn random_bytes(buf: &mut [u8]) -> Result<()> {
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

struct AlgGuard(BCRYPT_ALG_HANDLE);
impl Drop for AlgGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }
}

struct KeyGuard(BCRYPT_KEY_HANDLE);
impl Drop for KeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                BCryptDestroyKey(self.0);
            }
        }
    }
}

struct CompressorGuard(COMPRESSOR_HANDLE);
impl Drop for CompressorGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseCompressor(self.0);
            }
        }
    }
}

struct DecompressorGuard(DECOMPRESSOR_HANDLE);
impl Drop for DecompressorGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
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
        nt_ok(
            unsafe {
                BCryptOpenAlgorithmProvider(&mut aes_alg, BCRYPT_AES_ALGORITHM, std::ptr::null(), 0)
            },
            "BCryptOpenAlgorithmProvider(AES)",
        )?;
        let alg_guard = AlgGuard(aes_alg);

        let chain_prop = to_wide("ChainingMode");
        let gcm_mode = to_wide("ChainingModeGCM");
        nt_ok(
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
        )?;

        let mut key_handle: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
        nt_ok(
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
        )?;

        // Scrub derived key copy from stack
        for b in &mut derived {
            unsafe { std::ptr::write_volatile(b, 0) };
        }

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

fn compress_mszip(data: &[u8]) -> Result<Option<Vec<u8>>> {
    if data.is_empty() {
        return Ok(None);
    }
    let mut handle: COMPRESSOR_HANDLE = std::ptr::null_mut();
    if unsafe { CreateCompressor(COMPRESS_ALGORITHM_MSZIP, std::ptr::null(), &mut handle) } == 0 {
        return Ok(None);
    }
    let _guard = CompressorGuard(handle);

    let mut needed: usize = 0;
    let ok = unsafe {
        Compress(
            handle,
            data.as_ptr().cast(),
            data.len(),
            std::ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if ok == 0 && unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
        return Ok(None);
    }
    if needed == 0 {
        return Ok(None);
    }

    let mut out = vec![0u8; needed];
    let mut actual: usize = 0;
    if unsafe {
        Compress(
            handle,
            data.as_ptr().cast(),
            data.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut actual,
        )
    } == 0
    {
        return Ok(None);
    }
    if actual >= data.len() {
        return Ok(None);
    }
    out.truncate(actual);
    Ok(Some(out))
}

fn decompress_mszip(data: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut handle: DECOMPRESSOR_HANDLE = std::ptr::null_mut();
    if unsafe { CreateDecompressor(COMPRESS_ALGORITHM_MSZIP, std::ptr::null(), &mut handle) } == 0 {
        bail!("CreateDecompressor failed (err {})", unsafe {
            GetLastError()
        });
    }
    let _guard = DecompressorGuard(handle);

    let mut out = vec![0u8; expected_len];
    let mut actual: usize = 0;
    if unsafe {
        Decompress(
            handle,
            data.as_ptr().cast(),
            data.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut actual,
        )
    } == 0
    {
        bail!("Decompress failed (err {})", unsafe { GetLastError() });
    }
    if actual != expected_len {
        bail!("Decompressed size mismatch: expected {expected_len}, got {actual}");
    }
    Ok(out)
}

struct ChunkEncryptWriter<W: Write> {
    inner: W,
    key: AesGcmKey,
    base_nonce: [u8; 12],
    chunk_index: u64,
    buf: Vec<u8>,
    finished: bool,
}

impl<W: Write> ChunkEncryptWriter<W> {
    fn create(mut inner: W, password: &str) -> Result<Self> {
        let mut salt = [0u8; 16];
        let mut base_nonce = [0u8; 12];
        random_bytes(&mut salt)?;
        random_bytes(&mut base_nonce)?;

        let key = AesGcmKey::derive(password, &salt, PBKDF2_ITERATIONS)?;
        inner.write_all(FILE_MAGIC)?;
        inner.write_all(&1u32.to_le_bytes())?; // flags: per-chunk MSZIP optional
        inner.write_all(&PBKDF2_ITERATIONS.to_le_bytes())?;
        inner.write_all(&salt)?;
        inner.write_all(&base_nonce)?;

        Ok(Self {
            inner,
            key,
            base_nonce,
            chunk_index: 0,
            buf: Vec::with_capacity(CHUNK_MAX_PLAIN),
            finished: false,
        })
    }

    fn emit_chunk(&mut self, is_final: bool) -> Result<()> {
        let plain = &self.buf;
        let (compressed_flag, payload): (u8, Vec<u8>) = match compress_mszip(plain)? {
            Some(c) => (1, c),
            None => (0, plain.clone()),
        };

        let plain_len = plain.len() as u32;
        let stored_len = payload.len() as u32;
        let final_flag = u8::from(is_final);
        let nonce = derive_chunk_nonce(&self.base_nonce, self.chunk_index);
        let aad = build_chunk_aad(
            self.chunk_index,
            final_flag,
            compressed_flag,
            plain_len,
            stored_len,
        );
        let (cipher, tag) = self.key.encrypt_chunk(&nonce, &aad, &payload)?;

        self.inner.write_all(&[final_flag, compressed_flag])?;
        self.inner.write_all(&plain_len.to_le_bytes())?;
        self.inner.write_all(&stored_len.to_le_bytes())?;
        self.inner.write_all(&tag)?;
        self.inner.write_all(&cipher)?;

        self.chunk_index += 1;
        self.buf.clear();
        Ok(())
    }

    fn finish(mut self) -> Result<W> {
        self.emit_chunk(true)?;
        self.inner.flush()?;
        self.finished = true;
        Ok(self.inner)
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
        self.inner.flush()
    }
}

struct ChunkDecryptReader<R: Read> {
    inner: R,
    key: AesGcmKey,
    base_nonce: [u8; 12],
    chunk_index: u64,
    plain_buf: Vec<u8>,
    pos: usize,
    saw_final: bool,
}

impl<R: Read> ChunkDecryptReader<R> {
    fn open(mut inner: R, password: &str) -> Result<Self> {
        let mut magic = [0u8; 8];
        inner
            .read_exact(&mut magic)
            .context("Failed to read encrypted archive header")?;
        if &magic != FILE_MAGIC {
            bail!("Unsupported or corrupted encrypted snapshot header");
        }

        let mut u32_buf = [0u8; 4];
        inner.read_exact(&mut u32_buf)?;
        let _flags = u32::from_le_bytes(u32_buf);

        inner.read_exact(&mut u32_buf)?;
        let iterations = u32::from_le_bytes(u32_buf);
        if iterations == 0 || iterations > 5_000_000 {
            bail!("Invalid KDF iteration count in archive");
        }

        let mut salt = [0u8; 16];
        let mut base_nonce = [0u8; 12];
        inner.read_exact(&mut salt)?;
        inner.read_exact(&mut base_nonce)?;

        let key = AesGcmKey::derive(password, &salt, iterations)?;
        Ok(Self {
            inner,
            key,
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
        let aad = build_chunk_aad(
            self.chunk_index,
            final_flag,
            compressed_flag,
            plain_len as u32,
            stored_len as u32,
        );
        let decrypted = self.key.decrypt_chunk(&nonce, &aad, &cipher, &tag)?;
        let plain = if compressed_flag == 1 {
            decompress_mszip(&decrypted, plain_len)?
        } else {
            if decrypted.len() != plain_len {
                bail!("Plain chunk length mismatch");
            }
            decrypted
        };

        self.chunk_index += 1;
        self.saw_final = final_flag != 0;
        self.plain_buf = plain;
        self.pos = 0;

        if self.saw_final {
            let mut trailing = [0u8; 1];
            if self.inner.read(&mut trailing)? != 0 {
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

fn validate_relative_archive_path(rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.contains('\\') || rel.contains(':') {
        bail!("Unsafe archive entry path: {rel}");
    }
    let p = Path::new(rel);
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            _ => bail!("Disallowed path component in archive: {rel}"),
        }
    }
    if clean.as_os_str().is_empty() {
        bail!("Empty relative archive path");
    }
    Ok(clean)
}

fn collect_snapshot_files(root: &Path, cur: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    let entries = fs::read_dir(cur).with_context(|| format!("read_dir {}", cur.display()))?;
    let mut sorted: Vec<_> = entries.flatten().collect();
    sorted.sort_by_key(|e| e.file_name());

    for entry in sorted {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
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
            out.push((rel, p));
        }
    }
    Ok(())
}

/// Compress and AES-256-GCM encrypt all backed-up payload directories/files inside `snapshot_dir`
/// into `snapshot.rrbak`, keeping `backup_manifest.json` and `BACKUP_SUMMARY.txt` readable.
pub fn encrypt_snapshot_dir(snapshot_dir: &Path, password: &str) -> Result<ArchiveStats> {
    if password.is_empty() {
        bail!("Password cannot be empty");
    }
    let mut files = Vec::new();
    collect_snapshot_files(snapshot_dir, snapshot_dir, &mut files)?;

    let archive_path = snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE);
    let tmp_path = snapshot_dir.join("snapshot.rrbak.tmp");
    let _ = fs::remove_file(&tmp_path);

    let mut stats = ArchiveStats::default();
    {
        let out_file = BufWriter::new(File::create(&tmp_path)?);
        let mut enc = ChunkEncryptWriter::create(out_file, password)?;
        enc.write_all(STREAM_MAGIC)?;

        let mut io_buf = vec![0u8; 64 * 1024];
        for (rel, full_path) in &files {
            let rel_bytes = rel.as_bytes();
            if rel_bytes.len() > u16::MAX as usize {
                bail!("Path too long for archive: {rel}");
            }
            let mut src_f = File::open(full_path)?;
            let file_len = src_f.metadata()?.len();

            enc.write_all(&(rel_bytes.len() as u16).to_le_bytes())?;
            enc.write_all(rel_bytes)?;
            enc.write_all(&file_len.to_le_bytes())?;

            let mut remaining = file_len;
            while remaining > 0 {
                let want = io_buf.len().min(remaining as usize);
                let n = src_f.read(&mut io_buf[..want])?;
                if n == 0 {
                    bail!("Unexpected EOF reading {}", full_path.display());
                }
                enc.write_all(&io_buf[..n])?;
                remaining -= n as u64;
            }
            stats.files += 1;
            stats.raw_bytes += file_len;
        }
        // End-of-archive sentinel
        enc.write_all(&0u16.to_le_bytes())?;
        enc.finish()?;
    }

    if archive_path.exists() {
        let _ = fs::remove_file(&archive_path);
    }
    fs::rename(&tmp_path, &archive_path)?;
    stats.archive_bytes = fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0);

    // Clean up plaintext payload folders/files now that snapshot.rrbak is safely committed
    if let Ok(entries) = fs::read_dir(snapshot_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if SKIP_TOP_FILES.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let p = entry.path();
            if let Ok(meta) = fs::symlink_metadata(&p) {
                if meta.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }

    Ok(stats)
}

/// Decrypt & decompress `rrbak_path` into `dest_dir` after verifying password and GCM tags.
pub fn decrypt_snapshot_archive(
    rrbak_path: &Path,
    dest_dir: &Path,
    password: &str,
) -> Result<ArchiveStats> {
    if password.is_empty() {
        bail!("Password cannot be empty");
    }
    let file = BufReader::new(
        File::open(rrbak_path).with_context(|| format!("Cannot open {}", rrbak_path.display()))?,
    );
    let mut dec = ChunkDecryptReader::open(file, password)?;

    let mut smagic = [0u8; 8];
    dec.read_exact(&mut smagic)
        .context("Failed to read archive stream header")?;
    if &smagic != STREAM_MAGIC {
        bail!("Invalid archive stream header");
    }

    fs::create_dir_all(dest_dir)?;
    let mut stats = ArchiveStats {
        archive_bytes: fs::metadata(rrbak_path).map(|m| m.len()).unwrap_or(0),
        ..Default::default()
    };

    let mut io_buf = vec![0u8; 64 * 1024];
    loop {
        let mut len_buf = [0u8; 2];
        dec.read_exact(&mut len_buf)?;
        let path_len = u16::from_le_bytes(len_buf) as usize;
        if path_len == 0 {
            break;
        }
        let mut path_bytes = vec![0u8; path_len];
        dec.read_exact(&mut path_bytes)?;
        let rel_str = String::from_utf8(path_bytes).context("Non-UTF8 path in archive")?;
        let rel_path = validate_relative_archive_path(&rel_str)?;

        let mut size_buf = [0u8; 8];
        dec.read_exact(&mut size_buf)?;
        let file_len = u64::from_le_bytes(size_buf);

        let out_path = dest_dir.join(&rel_path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_f = BufWriter::new(File::create(&out_path)?);
        let mut remaining = file_len;
        while remaining > 0 {
            let want = io_buf.len().min(remaining as usize);
            dec.read_exact(&mut io_buf[..want])?;
            out_f.write_all(&io_buf[..want])?;
            remaining -= want as u64;
        }
        out_f.flush()?;

        stats.files += 1;
        stats.raw_bytes += file_len;
    }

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
        assert!(validate_relative_archive_path("Dev/SSH/id_ed25519").is_ok());
        assert!(validate_relative_archive_path("../escape").is_err());
        assert!(validate_relative_archive_path("a/../b").is_err());
        assert!(validate_relative_archive_path("/abs/path").is_err());
        assert!(validate_relative_archive_path(r"a\b").is_err());
        assert!(validate_relative_archive_path("C:/evil").is_err());
        assert!(validate_relative_archive_path("").is_err());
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
        // Large repetitive data (>5 MiB) to exercise multi-chunk boundary + MSZIP compression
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

        let stats = encrypt_snapshot_dir(&snap, "MyS3cretPass!").unwrap();
        assert_eq!(stats.files, 3);
        assert!(snap.join(ENCRYPTED_ARCHIVE_FILE).is_file());
        assert!(snap.join("backup_manifest.json").is_file());
        assert!(snap.join("BACKUP_SUMMARY.txt").is_file());
        assert!(!snap.join("Dev").exists());
        assert!(stats.archive_bytes < stats.raw_bytes);

        let rrbak = snap.join(ENCRYPTED_ARCHIVE_FILE);
        // Wrong password must fail before creating files
        let bad_dir = base.join("bad_out");
        assert!(decrypt_snapshot_archive(&rrbak, &bad_dir, "WrongPass").is_err());
        assert!(!bad_dir.join("Dev").exists());

        // Correct password restores byte-for-byte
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

        let _ = fs::remove_dir_all(&base);
    }
}
