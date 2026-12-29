//! Any text as a SQLite file: reading never panics, and what is written reads back to itself.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::dialect::Dialect;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let lang = Dialect::Sqlite.language().unwrap();
    if let Ok(e) = lang.normalize_expr(text) {
        assert_eq!(lang.normalize_expr(&e).as_ref(), Ok(&e));
    }
    let Ok((schema, _)) = lang.read("f.sql", text) else { return };
    for t in schema.tables.values() {
        let out = lang.write_table(t);
        let (again, _) = lang.read("f.sql", &out).expect("canonical output must parse");
        assert_eq!(again.tables.get(&t.name), Some(t), "round trip changed the table:\n{out}");
    }
});
