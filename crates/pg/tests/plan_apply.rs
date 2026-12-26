//! The plan and the `open-schema migrate` files run against a real Postgres 18: they must apply.
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

mod common;

use common::Pg;
use open_schema_core::compare::{compare, CompareOptions};
use open_schema_core::flyway::incremental;
use open_schema_core::model::Schema;
use open_schema_core::plan::{plan, Plan, PlanOptions};
use open_schema_core::sql::{assemble, parse_file};
use open_schema_db::secret::{Keyring, Secrets};
use open_schema_pg::connect::connect;
use open_schema_pg::introspect::introspect;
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
    let new = "CREATE TYPE public.mood AS ENUM ('a', 'c'); CREATE TABLE public.t (m public.mood DEFAULT 'c'::public.m);";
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

struct NoKeyring;

impl Keyring for NoKeyring {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The schema of the database `name` as Apply reads it.
fn read(pg: &Pg, name: &str) -> Schema {
    let ds = pg.datasource("d1", name);
    let env = |_: &str| None;
    let secrets = Secrets { keyring: &NoKeyring, pgpass: None, env: &env };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let mut c = connect(&ds, &secrets).await.unwrap();
        introspect(&mut c, &ds, true).await.unwrap().0
    })
}

/// One Apply of every difference between the database `name` and `project`.
fn apply_all(pg: &Pg, name: &str, project: &str) -> Plan {
    let ds = pg.datasource("d1", name);
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    let (p, d) = (sch(project), read(pg, name));
    let cmp = compare(&p, &d, None, &o);
    let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    let plan = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o);
    let sql = plan.steps.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>().join("\n");
    pg.psql(name, &format!("BEGIN;\n{sql}\nCOMMIT;")).unwrap_or_else(|e| panic!("{name}: {e}\n{sql}"));
    plan
}

/// Runs the files `open-schema migrate` writes from `old` to `new`.
fn flyway(pg: &Pg, name: &str, old: &str, new: &str) {
    let files = incremental(&sch(new), &sch(old), "202601010000", "change", "x", true).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    // A `.conf` file says that Flyway runs its script outside a transaction.
    let (confs, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.name.ends_with(".conf"));
    let (mut versioned, repeatable): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.name.starts_with('V'));
    versioned.extend(repeatable);
    for f in versioned {
        let outside = confs.iter().any(|c| c.name == format!("{}.conf", f.name));
        let sql = if outside { f.sql.clone() } else { format!("BEGIN;\n{}\nCOMMIT;", f.sql) };
        pg.psql(name, &sql).unwrap_or_else(|e| panic!("{name}, {}: {e}\n{}", f.name, f.sql));
    }
}

/// Applies `project` to a database in the state `db`, twice: what the first Apply leaves out the
/// second one does, and then no difference remains. `open-schema migrate` gets there with the same
/// change, or, when something has to wait, with `values` (the enum change) committed first.
/// Returns the items the first Apply left out.
fn apply_twice(pg: &Pg, name: &str, db: &str, values: &str, project: &str) -> Vec<String> {
    let migrated = format!("{name}_migrate");
    for d in [name, &migrated] {
        pg.psql("postgres", &format!("CREATE DATABASE {d}")).unwrap();
        pg.psql(d, db).unwrap();
    }
    let first = apply_all(pg, name, project);
    let second = apply_all(pg, name, project);
    assert!(second.excluded.is_empty(), "{name}: {:?}", second.excluded);
    let mut left: Vec<String> = first.excluded.into_iter().map(|(item, _)| item).collect();
    left.sort();
    if left.is_empty() {
        assert!(second.steps.is_empty(), "{name}: {:?}", second.steps);
        flyway(pg, &migrated, db, project);
    } else {
        assert!(incremental(&sch(project), &sch(db), "202601010000", "change", "x", true).is_err(), "{name}");
        flyway(pg, &migrated, db, values);
        flyway(pg, &migrated, values, project);
    }
    for d in [name, &migrated] {
        let ds = pg.datasource("d1", d);
        let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
        let changes = compare(&sch(project), &read(pg, d), None, &o).changes;
        assert!(changes.is_empty(), "{d}: {:?}", changes.iter().map(|c| &c.id).collect::<Vec<_>>());
    }
    left
}

