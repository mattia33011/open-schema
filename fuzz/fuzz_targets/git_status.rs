//! Whatever `git status --porcelain=v2 -z` prints (or anything else): parsing never panics, and a
//! parsed status never lists an entry without a path.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = open_schema_core::git::parse_status(data) {
        assert!(s.entries.iter().all(|e| !e.path.is_empty()), "{s:?}");
    }
});
