#![no_main]

use libfuzzer_sys::fuzz_target;
use rust_restore::schedule::parse_scheduled_task_csv;
use rust_restore::targets::system::{parse_fonts_reg_entries, parse_netsh_profiles_output};

fuzz_target!(|data: &[u8]| {
    let _ = parse_fonts_reg_entries(data);
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = parse_scheduled_task_csv(s);
        let _ = parse_netsh_profiles_output(s);
    }
});
