//! Any text: diagram parsing never panics, and a parsed diagram writes and re-reads to itself.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::project::Diagram;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let Ok(mut d) = Diagram::parse(text) else { return };
    let out = d.to_yaml();
    let back = Diagram::parse(&out).expect("canonical output must parse");
    d.sort();
    assert_eq!(back, d, "{out}");
});
