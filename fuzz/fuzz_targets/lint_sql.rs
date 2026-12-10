//! Any SQL read as a Project: lint and usages never panic, and every issue names its object.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::lint::{lint, usages};
use open_schema_core::project::Config;
use open_schema_core::sql::{assemble, parse_file};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if text.contains('\0') {
        return;
    }
    let Ok((stmts, _)) = parse_file(text) else { return };
    let (schema, _) = assemble(vec![("f.sql".into(), stmts)]);
    for i in lint(&schema, &Config::new("f")) {
        assert!(i.object.is_some(), "{i:?}");
    }
    for q in schema.tables.keys() {
        let _ = usages(&schema, &Default::default(), q, None);
        if let Some(c) = schema.tables[q].columns.first() {
            let _ = usages(&schema, &Default::default(), q, Some(&c.name));
        }
    }
});