/// The three cases of the review of pull request 98, with `extra` in the database and the Project.
fn review_cases(pg: &Pg, prefix: &str, extra: &str) -> [Vec<String>; 3] {
    let enum_of = |values: &str| format!("CREATE TYPE public.m AS ENUM ({values}); {extra}");
    let t = "CREATE TABLE public.t (id int PRIMARY KEY);";
    let db = format!("{} {t}", enum_of("'a'"));
    let values = format!("{} {t}", enum_of("'a', 'c'"));
    let new = enum_of("'a', 'c'");
    let u = "CREATE TABLE public.u (id int PRIMARY KEY, m public.m DEFAULT 'c'::public.m);";
    let fk = "CREATE TABLE public.t (id int PRIMARY KEY, u_id int, CONSTRAINT t_u FOREIGN KEY (u_id) REFERENCES public.u (id));";
    [
        apply_twice(pg, &format!("{prefix}_fk"), &db, &values, &format!("{new} {u} {fk}")),
        apply_twice(pg, &format!("{prefix}_index"), &db, &values, &format!("{new} CREATE TABLE public.t (id int PRIMARY KEY, m public.m DEFAULT 'c'::public.m); CREATE INDEX t_m ON public.t (m);")),
        apply_twice(pg, &format!("{prefix}_view"), &db, &values, &format!("{new} {t} {u} CREATE VIEW public.v AS SELECT id FROM public.u;")),
    ]
}

#[test]
fn what_depends_on_a_change_that_waits_for_a_value_waits_too() {
    let Some(pg) = Pg::start(None) else { return };
    // A column uses the enum: the values are added, the rest waits.
    let [fk, index, view] = review_cases(&pg, "used", "CREATE TABLE public.k (m public.m);");
    assert_eq!(fk, ["fk:public.t:t_u", "table:public.u"]);
    assert_eq!(index, ["column:public.t.m", "index:public.t:t_m"]);
    assert_eq!(view, ["table:public.u", "view:public.v"]);
}

#[test]
fn an_enum_nothing_uses_is_created_again_and_everything_applies_at_once() {
    let Some(pg) = Pg::start(None) else { return };
    for left in review_cases(&pg, "unused", "") {
        assert!(left.is_empty(), "{left:?}");
    }
}

#[test]
fn the_whole_chain_waits() {
    let Some(pg) = Pg::start(None) else { return };
    let e = |values: &str| format!("CREATE TYPE public.m AS ENUM ({values}); CREATE TABLE public.k (m public.m);");
    let old = "CREATE TABLE public.t (id int PRIMARY KEY);";
    // Each thing here needs the one before it, starting from a default with the new value.
    let new = "CREATE TABLE public.u (id int PRIMARY KEY, n int, m public.m DEFAULT 'c'::public.m);
        CREATE TABLE public.w (id int PRIMARY KEY, u_id int, CONSTRAINT w_u FOREIGN KEY (u_id) REFERENCES public.u (id));
        CREATE TABLE public.t (id int PRIMARY KEY, m public.m DEFAULT 'c'::public.m, z boolean GENERATED ALWAYS AS (m IS NULL) STORED,
            w_id int, CONSTRAINT t_check CHECK (m IS NOT NULL OR id > 0), CONSTRAINT t_w FOREIGN KEY (w_id) REFERENCES public.w (id));
        CREATE VIEW public.a AS SELECT id FROM public.u;
        CREATE VIEW public.b AS SELECT id FROM public.a;
        GRANT SELECT ON TABLE public.w TO PUBLIC;
        CREATE FUNCTION public.f() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';
        CREATE TRIGGER t_m BEFORE UPDATE OF m ON public.t FOR EACH ROW EXECUTE FUNCTION public.f();";
    let left = apply_twice(&pg, "chain", &format!("{} {old}", e("'a'")), &format!("{} {old}", e("'a', 'c'")), &format!("{} {new}", e("'a', 'c'")));
    for item in ["table:public.u", "table:public.w", "column:public.t.m", "column:public.t.z", "constraint:public.t:t_check", "view:public.a", "view:public.b", "grants:public.w", "trigger:public.t"] {
        assert!(left.iter().any(|x| x == item), "{item}: {left:?}");
    }
    // `t_w` and `w_id` need only `w`, which waits; `w_id` itself does not.
    assert!(left.iter().any(|x| x == "fk:public.t:t_w") && !left.iter().any(|x| x == "column:public.t.w_id"), "{left:?}");
}

#[test]
fn what_a_waiting_view_still_reads_stays() {
    let Some(pg) = Pg::start(None) else { return };
    let e = |values: &str| format!("CREATE TYPE public.m AS ENUM ({values});");
    let old = "CREATE TABLE public.t (id int PRIMARY KEY, m public.m, n int);
        CREATE TABLE public.gone (id int);
        CREATE VIEW public.v AS SELECT t.n FROM public.t, public.gone WHERE (t.id = gone.id);";
    let new = "CREATE TABLE public.t (id int PRIMARY KEY, m public.m);
        CREATE VIEW public.v AS SELECT id FROM public.t WHERE (m = 'c'::public.m);";
    let left = apply_twice(&pg, "held", &format!("{} {old}", e("'a'")), &format!("{} {old}", e("'a', 'c'")), &format!("{} {new}", e("'a', 'c'")));
    assert_eq!(left, ["column:public.t.n", "table:public.gone", "view:public.v"]);
}

