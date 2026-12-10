//! Any text as a `.dbs`: reading never panics, and every Schema SQL file it produces parses.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::import::dbs::read_dbs;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let Ok(m) = read_dbs(text) else { return };
    for (path, content) in &m.files {
        if path.starts_with("schema/") && !content.contains('\0') {
            open_schema_core::sql::parse_file(content).unwrap_or_else(|e| panic!("{path} does not parse: {e}\n{content}"));
        }
        assert!(!path.contains("..") && !path.starts_with('/'), "unsafe path {path}");
    }
});
