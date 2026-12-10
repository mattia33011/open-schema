//! Any text: reading never panics, and every table read back writes and re-reads to itself.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::sql::{assemble, parse_file, write_table};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if text.contains('\0') {
        return; // pg_query takes C strings
    }
    let Ok((stmts, _)) = parse_file(text) else { return };
    let (schema, _) = assemble(vec![("f.sql".into(), stmts)]);
    for t in schema.tables.values() {
        let out = write_table(t);
        let (again, _) = parse_file(&out).expect("canonical output must parse");
        let (s2, _) = assemble(vec![("f.sql".into(), again)]);
        assert_eq!(s2.tables.get(&t.name), Some(t), "round trip changed the table:\n{out}");
    }
});
