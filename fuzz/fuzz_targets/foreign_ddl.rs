//! Any text in any source dialect: converting never panics, every produced statement parses as
//! Postgres, and planning the import of all of it never panics.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::import::foreign::{convert, NameStyle, SourceDialect};

fuzz_target!(|data: &[u8]| {
    let Some((&d, rest)) = data.split_first() else { return };
    let Ok(text) = std::str::from_utf8(rest) else { return };
    if text.contains('\0') {
        return;
    }
    let dialect = [SourceDialect::Mysql, SourceDialect::Mariadb, SourceDialect::Mssql, SourceDialect::Sqlite][d as usize % 4];
    let style = NameStyle { lowercase: d & 4 != 0, snake_case: d & 8 != 0 };
    let c = convert(text, dialect, "public", style);
    let mut all = String::new();
    for s in &c.statements {
        if !s.postgres.is_empty() {
            open_schema_core::sql::parse_file(&s.postgres).unwrap_or_else(|e| panic!("does not parse: {e}\n{}", s.postgres));
            all.push_str(&s.postgres);
            all.push('\n');
        }
    }
    let _ = open_schema_core::import::plan::plan(&Default::default(), &all, &Default::default(), None);
});
