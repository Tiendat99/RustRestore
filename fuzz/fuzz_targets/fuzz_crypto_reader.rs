#![no_main]

use libfuzzer_sys::fuzz_target;
use rust_restore::crypto::verify_snapshot_archive;
use rust_restore::win::unique_temp_path;

fuzz_target!(|data: &[u8]| {
    let path = unique_temp_path("rr_fuzz_archive");
    if std::fs::write(&path, data).is_ok() {
        let _ = verify_snapshot_archive(&path, "fuzz-password", None, |_, _| {});
        let _ = std::fs::remove_file(&path);
    }
});
