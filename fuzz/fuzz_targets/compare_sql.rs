//! Two schemas as SQL (separated by a line `----`): compare never panics, a schema equals itself,
//! ids are unique, and every statement of the migration plan is valid PostgreSQL.
#![no_main]
use libfuzzer_sys::fuzz_target;
use open_schema_core::compare::{compare, Baseline, CompareOptions};
use open_schema_core::datasource::Datasources;
use open_schema_core::model::Schema;
use open_schema_core::plan::{plan, PlanOptions};
use open_schema_core::sql::{assemble, parse_file};

fn schema(text: &str) -> Option<Schema> {
    let (stmts, _) = parse_file(text).ok()?;
    Some(assemble(vec![("f.sql".into(), stmts)]).0)
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if text.contains('\0') {
        return; // pg_query takes C strings
    }
    let (a, b) = text.split_once("\n----\n").unwrap_or((text, ""));
    let (Some(p), Some(d)) = (schema(a), schema(b)) else { return };
    let ds = Datasources::parse("datasources: [{id: x, host: h, database: d, user: u}]").unwrap().datasources.remove(0);
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() };
    assert!(compare(&p, &p, None, &o).unwrap().changes.is_empty(), "a schema differs from itself");
    let c = compare(&p, &d, None, &o).unwrap();
    let mut ids: Vec<&str> = c.changes.iter().map(|x| x.id.as_str()).collect();
    ids.sort();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "duplicate ids");
    let base = Baseline { project: d.clone(), db: d.clone() };
    let _ = compare(&p, &d, Some(&base), &o).unwrap();
    let all: Vec<String> = c.changes.iter().map(|x| x.id.clone()).collect();
    for s in plan(&p, &d, &c, &all, &PlanOptions::default(), &o, None).unwrap().steps {
        assert!(pg_query::parse(&s.sql, 0).is_ok(), "invalid statement: {}", s.sql);
    }
});
