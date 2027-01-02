#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use rust_restore::win::{
    is_windows_reserved_name, validate_custom_restore_path, validate_manifest_subdir,
    validate_safe_cli_id, validate_safe_rel_path, validate_single_segment_name,
};

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = is_windows_reserved_name(s);
        let _ = validate_safe_rel_path(s);
        let _ = validate_manifest_subdir(s);
        let _ = validate_single_segment_name(s);
        let _ = validate_safe_cli_id(s);
        let _ = validate_custom_restore_path(Path::new(s));
    }
});