/// Apart from the others: a sequence with `OWNED BY` in its `CREATE` still shows as different
/// afterwards, because the database is read as `CREATE SEQUENCE` plus `ALTER SEQUENCE`.
#[test]
fn owned_by_a_column_that_waits() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE TYPE public.m AS ENUM ('a'); CREATE TABLE public.k (m public.m); CREATE SEQUENCE public.s;").unwrap();
    let new = "CREATE TYPE public.m AS ENUM ('a', 'c'); CREATE TABLE public.k (m public.m); CREATE SEQUENCE public.s OWNED BY public.u.n;
        CREATE TABLE public.u (n int, m public.m DEFAULT 'c'::public.m);";
    let first = apply_all(&pg, "postgres", new);
    assert!(first.excluded.iter().any(|(item, _)| item == "sequence:public.s"), "{:?}", first.excluded);
    let second = apply_all(&pg, "postgres", new);
    assert!(second.excluded.is_empty(), "{:?}", second.excluded);
    assert_eq!(pg.value("postgres", "SELECT pg_get_serial_sequence('public.u', 'n')"), "public.s");
}

#[test]
fn a_function_created_again_asks_to_confirm_the_lost_privileges() {
    let Some(pg) = Pg::start(None) else { return };
    let f = |a: &str| format!("CREATE OR REPLACE FUNCTION public.f({a} int) RETURNS int LANGUAGE sql SECURITY DEFINER AS 'select 1';");
    let p = apply(&pg, "priv", &format!("{} REVOKE EXECUTE ON FUNCTION public.f(int) FROM PUBLIC;", f("a")), &f("b"));
    assert!(p.steps.iter().any(|s| s.sql.starts_with("DROP FUNCTION") && s.destructive), "{:?}", p.steps);
}

#[test]
fn a_sequence_that_changes_type_keeps_its_stated_limit() {
    let Some(pg) = Pg::start(None) else { return };
    apply(&pg, "widen", "CREATE SEQUENCE public.s AS integer;", "CREATE SEQUENCE public.s AS bigint MAXVALUE 2147483647;");
    for db in ["widen", "widen_migrate"] {
        assert_eq!(pg.value(db, "SELECT max_value FROM pg_sequences WHERE sequencename = 's'"), "2147483647", "{db}");
    }
}

#[test]
fn a_sequence_value_outside_the_new_limits_restarts() {
    let Some(pg) = Pg::start(None) else { return };
    let last = "SELECT last_value FROM public.s";
    apply(&pg, "low", "CREATE SEQUENCE public.s;", "CREATE SEQUENCE public.s MINVALUE 5 START WITH 7;");
    apply(&pg, "down", "CREATE SEQUENCE public.s;", "CREATE SEQUENCE public.s INCREMENT BY -1;");
    // A value inside the new limits stays.
    apply_with_data(&pg, "kept", "CREATE SEQUENCE public.s;", "SELECT setval('public.s', 40);", "CREATE SEQUENCE public.s MINVALUE 5 MAXVALUE 90 START WITH 7;");
    for (db, want) in [("low", "7"), ("low_migrate", "7"), ("down", "-1"), ("down_migrate", "-1"), ("kept", "40"), ("kept_migrate", "40")] {
        assert_eq!(pg.value(db, last), want, "{db}");
    }
}

#[test]
fn what_is_evaluated_at_creation_waits_for_the_new_value() {
    let Some(pg) = Pg::start(None) else { return };
    let e = |values: &str| format!("CREATE TYPE public.m AS ENUM ({values}); CREATE TABLE public.k (m public.m);");
    let new = "CREATE FUNCTION public.g(x public.m DEFAULT 'c'::public.m) RETURNS int LANGUAGE sql AS 'select 1';
        CREATE DOMAIN public.d AS public.m DEFAULT 'c'::public.m;
        CREATE TABLE public.u (n int DEFAULT public.g(), x public.d);";
    let left = apply_twice(&pg, "made", &e("'a'"), &e("'a', 'c'"), &format!("{} {new}", e("'a', 'c'")));
    assert_eq!(left, ["function:public.g", "table:public.u", "type:public.d"]);
}
