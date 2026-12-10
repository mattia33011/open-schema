//! Any text as `datasources.yaml`: never panics; what parses writes back to itself.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::datasource::Datasources;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if let Ok(d) = Datasources::parse(text) {
        assert_eq!(Datasources::parse(&d.to_yaml()).as_ref(), Ok(&d));
    }
});
