//! Any text: reading a migration header, cleaning a description and stepping a timestamp never
//! panic; what a header may carry is a safe git revision that survives writing and re-reading.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::flyway::{baseline, clean_desc, file_name, next_ts, parse_from};
use open_schema_core::model::Schema;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if let Some(rev) = parse_from(text) {
        assert!(!rev.is_empty() && rev.len() <= 100 && !rev.starts_with('-') && !rev.contains(".."), "{rev:?}");
        assert!(rev.chars().all(|c| c.is_ascii_alphanumeric() || "/._-~^@".contains(c)), "{rev:?}");
        let files = baseline(&Schema::default(), "202601010000", &rev).unwrap();
        assert_eq!(parse_from(&files[0].sql).as_deref(), Some(rev.as_str()));
    }
    // Whatever the text, a written header never carries a newline-injected second line.
    for f in baseline(&Schema::default(), "202601010000", text).unwrap() {
        assert!(f.sql.lines().take(2).all(|l| l.starts_with("-- ")), "{:?}", f.sql);
    }
    let d = clean_desc(text);
    assert!(!d.is_empty() && d.len() <= 60 && !d.starts_with('_') && !d.ends_with('_'), "{d:?}");
    assert!(d.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'), "{d:?}");
    assert_eq!(clean_desc(&d), d);
    let name = file_name("202601010000", text);
    assert!(name.ends_with(".sql") && !name.contains(['/', '\\', '\0']), "{name:?}");
    if let Ok(n) = next_ts(text) {
        assert!(n.len() == 12 && n.bytes().all(|b| b.is_ascii_digit()) && n.as_str() > text, "{text:?} -> {n:?}");
    }
});
