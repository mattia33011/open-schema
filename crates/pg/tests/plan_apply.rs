//! The plan and the `open-schema migrate` files run against a real Postgres 18: they must apply.
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

mod common;

use common::Pg;
use open_schema_core::compare::{compare, CompareOptions};
use open_schema_core::flyway::incremental;
use open_schema_core::model::Schema;
use open_schema_core::plan::{plan, Plan, PlanOptions};
use open_schema_core::sql::{assemble, parse_file};
use std::collections::BTreeSet;

fn sch(sql: &str) -> Schema {
    assemble(vec![("t.sql".into(), parse_file(sql).unwrap().0)]).0
}

/// Takes the database `name` from the state `db` to the state `project`, with every difference
/// selected. A second database gets the files `open-schema migrate` writes for the same change, one
/// transaction per file as Flyway runs them (versioned first, then the repeatable ones).
fn apply(pg: &Pg, name: &str, db: &str, project: &str) -> Plan {
    let migrated = format!("{name}_migrate");
    for d in [name, &migrated] {
        pg.psql("postgres", &format!("CREATE DATABASE {d}")).unwrap();
        pg.psql(d, db).unwrap();
    }
    let ds = pg.datasource("d1", name);
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    let (p, d) = (sch(project), sch(db));
    let cmp = compare(&p, &d, None, &o);
    let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    let plan = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o);
    let steps: Vec<&str> = plan.steps.iter().map(|s| s.sql.as_str()).collect();
    pg.psql(name, &format!("BEGIN;\n{}\nCOMMIT;", steps.join("\n"))).unwrap_or_else(|e| panic!("{name}: {e}\n{}", steps.join("\n")));
    if plan.excluded.is_empty() {
        let files = incremental(&p, &d, "202601010000", "change", "x", true).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let (mut versioned, repeatable): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.name.starts_with('V'));
        versioned.extend(repeatable);
        for f in versioned {
            pg.psql(&migrated, &format!("BEGIN;\n{}\nCOMMIT;", f.sql)).unwrap_or_else(|e| panic!("{migrated}, {}: {e}\n{}", f.name, f.sql));
        }
    }
    plan
}

#[test]
fn foreign_key_moved_away_from_a_dropped_table() {
    let Some(pg) = Pg::start(None) else { return };
    let base = "CREATE TABLE public.y (id int PRIMARY KEY); ";
    let c = |r: &str| format!("CREATE TABLE public.c (id int PRIMARY KEY, r int, CONSTRAINT c_fk FOREIGN KEY (r) REFERENCES public.{r} (id));");
    apply(&pg, "fk", &format!("CREATE TABLE public.x (id int PRIMARY KEY); {base}{}", c("x")), &format!("{base}{}", c("y")));
    assert_eq!(pg.value("fk", "SELECT confrelid::regclass FROM pg_constraint WHERE conname = 'c_fk'"), "y");
}
