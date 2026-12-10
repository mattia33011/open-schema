//! Any text as `.open-schema/targets.yaml`: never panics; what parses writes back to itself and
//! names only valid datasource ids (they become folder names).
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::datasource::{valid_id, Targets};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if let Ok(t) = Targets::parse(text) {
        assert!(t.0.values().all(|id| valid_id(id)));
        assert_eq!(Targets::parse(&t.to_yaml()), Ok(t));
    }
});
