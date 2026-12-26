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
    apply_with_data(pg, name, db, "", project)
}

/// As [`apply`], with rows or other state in the database that are not part of its schema.
fn apply_with_data(pg: &Pg, name: &str, db: &str, data: &str, project: &str) -> Plan {
    let migrated = format!("{name}_migrate");
    for d in [name, &migrated] {
        pg.psql("postgres", &format!("CREATE DATABASE {d}")).unwrap();
        pg.psql(d, &format!("{db}\n{data}")).unwrap();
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

#[test]
fn function_with_a_new_return_type_or_parameter_name() {
    let Some(pg) = Pg::start(None) else { return };
    let base = "CREATE OR REPLACE FUNCTION public.f(a int) RETURNS int LANGUAGE sql AS 'select 1';";
    apply(&pg, "ret", base, "CREATE OR REPLACE FUNCTION public.f(a int) RETURNS bigint LANGUAGE sql AS 'select 1::bigint';");
    apply(&pg, "arg", base, "CREATE OR REPLACE FUNCTION public.f(b int) RETURNS int LANGUAGE sql AS 'select 1';");
    for db in ["ret", "ret_migrate"] {
        assert_eq!(pg.value(db, "SELECT pg_get_function_result('public.f(int)'::regprocedure)"), "bigint", "{db}");
    }
    for db in ["arg", "arg_migrate"] {
        assert_eq!(pg.value(db, "SELECT pg_get_function_arguments('public.f(int)'::regprocedure)"), "b integer", "{db}");
    }
    // Used by a column default: left to the user, the rest still applies.
    let t = "CREATE TABLE public.t (id int DEFAULT public.f(1), n int);";
    let out = apply(&pg, "used", &format!("{base} CREATE TABLE public.t (id int DEFAULT public.f(1));"), &format!("CREATE OR REPLACE FUNCTION public.f(b int) RETURNS int LANGUAGE sql AS 'select 1'; {t}"));
    assert_eq!(out.excluded.len(), 1, "{:?}", out.excluded);
}

#[test]
fn enum_and_sequence_in_use() {
    let Some(pg) = Pg::start(None) else { return };
    let t = "CREATE TABLE public.t (id int PRIMARY KEY, m public.mood);";
    let labels = "SELECT string_agg(enumlabel, ',' ORDER BY enumsortorder) FROM pg_enum";
    apply(&pg, "en", &format!("CREATE TYPE public.mood AS ENUM ('a', 'b'); {t}"), &format!("CREATE TYPE public.mood AS ENUM ('z', 'a', 'm', 'b', 'c'); {t}"));
    for db in ["en", "en_migrate"] {
        assert_eq!(pg.value(db, labels), "z,a,m,b,c", "{db}");
    }
    let t = "CREATE TABLE public.t (id int PRIMARY KEY DEFAULT nextval('public.s'), n int);";
    apply_with_data(&pg, "seq", &format!("CREATE SEQUENCE public.s; {t}"), "INSERT INTO public.t (n) VALUES (1), (2);", &format!("CREATE SEQUENCE public.s INCREMENT BY 2; {t}"));
    for db in ["seq", "seq_migrate"] {
        assert_eq!(pg.value(db, "SELECT last_value FROM public.s"), "2", "{db}");
        assert_eq!(pg.value(db, "SELECT nextval('public.s')"), "4", "{db}");
    }
    // A default with the new value: the value is added now, the default at the next apply.
    let old = "CREATE TYPE public.mood AS ENUM ('a'); CREATE TABLE public.t (m public.mood);";
    let new = "CREATE TYPE public.mood AS ENUM ('a', 'c'); CREATE TABLE public.t (m public.mood DEFAULT 'c');";
    let out = apply(&pg, "used", old, new);
    assert_eq!(out.excluded.len(), 1, "{:?}", out.excluded);
}

#[test]
fn column_type_changed_together_with_its_default() {
    let Some(pg) = Pg::start(None) else { return };
    let t = |c: &str| format!("CREATE TABLE public.t (id int PRIMARY KEY, n {c});");
    let info = "SELECT format_type(a.atttypid, NULL) || ' ' || coalesce(pg_get_expr(d.adbin, d.adrelid), '-') || ' ' || a.attidentity::text \
                FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum WHERE a.attrelid = 'public.t'::regclass AND a.attname = 'n'";
    for (name, after, want) in [
        ("changed", "int DEFAULT 1", "integer 1"),
        ("same", "int DEFAULT '1'", "integer 1"),
        ("removed", "int", "integer -"),
        ("identity", "int GENERATED ALWAYS AS IDENTITY", "integer - a"),
    ] {
        let before = if name == "identity" { "text NOT NULL DEFAULT '1'" } else { "text DEFAULT '1'" };
        apply(&pg, name, &t(before), &t(after));
        for db in [name.to_string(), format!("{name}_migrate")] {
            assert_eq!(pg.value(&db, info).trim_end(), want.trim_end(), "{db}");
        }
    }
}
