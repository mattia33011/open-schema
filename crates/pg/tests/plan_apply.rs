//! The plan and the `open-schema migrate` files run against a real Postgres 18: they must apply.
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

mod common;

use common::Pg;
use open_schema_core::compare::{Baseline, CompareOptions, Comparison};
use open_schema_core::ddl::full_script;
use open_schema_core::flyway::{baseline, incremental};
use open_schema_core::model::Schema;
use open_schema_core::plan::{plan, Plan, PlanOptions};
use open_schema_core::sql::{assemble, parse_file};
use open_schema_db::secret::{Keyring, Secrets};
use open_schema_pg::connect::connect;
use open_schema_pg::introspect::introspect;
use std::collections::{BTreeMap, BTreeSet};

fn compare(project: &Schema, db: &Schema, base: Option<&Baseline>, o: &CompareOptions) -> Comparison {
    open_schema_core::compare::compare(project, db, base, o).unwrap()
}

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
    let plan = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o, Some("18.1")).unwrap();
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
    let e = |values: &str, default: &str| format!("CREATE TYPE public.mood AS ENUM ({values}); CREATE TABLE public.t (m public.mood{default});");
    let left = apply_twice(&pg, "used", &e("'a'", ""), &e("'a', 'c'", ""), &e("'a', 'c'", " DEFAULT 'c'::public.mood"));
    assert_eq!(left, ["column:public.t.m"]);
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
    let plan = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o, Some("18.1")).unwrap();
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
    apply_twice_with_data(pg, name, db, "", values, project)
}

/// As [`apply_twice`], with rows in the two databases.
fn apply_twice_with_data(pg: &Pg, name: &str, db: &str, data: &str, values: &str, project: &str) -> Vec<String> {
    let migrated = format!("{name}_migrate");
    for d in [name, &migrated] {
        pg.psql("postgres", &format!("CREATE DATABASE {d}")).unwrap();
        pg.psql(d, &format!("{db}\n{data}")).unwrap();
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

#[test]
fn renamed_table_with_triggers() {
    let Some(pg) = Pg::start(None) else { return };
    let f = "CREATE FUNCTION public.tg() RETURNS trigger LANGUAGE plpgsql AS 'begin new.n := new.n + 1; return new; end';";
    let trigger = |name: &str, table: &str, when: &str| format!("CREATE TRIGGER {name} {when} ON public.{table} FOR EACH ROW EXECUTE FUNCTION public.tg();");
    let old = format!("{f} CREATE TABLE public.old_t (id int CONSTRAINT t_pk PRIMARY KEY, n int); {} {}", trigger("trg", "old_t", "BEFORE INSERT"), trigger("trg2", "old_t", "BEFORE DELETE"));
    let new = |when: &str| format!("{f}\n-- @prior old_t\nCREATE TABLE public.new_t (id int CONSTRAINT t_pk PRIMARY KEY, n int); {} {}", trigger("trg", "new_t", when), trigger("trg2", "new_t", "BEFORE DELETE"));
    // The trigger follows the table: unchanged, it is not a difference.
    let unchanged = new("BEFORE INSERT");
    let ds = pg.datasource("d1", "x");
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    let ids: Vec<String> = compare(&sch(&unchanged), &sch(&old), None, &o).changes.into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["table:public.new_t"]);
    for (name, project) in [("same", unchanged), ("changed", new("BEFORE INSERT OR UPDATE"))] {
        let left = apply_twice_with_data(&pg, name, &old, "INSERT INTO public.old_t VALUES (1, 1);", "", &project);
        assert!(left.is_empty(), "{left:?}");
        for db in [name.to_string(), format!("{name}_migrate")] {
            pg.psql(&db, "INSERT INTO public.new_t VALUES (2, 1);").unwrap();
            assert_eq!(pg.value(&db, "SELECT string_agg(n::text, ',' ORDER BY id) FROM public.new_t"), "2,2", "{db}");
        }
    }
}

#[test]
fn type_of_a_column_read_by_views() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE keeper; CREATE ROLE reader;").unwrap();
    let f = "CREATE FUNCTION public.tg() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';";
    let schema = |a: &str| {
        format!(
            "{f}
             CREATE TABLE public.t (id int PRIMARY KEY, a {a}, b int);
             CREATE TABLE public.u (a {a});
             CREATE VIEW public.v AS SELECT id, a FROM public.t;
             COMMENT ON VIEW public.v IS 'the view';
             COMMENT ON COLUMN public.v.a IS 'the column';
             CREATE VIEW public.w AS SELECT id FROM public.v;
             CREATE MATERIALIZED VIEW public.m AS SELECT a FROM public.t;
             COMMENT ON MATERIALIZED VIEW public.m IS 'the copy';
             CREATE INDEX m_a ON public.m (a);
             CREATE VIEW public.j AS SELECT t.id FROM public.t JOIN public.u USING (a);
             CREATE VIEW public.other AS SELECT b FROM public.t;
             CREATE VIEW public.s AS SELECT id, a, b FROM public.t;
             CREATE VIEW public.r AS SELECT t.*::public.t AS t FROM public.t;
             CREATE TRIGGER v_tg INSTEAD OF INSERT ON public.v FOR EACH ROW EXECUTE FUNCTION public.tg();
             GRANT SELECT ON TABLE public.v TO reader;
             GRANT SELECT ON TABLE public.w TO reader;"
        )
    };
    let db = format!("{} ALTER VIEW public.v OWNER TO keeper; GRANT SELECT ON TABLE public.t TO keeper;", schema("int"));
    // Widened, and changed to another type altogether.
    for (name, to) in [("wide", "bigint"), ("text", "text")] {
        let left = apply_twice_with_data(&pg, name, &db, "INSERT INTO public.t VALUES (1, 2, 3); INSERT INTO public.u VALUES (2); REFRESH MATERIALIZED VIEW public.m;", "", &schema(to));
        assert!(left.is_empty(), "{left:?}");
        // A view that reads none of the changed columns is left alone.
        let plan = incremental(&sch(&schema(to)), &sch(&db), "202601010000", "change", "x", true).unwrap();
        assert!(!plan[0].sql.contains("public.other"), "{}", plan[0].sql);
        for db in [name.to_string(), format!("{name}_migrate")] {
            assert_eq!(pg.value(&db, "SELECT count(*) FROM public.w, public.m, public.j"), "1", "{db}");
            assert_eq!(pg.value(&db, "SELECT concat_ws(', ', obj_description('public.v'::regclass), col_description('public.v'::regclass, 2), obj_description('public.m'::regclass))"), "the view, the column, the copy", "{db}");
            assert_eq!(pg.value(&db, "SELECT count(*) FROM pg_indexes WHERE indexname = 'm_a'"), "1", "{db}");
            assert_eq!(pg.value(&db, "SELECT count(*) FROM pg_trigger WHERE tgname = 'v_tg'"), "1", "{db}");
            assert_eq!(pg.value(&db, "SELECT has_table_privilege('reader', 'public.v', 'SELECT') AND has_table_privilege('reader', 'public.w', 'SELECT')"), "t", "{db}");
        }
        // `migrate` does not know the owner: the Project does not state one.
        assert_eq!(pg.value(name, "SELECT viewowner FROM pg_views WHERE viewname = 'v'"), "keeper");
    }
}

#[test]
fn views_of_a_column_change_that_waits_are_left_alone() {
    let Some(pg) = Pg::start(None) else { return };
    let schema = |values: &str, column: &str| {
        format!(
            "CREATE TYPE public.e AS ENUM ({values}); CREATE TABLE public.k (e public.e);
             CREATE FUNCTION public.tg() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';
             CREATE TABLE public.t (id int PRIMARY KEY, m {column});
             CREATE VIEW public.v AS SELECT id, m FROM public.t;
             COMMENT ON VIEW public.v IS 'kept';
             CREATE TRIGGER v_tg INSTEAD OF INSERT ON public.v FOR EACH ROW EXECUTE FUNCTION public.tg();
             GRANT SELECT ON TABLE public.v TO PUBLIC;"
        )
    };
    let (db, values) = (schema("'a'", "text"), schema("'a', 'c'", "text"));
    let left = apply_twice(&pg, "held_view", &db, &values, &schema("'a', 'c'", "public.e DEFAULT 'c'::public.e"));
    assert_eq!(left, ["column:public.t.m", "view:public.v"]);
}

#[test]
fn what_uses_a_column_that_becomes_generated_is_created_again() {
    let Some(pg) = Pg::start(None) else { return };
    let schema = |b: &str| {
        format!(
            "CREATE TABLE public.r (b int PRIMARY KEY);
             CREATE TABLE public.t (id int PRIMARY KEY, a int, b int {b}, c int,
               CONSTRAINT t_bc UNIQUE (b, c), CONSTRAINT t_lt CHECK (b < c), CONSTRAINT t_pos CHECK (b > 0));
             ALTER TABLE public.t ADD CONSTRAINT t_r FOREIGN KEY (b) REFERENCES public.r (b);
             COMMENT ON COLUMN public.t.b IS 'twice a';
             CREATE INDEX t_b_idx ON public.t (b);
             CREATE INDEX t_cb_idx ON public.t (c, b);
             CREATE INDEX t_expr_idx ON public.t ((b + 1));
             CREATE INDEX t_part_idx ON public.t (a) WHERE (b > 0);
             CREATE UNIQUE INDEX t_u ON public.t (b);
             CREATE TABLE public.one (x int PRIMARY KEY, b int, CONSTRAINT one_t FOREIGN KEY (b) REFERENCES public.t (b));
             CREATE TABLE public.two (b int, c int, CONSTRAINT two_t FOREIGN KEY (b, c) REFERENCES public.t (b, c));
             CREATE VIEW public.v AS SELECT b FROM public.t;"
        )
    };
    let data = "INSERT INTO public.r VALUES (2), (4); INSERT INTO public.t VALUES (1, 1, 2, 3), (2, 2, 4, 5);
                INSERT INTO public.one VALUES (1, 2); INSERT INTO public.two VALUES (4, 5);";
    let left = apply_twice_with_data(&pg, "gen", &schema(""), data, "", &schema("GENERATED ALWAYS AS (a * 2) STORED"));
    assert!(left.is_empty(), "{left:?}");
    for db in ["gen", "gen_migrate"] {
        assert_eq!(pg.value(db, "SELECT count(*) FROM pg_indexes WHERE indexname LIKE 't\\_%'"), "7", "{db}");
        assert_eq!(pg.value(db, "SELECT count(*) FROM pg_constraint WHERE conname IN ('t_bc', 't_lt', 't_pos', 't_r', 'one_t', 'two_t') AND convalidated"), "6", "{db}");
        assert_eq!(pg.value(db, "SELECT col_description('public.t'::regclass, attnum) FROM pg_attribute WHERE attrelid = 'public.t'::regclass AND attname = 'b'"), "twice a", "{db}");
        assert_eq!(pg.value(db, "SELECT string_agg(b::text, ',' ORDER BY b) FROM public.v"), "2,4", "{db}");
    }
}

#[test]
fn stored_to_virtual_keeps_the_checks_and_a_waiting_column_keeps_its_index() {
    let Some(pg) = Pg::start(None) else { return };
    let t = |kind: &str| format!("CREATE TABLE public.t (a int, c int, b int GENERATED ALWAYS AS (a * 2) {kind}, CONSTRAINT t_bc CHECK (b <> c));");
    let left = apply_twice_with_data(&pg, "virtual", &t("STORED"), "INSERT INTO public.t (a, c) VALUES (1, 1);", "", &t("VIRTUAL"));
    assert!(left.is_empty(), "{left:?}");
    for db in ["virtual", "virtual_migrate"] {
        assert_eq!(pg.value(db, "SELECT count(*) FROM pg_constraint WHERE conname = 't_bc'"), "1", "{db}");
    }
    let schema = |values: &str, b: &str| format!("CREATE TYPE public.m AS ENUM ({values}); CREATE TABLE public.k (m public.m); CREATE TABLE public.t (m public.m, b boolean {b}); CREATE INDEX t_b ON public.t (b);");
    let new = schema("'a', 'c'", "GENERATED ALWAYS AS (m = 'c'::public.m) STORED");
    let left = apply_twice(&pg, "waits", &schema("'a'", ""), &schema("'a', 'c'", ""), &new);
    assert_eq!(left, ["column:public.t.b"]);
    assert_eq!(pg.value("waits", "SELECT count(*) FROM pg_indexes WHERE indexname = 't_b'"), "1");
}

#[test]
fn a_self_reference_to_a_unique_index_creates_on_an_empty_database() {
    let Some(pg) = Pg::start(None) else { return };
    let sql = "CREATE TABLE public.t (id int PRIMARY KEY, code text, parent text);
               CREATE UNIQUE INDEX t_code ON public.t (code);
               ALTER TABLE public.t ADD CONSTRAINT t_p FOREIGN KEY (parent) REFERENCES public.t (code);
               CREATE TABLE public.c (id int PRIMARY KEY, code text, CONSTRAINT c_t FOREIGN KEY (code) REFERENCES public.t (code));";
    let schema = sch(sql);
    let files = baseline(&schema, "202601010000", "x").unwrap();
    let migrated: Vec<String> = files.into_iter().map(|f| f.sql).collect();
    for (name, script) in [("script", full_script(&schema).unwrap().join("\n")), ("baseline", format!("BEGIN;\n{}\nCOMMIT;", migrated.join("\n")))] {
        pg.psql("postgres", &format!("CREATE DATABASE {name}")).unwrap();
        pg.psql(name, &script).unwrap_or_else(|e| panic!("{name}: {e}\n{script}"));
        let ds = pg.datasource("d1", name);
        let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
        let changes = compare(&schema, &read(&pg, name), None, &o).changes;
        assert!(changes.is_empty(), "{name}: {:?}", changes.iter().map(|c| &c.id).collect::<Vec<_>>());
    }
}

#[test]
fn rename_retype_and_generated_column_together() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE viewer;").unwrap();
    let f = "CREATE FUNCTION public.tg() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';";
    let schema = |table: &str, a: &str, b: &str| {
        format!(
            "CREATE TABLE public.{table} (id int CONSTRAINT k PRIMARY KEY, a {a}, b int {b}, code text, parent text);
             CREATE INDEX x_b ON public.{table} (b, a);
             CREATE UNIQUE INDEX x_code ON public.{table} (code);
             ALTER TABLE public.{table} ADD CONSTRAINT x_parent FOREIGN KEY (parent) REFERENCES public.{table} (code);
             CREATE TRIGGER trg BEFORE INSERT ON public.{table} FOR EACH ROW EXECUTE FUNCTION public.tg();
             CREATE VIEW public.v AS SELECT a, b FROM public.{table};
             GRANT SELECT ON TABLE public.v TO viewer;"
        )
    };
    let db = format!("{f} {}", schema("old_t", "int", ""));
    let new = format!("{f}\n-- @prior old_t\n{}", schema("new_t", "bigint", "GENERATED ALWAYS AS (a * 2) STORED"));
    let data = "INSERT INTO public.old_t VALUES (1, 1, 7, 'x', NULL), (2, 2, 9, 'y', 'x');";
    let left = apply_twice_with_data(&pg, "mixed", &db, data, "", &new);
    assert!(left.is_empty(), "{left:?}");
    for db in ["mixed", "mixed_migrate"] {
        assert_eq!(pg.value(db, "SELECT string_agg(a || ':' || b, ',' ORDER BY a) FROM public.v"), "1:2,2:4", "{db}");
        assert_eq!(pg.value(db, "SELECT count(*) FROM pg_indexes WHERE indexname IN ('x_b', 'x_code')"), "2", "{db}");
        assert_eq!(pg.value(db, "SELECT count(*) FROM pg_trigger WHERE tgname = 'trg' AND tgrelid = 'public.new_t'::regclass"), "1", "{db}");
        assert_eq!(pg.value(db, "SELECT has_table_privilege('viewer', 'public.v', 'SELECT')"), "t", "{db}");
    }
}

/// The enum `m` with `values`, used by a table.
fn enum_in_use(values: &str) -> String {
    format!("CREATE TYPE public.m AS ENUM ({values}); CREATE TABLE public.k (id int PRIMARY KEY, m public.m);")
}

/// [`apply_twice`] from `old` to `new`, the enum getting the value `c` in between.
fn with_a_new_value(pg: &Pg, name: &str, old: &str, new: &str) -> Vec<String> {
    let (a, b) = (enum_in_use("'a'"), enum_in_use("'a', 'c'"));
    apply_twice(pg, name, &format!("{a} {old}"), &format!("{b} {old}"), &format!("{b} {new}"))
}

#[test]
fn a_function_a_waiting_view_calls_is_not_dropped() {
    let Some(pg) = Pg::start(None) else { return };
    let f = |t: &str| format!("CREATE OR REPLACE FUNCTION public.f(a int) RETURNS {t} LANGUAGE sql AS 'select 1::{t}';");
    let old = format!("{} CREATE VIEW public.v AS SELECT public.f(1) AS x FROM public.k;", f("int"));
    let new = format!("{} CREATE VIEW public.v AS SELECT public.f(1) AS x FROM public.k WHERE (m = 'c'::public.m);", f("bigint"));
    assert_eq!(with_a_new_value(&pg, "called", &old, &new), ["function:public.f", "view:public.v"]);
}

#[test]
fn a_table_a_waiting_foreign_key_references_is_not_dropped() {
    let Some(pg) = Pg::start(None) else { return };
    let c = |r: &str| format!("CREATE TABLE public.c (id int PRIMARY KEY, r int, CONSTRAINT f FOREIGN KEY (r) REFERENCES public.{r} (id));");
    let old = format!("CREATE TABLE public.x (id int PRIMARY KEY); {}", c("x"));
    let new = format!("CREATE TABLE public.u (id int PRIMARY KEY, m public.m DEFAULT 'c'::public.m); {}", c("u"));
    assert_eq!(with_a_new_value(&pg, "moved", &old, &new), ["fk:public.c:f", "table:public.u", "table:public.x"]);
}

#[test]
fn a_view_a_waiting_view_reads_is_not_rebuilt() {
    let Some(pg) = Pg::start(None) else { return };
    let views = |y: &str, v: &str| format!("CREATE VIEW public.y AS SELECT id, m FROM public.k{y}; CREATE VIEW public.z AS SELECT id, m FROM public.y; CREATE VIEW public.v AS SELECT id FROM public.z{v};");
    let new = views(" WHERE (id > 0)", " WHERE (m = 'c'::public.m)");
    assert_eq!(with_a_new_value(&pg, "read", &views("", ""), &new), ["view:public.v", "view:public.y", "view:public.z"]);
}

/// Without the cast, which the database adds when it prints the view: compared as text, it differs.
#[test]
fn a_view_on_a_partitioned_table_waits_for_the_new_value() {
    let Some(pg) = Pg::start(None) else { return };
    let p = "CREATE TABLE public.p (d date, m public.m) PARTITION BY RANGE (d);";
    pg.psql("postgres", &format!("{} {p}", enum_in_use("'a'"))).unwrap();
    let new = format!("{} {p} CREATE VIEW public.v AS SELECT d FROM public.p WHERE (m = 'c');", enum_in_use("'a', 'c'"));
    let first = apply_all(&pg, "postgres", &new);
    assert!(first.excluded.iter().any(|(item, _)| item == "view:public.v"), "{:?}", first.excluded);
    let second = apply_all(&pg, "postgres", &new);
    assert!(second.excluded.is_empty(), "{:?}", second.excluded);
    assert_eq!(pg.value("postgres", "SELECT count(*) FROM pg_views WHERE viewname = 'v'"), "1");
}

#[test]
fn what_needs_a_value_of_an_enum_left_to_the_user_is_left_out() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE TYPE public.m AS ENUM ('a', 'b'); CREATE TABLE public.t (id int PRIMARY KEY, m public.m);").unwrap();
    let new = "CREATE TYPE public.m AS ENUM ('b', 'c'); CREATE TABLE public.t (id int PRIMARY KEY, m public.m DEFAULT 'c'::public.m, n int);";
    let out = apply_all(&pg, "postgres", new);
    let mut left: Vec<String> = out.excluded.into_iter().map(|(item, _)| item).collect();
    left.sort();
    assert_eq!(left, ["column:public.t.m", "type:public.m"]);
    assert_eq!(pg.value("postgres", "SELECT count(*) FROM information_schema.columns WHERE table_name = 't' AND column_name = 'n'"), "1");
}

/// The view is to be rebuilt for a column type, and stays because a waiting one reads it.
#[test]
fn a_rebuilt_view_that_stays_keeps_its_trigger() {
    let Some(pg) = Pg::start(None) else { return };
    let new_of = |n: &str, v: &str| format!("CREATE TABLE public.n (n {n}, m public.m);
        CREATE FUNCTION public.g() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';
        CREATE VIEW public.z AS SELECT n, m FROM public.n; CREATE TRIGGER t INSTEAD OF INSERT ON public.z FOR EACH ROW EXECUTE FUNCTION public.g();
        CREATE VIEW public.v AS SELECT n FROM public.z{v};");
    let left = with_a_new_value(&pg, "trig", &new_of("integer", ""), &new_of("bigint", " WHERE (m = 'c'::public.m)"));
    assert_eq!(left, ["column:public.n.n", "view:public.v", "view:public.z"]);
    assert_eq!(pg.value("trig", "SELECT count(*) FROM pg_trigger WHERE tgname = 't'"), "1");
}

/// A view dropped to be created again, because it or a view below it changes, keeps what goes with it.
#[test]
fn a_view_created_again_keeps_its_triggers_comment_and_privileges() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE reader;").unwrap();
    let kept = |v: &str| format!("CREATE TRIGGER t INSTEAD OF INSERT ON public.{v} FOR EACH ROW EXECUTE FUNCTION public.g(); COMMENT ON VIEW public.{v} IS 'kept'; GRANT SELECT ON TABLE public.{v} TO reader;");
    let base = "CREATE TABLE public.k (id int); CREATE FUNCTION public.g() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';";
    let views = |w: &str| format!("{base} CREATE VIEW public.y AS SELECT id FROM public.k{w}; CREATE VIEW public.z AS SELECT id FROM public.y; {}", kept("z"));
    let own = |w: &str| format!("{base} CREATE VIEW public.y AS SELECT id FROM public.k{w}; {}", kept("y"));
    for (name, old, new, view) in [("above", views(""), views(" WHERE (id > 0)"), "z"), ("own", own(""), own(" WHERE (id > 0)"), "y")] {
        apply(&pg, name, &old, &new);
        for db in [name.to_string(), format!("{name}_migrate")] {
            assert_eq!(pg.value(&db, "SELECT count(*) FROM pg_trigger WHERE tgname = 't'"), "1", "{db}");
            assert_eq!(pg.value(&db, &format!("SELECT obj_description('public.{view}'::regclass)")), "kept", "{db}");
            assert_eq!(pg.value(&db, &format!("SELECT has_table_privilege('reader', 'public.{view}', 'SELECT')")), "t", "{db}");
        }
    }
}

#[test]
fn a_materialized_view_created_again_keeps_its_index() {
    let Some(pg) = Pg::start(None) else { return };
    let s = |w: &str| format!("CREATE TABLE public.k (id int); CREATE VIEW public.y AS SELECT id FROM public.k{w}; CREATE MATERIALIZED VIEW public.z AS SELECT id FROM public.y; CREATE INDEX z_id ON public.z (id);");
    apply(&pg, "mat", &s(""), &s(" WHERE (id > 0)"));
    assert_eq!(pg.value("mat", "SELECT count(*) FROM pg_indexes WHERE indexname = 'z_id'"), "1");
}

/// The view counts as created again, but stays because a waiting one reads it.
#[test]
fn a_privilege_removed_from_a_view_that_stays_is_revoked() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE reader;").unwrap();
    let views = |y: &str, v: &str, grant: &str| format!("CREATE VIEW public.y AS SELECT id, m FROM public.k{y}; CREATE VIEW public.z AS SELECT id, m FROM public.y; CREATE VIEW public.v AS SELECT id FROM public.z{v}; GRANT {grant} ON TABLE public.z TO reader;");
    pg.psql("postgres", &format!("{} {}", enum_in_use("'a'"), views("", "", "INSERT, SELECT"))).unwrap();
    let new = format!("{} {}", enum_in_use("'a', 'c'"), views(" WHERE (id > 0)", " WHERE (m = 'c'::public.m)", "SELECT"));
    let first = apply_all(&pg, "postgres", &new);
    assert!(first.excluded.iter().any(|(item, _)| item == "view:public.z"), "{:?}", first.excluded);
    assert_eq!(pg.value("postgres", "SELECT has_table_privilege('reader', 'public.z', 'INSERT')"), "f");
    assert_eq!(pg.value("postgres", "SELECT has_table_privilege('reader', 'public.z', 'SELECT')"), "t");
}

#[test]
fn privileges_the_project_does_not_manage_survive_a_view_created_again() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE prod_reader; CREATE ROLE writer;").unwrap();
    let s = |a: &str| format!("CREATE TABLE public.t (a {a}); CREATE VIEW public.v AS SELECT a FROM public.t; CREATE VIEW public.w AS SELECT a FROM public.v;");
    pg.psql("postgres", &format!("{} GRANT SELECT ON public.v TO prod_reader; GRANT INSERT, SELECT ON public.w TO writer; GRANT SELECT ON public.w TO PUBLIC; GRANT SELECT ON public.t TO writer;", s("int"))).unwrap();
    let mut ds = pg.datasource("d1", "postgres");
    ds.role_map.insert("reader".into(), "prod_reader".into());
    let o = CompareOptions { ds: &ds, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
    let (p, d) = (sch(&s("bigint")), read(&pg, "postgres"));
    let cmp = compare(&p, &d, None, &o);
    let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    assert_eq!(ids, ["column:public.t.a"], "privileges are no difference");
    let sql = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o, Some("18.1")).unwrap().steps.iter().map(|s| s.sql.clone()).collect::<Vec<_>>().join("\n");
    assert!(!sql.contains("ON TABLE public.t "), "a table keeps its own: {sql}");
    pg.psql("postgres", &format!("BEGIN;\n{sql}\nCOMMIT;")).unwrap_or_else(|e| panic!("{e}\n{sql}"));
    let can = |role: &str, what: &str, privilege: &str| pg.value("postgres", &format!("SELECT has_table_privilege('{role}', 'public.{what}', '{privilege}')"));
    assert_eq!([can("prod_reader", "v", "SELECT"), can("writer", "w", "INSERT"), can("prod_reader", "w", "SELECT")], ["t", "t", "t"]);
    assert_eq!([can("writer", "v", "SELECT"), can("prod_reader", "w", "INSERT")], ["f", "f"]);
}

#[test]
fn a_generated_column_comes_after_the_ones_it_reads() {
    let Some(pg) = Pg::start(None) else { return };
    let new = "CREATE TABLE public.t (id int, z bigint, y int, a bigint GENERATED ALWAYS AS (z * 2) STORED, b int GENERATED ALWAYS AS (y + 1) STORED);";
    // `z` and `y` are new; then `z` changes type and `b` exists already as a plain column.
    for (name, old) in [("added", "CREATE TABLE public.t (id int);"), ("changed", "CREATE TABLE public.t (id int, z int, b int);")] {
        assert!(apply_twice(&pg, name, old, old, new).is_empty(), "{name}");
        for db in [name.to_string(), format!("{name}_migrate")] {
            pg.psql(&db, "INSERT INTO public.t (id, z, y) VALUES (1, 2, 3);").unwrap();
            assert_eq!(pg.value(&db, "SELECT a || ',' || b FROM public.t"), "4,4", "{db}");
        }
    }
}

#[test]
fn a_new_view_with_privileges_and_a_comment() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE reader; CREATE DATABASE first;").unwrap();
    let t = "CREATE TABLE public.t (id int);";
    let new = format!("{t} CREATE VIEW public.v AS SELECT id FROM public.t; COMMENT ON VIEW public.v IS 'kept'; GRANT SELECT ON TABLE public.v TO reader; GRANT SELECT ON TABLE public.t TO reader;");
    assert!(apply_twice(&pg, "new_view", t, t, &new).is_empty());
    // The first migration of a Project has the same order.
    for f in baseline(&sch(&new), "202601010000", "x").unwrap() {
        pg.psql("first", &format!("BEGIN;\n{}\nCOMMIT;", f.sql)).unwrap_or_else(|e| panic!("{}: {e}\n{}", f.name, f.sql));
    }
    for db in ["new_view", "new_view_migrate", "first"] {
        assert_eq!(pg.value(db, "SELECT has_table_privilege('reader', 'public.v', 'SELECT') AND has_table_privilege('reader', 'public.t', 'SELECT')"), "t", "{db}");
    }
    // Compare does not look at the comment of a view: only the first migration writes it.
    assert_eq!(pg.value("first", "SELECT obj_description('public.v'::regclass)"), "kept");
}

#[test]
fn a_function_goes_after_the_tables_that_call_it() {
    let Some(pg) = Pg::start(None) else { return };
    let g = "CREATE OR REPLACE FUNCTION public.g() RETURNS int LANGUAGE sql IMMUTABLE AS 'select 1';";
    let keep = "CREATE TABLE public.k (id int);";
    for (name, used, unused) in [
        ("tab", format!("{keep} CREATE TABLE public.x (o int DEFAULT public.g());"), keep.to_string()),
        ("def", "CREATE TABLE public.x (o int DEFAULT public.g());".into(), "CREATE TABLE public.x (o int);".into()),
        ("col", "CREATE TABLE public.x (id int, o int DEFAULT public.g());".into(), "CREATE TABLE public.x (id int);".into()),
        ("chk", "CREATE TABLE public.x (o int, CONSTRAINT c CHECK (o > public.g()));".into(), "CREATE TABLE public.x (o int);".into()),
        // A function that returns a row of a dropped table still goes before it.
        ("row", "CREATE TABLE public.x (o int); CREATE OR REPLACE FUNCTION public.r() RETURNS SETOF public.x LANGUAGE sql AS 'select * from public.x';".into(), keep.to_string()),
    ] {
        let old = format!("{g} {used}");
        assert!(apply_twice(&pg, name, &old, &old, &unused).is_empty(), "{name}");
        assert_eq!(pg.value(name, "SELECT count(*) FROM pg_proc WHERE proname IN ('g', 'r')"), "0", "{name}");
    }
}

#[test]
fn a_function_made_again_takes_its_views_and_triggers_with_it() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE reader;").unwrap();
    for (prefix, create) in [("plain", "CREATE FUNCTION"), ("replace", "CREATE OR REPLACE FUNCTION")] {
        let s = |returns: &str| format!("CREATE TABLE public.k (id int); {create} public.g() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';
            {create} public.f(a int) RETURNS {returns} LANGUAGE sql AS 'select 1::{returns}';
            CREATE VIEW public.y AS SELECT public.f(1) AS id FROM public.k; CREATE VIEW public.z AS SELECT id FROM public.y;
            CREATE TRIGGER t INSTEAD OF INSERT ON public.z FOR EACH ROW EXECUTE FUNCTION public.g(); COMMENT ON VIEW public.z IS 'kept'; GRANT SELECT ON TABLE public.z TO reader;");
        assert!(apply_twice(&pg, prefix, &s("int"), &s("int"), &s("bigint")).is_empty(), "{prefix}");
        for db in [prefix.to_string(), format!("{prefix}_migrate")] {
            assert_eq!(pg.value(&db, "SELECT format_type(atttypid, NULL) FROM pg_attribute WHERE attrelid = 'public.z'::regclass AND attname = 'id'"), "bigint", "{db}");
            assert_eq!(pg.value(&db, "SELECT count(*) FROM pg_trigger WHERE tgname = 't'"), "1", "{db}");
            assert_eq!(pg.value(&db, "SELECT obj_description('public.z'::regclass) || has_table_privilege('reader', 'public.z', 'SELECT')"), "kepttrue", "{db}");
        }
    }
    // A trigger function written without `OR REPLACE`: the triggers of the table come back.
    let s = |body: &str| format!("CREATE TABLE public.k (id int); CREATE FUNCTION public.g() RETURNS trigger LANGUAGE plpgsql AS 'begin {body} return new; end'; CREATE TRIGGER t BEFORE INSERT ON public.k FOR EACH ROW EXECUTE FUNCTION public.g();");
    assert!(apply_twice(&pg, "trg", &s(""), &s(""), &s("new.id := 7;")).is_empty());
    for db in ["trg", "trg_migrate"] {
        pg.psql(db, "INSERT INTO public.k VALUES (1);").unwrap();
        assert_eq!(pg.value(db, "SELECT id FROM public.k"), "7", "{db}");
    }
    // A default keeps the function in place: it is left to the user, and its view stays too.
    let s = |returns: &str| format!("CREATE FUNCTION public.f(a int) RETURNS {returns} LANGUAGE sql AS 'select 1::{returns}'; CREATE TABLE public.k (id int DEFAULT public.f(1)); CREATE VIEW public.y AS SELECT public.f(1) AS id FROM public.k;");
    pg.psql("postgres", &s("int")).unwrap();
    let out = apply_all(&pg, "postgres", &s("bigint"));
    assert_eq!(out.excluded.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), ["function:public.f"]);
    assert!(out.steps.is_empty(), "{:?}", out.steps);
}

/// The changes left between the database `name` and `project`.
fn left(pg: &Pg, name: &str, project: &str) -> Vec<String> {
    let ds = pg.datasource("d1", name);
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    compare(&sch(project), &read(pg, name), None, &o).changes.into_iter().map(|c| c.id).collect()
}

#[test]
fn a_default_written_without_its_type_is_no_difference() {
    let Some(pg) = Pg::start(None) else { return };
    let table = |m: &str, n: &str| {
        format!(
            "CREATE TYPE public.m AS ENUM ('a', 'c'); CREATE SCHEMA x; CREATE TYPE x.\"Odd one\" AS ENUM ('a');
            CREATE TABLE public.t (m public.m DEFAULT {m}, ms public.m[] DEFAULT '{{a}}', o x.\"Odd one\" DEFAULT 'a', t text DEFAULT 'it''s', v varchar(10) DEFAULT 'c', c char(3) DEFAULT 'c',
              d date DEFAULT '2020-01-01', j jsonb DEFAULT '{{}}', u uuid DEFAULT '00000000-0000-0000-0000-000000000000', ts text[] DEFAULT '{{}}', n int DEFAULT {n}, b bigint DEFAULT -1, q int DEFAULT '1',
              p numeric(5,2) DEFAULT -1.5, nothing varchar(5) DEFAULT NULL, s timestamptz DEFAULT now());"
        )
    };
    assert!(apply_twice(&pg, "defaults", "", "", &table("'c'", "-1")).is_empty());
    // A default that really changes is found, alone.
    assert_eq!(left(&pg, "defaults", &table("'a'", "-1")), ["column:public.t.m"]);
    assert_eq!(left(&pg, "defaults", &table("'c'", "1")), ["column:public.t.n"]);
    let plan = apply_all(&pg, "defaults", &table("'a'", "2"));
    let sql: Vec<&str> = plan.steps.iter().map(|s| s.sql.as_str()).filter(|s| s.starts_with("ALTER")).collect();
    assert_eq!(sql, ["ALTER TABLE public.t ALTER COLUMN m SET DEFAULT 'a';", "ALTER TABLE public.t ALTER COLUMN n SET DEFAULT 2;"]);
    assert!(left(&pg, "defaults", &table("'a'", "2")).is_empty());
    // An explicit cast that cuts the value is not the same as the value.
    pg.psql("postgres", "CREATE TABLE public.c (v varchar(10) DEFAULT 'abcdef'::varchar(3));").unwrap();
    assert_eq!(left(&pg, "postgres", "CREATE TABLE public.c (v varchar(10) DEFAULT 'abcdef');"), ["column:public.c.v"]);
}

#[test]
fn a_sequence_written_with_its_owner_is_no_difference() {
    let Some(pg) = Pg::start(None) else { return };
    let t = "CREATE TABLE public.t (id int, other int);";
    for (name, options) in [("owned", "OWNED BY public.t.id"), ("implied", "OWNED BY t.id"), ("plain", ""), ("all_options", "AS integer INCREMENT BY -2 MAXVALUE 50 CACHE 3 CYCLE OWNED BY public.t.id"), ("nobody", "OWNED BY NONE")] {
        let new = format!("{t} CREATE SEQUENCE public.s {options};");
        assert!(apply_twice(&pg, name, t, t, &new).is_empty(), "{name}");
    }
    // An owner that really changes is found: another column, none, and one the database does not have yet.
    let s = |owner: &str| format!("{t} CREATE SEQUENCE public.s OWNED BY {owner};");
    let owner = || pg.value("owned", "SELECT coalesce((SELECT a.attname::text FROM pg_depend d JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid WHERE d.objid = 'public.s'::regclass AND d.deptype = 'a'), 'none')");
    for (to, column) in [("public.t.other", "other"), ("NONE", "none"), ("public.t.id", "id")] {
        assert_eq!(left(&pg, "owned", &s(to)), ["sequence:public.s"], "{to}");
        apply_all(&pg, "owned", &s(to));
        assert_eq!(owner(), column);
        assert!(left(&pg, "owned", &s(to)).is_empty(), "{to}");
    }
    // The Project that does not say who owns it, or says it apart, is as before.
    assert!(left(&pg, "owned", &format!("{t} CREATE SEQUENCE public.s;")).is_empty());
    assert!(left(&pg, "owned", &format!("{t} CREATE SEQUENCE public.s; ALTER SEQUENCE public.s OWNED BY public.t.id;")).is_empty());
    apply_all(&pg, "owned", &format!("{t} CREATE SEQUENCE public.s INCREMENT BY 5;"));
    assert_eq!(owner(), "id", "a change of the sequence keeps its owner");
}

#[test]
fn what_a_waiting_change_still_uses_stays() {
    let Some(pg) = Pg::start(None) else { return };
    let base = |values: &str| format!("CREATE TYPE public.m AS ENUM ({values}); CREATE TABLE public.k (id int PRIMARY KEY, m public.m);");
    let (one, two) = (base("'a'"), base("'a', 'c'"));
    let c = |r: &str| format!("CREATE TABLE public.c (id int PRIMARY KEY, r int, CONSTRAINT f FOREIGN KEY (r) REFERENCES public.{r} (id));");
    let u = "CREATE TABLE public.u (id int PRIMARY KEY, m public.m DEFAULT 'c'::public.m);";
    let old = "CREATE TYPE public.old AS ENUM ('z');";
    let x = |more: &str, own: &str| format!("{more} CREATE TABLE public.x ({own}); {}", c("x"));
    // The foreign key moves to a table that waits: the one it leaves stays, with all it uses.
    let moved = format!("{u} {}", c("u"));
    let xs = |k: &str| format!("CREATE TABLE public.x (id int, n int); {k}");
    for (name, before, after, waits) in [
        ("w_type", x(old, "id int PRIMARY KEY, o public.old"), moved.clone(), "type:public.old"),
        ("w_function", x("CREATE FUNCTION public.g() RETURNS int LANGUAGE sql AS 'select 1';", "id int PRIMARY KEY, o int DEFAULT public.g()"), moved.clone(), "function:public.g"),
        ("w_sequence", x("CREATE SEQUENCE public.sq;", "id int PRIMARY KEY, o int DEFAULT nextval('public.sq')"), moved.clone(), "sequence:public.sq"),
        ("w_key", x("", "id int, n int, CONSTRAINT xk UNIQUE (id)"), format!("{} {moved}", xs("")), "constraint:public.x:xk"),
        ("w_index", format!("{} {}", xs("CREATE UNIQUE INDEX xi ON public.x (id);"), c("x")), format!("{} {moved}", xs("")), "index:public.x:xi"),
        ("w_column", x("", "id int, n int, CONSTRAINT xk UNIQUE (id)"), format!("CREATE TABLE public.x (n int); {moved}"), "column:public.x.id"),
        ("w_retyped", "CREATE DOMAIN public.old AS text; CREATE TABLE public.t (id int, o public.old);".into(), "CREATE TABLE public.t (id int, o public.m DEFAULT 'c'::public.m);".into(), "type:public.old"),
    ] {
        // Until the change can be made, the database is as before, with the new value.
        let left = apply_twice(&pg, name, &format!("{one} {before}"), &format!("{two} {before}"), &format!("{two} {after}"));
        assert!(left.iter().any(|i| i == waits), "{name}: {left:?}");
    }
}

#[test]
fn a_sequence_and_its_owner_come_and_go_together() {
    let Some(pg) = Pg::start(None) else { return };
    let t = "CREATE TABLE public.t (id int);";
    let owned = "CREATE SEQUENCE public.s OWNED BY public.t.x;";
    let x = |d: &str| format!("CREATE TABLE public.t (id int, x int{d});");
    let next = x(" DEFAULT nextval('public.s'::regclass)");
    let owner = |db: &str| pg.value(db, "SELECT count(*) FROM pg_depend WHERE objid = 'public.s'::regclass AND deptype = 'a' AND refobjid = 'public.t'::regclass");
    for (name, old, new) in [("s_table", "", x("")), ("s_default", "", next.clone()), ("s_column", t, x("")), ("s_both", t, next.clone())] {
        assert!(apply_twice(&pg, name, old, old, &format!("{new} {owned}")).is_empty(), "{name}");
        for db in [name.to_string(), format!("{name}_migrate")] {
            assert_eq!(owner(&db), "1", "{db}");
        }
    }
    // The first migration of a Project, and its whole script.
    let project = sch(&format!("{next} {owned}"));
    for (db, statements) in [("s_baseline", baseline(&project, "202601010000", "x").unwrap().into_iter().map(|f| f.sql).collect::<Vec<_>>()), ("s_script", full_script(&project).unwrap())] {
        pg.psql("postgres", &format!("CREATE DATABASE {db}")).unwrap();
        pg.psql(db, &format!("BEGIN;\n{}\nCOMMIT;", statements.join("\n"))).unwrap();
        pg.psql(db, "INSERT INTO public.t (id) VALUES (1);").unwrap();
        assert_eq!((owner(db), pg.value(db, "SELECT x FROM public.t")), ("1".into(), "1".into()), "{db}");
    }
    // Removed: with its table, with its column, and alone. As the database gives it back.
    let old = format!("CREATE SEQUENCE public.s; {next} ALTER SEQUENCE public.s OWNED BY public.t.x;");
    for (name, new) in [("s_no_table", ""), ("s_no_column", t), ("s_alone", &*x(""))] {
        assert!(apply_twice(&pg, name, &old, &old, new).is_empty(), "{name}");
        assert_eq!(pg.value(name, "SELECT count(*) FROM pg_class WHERE relkind = 'S'"), "0", "{name}");
    }
}

#[test]
fn privileges_of_a_view_reach_an_empty_database_too() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE reader; CREATE ROLE writer;").unwrap();
    let v = "CREATE TABLE public.t (id int); CREATE VIEW public.v AS SELECT id FROM public.t; COMMENT ON VIEW public.v IS 'kept';";
    let grant = |g: &[(&str, &str)]| g.iter().map(|(p, r)| format!(" GRANT {p} ON TABLE public.v TO {r};")).collect::<String>();
    let states = [grant(&[]), grant(&[("SELECT", "reader")]), grant(&[("SELECT, INSERT", "reader"), ("SELECT", "writer")]), grant(&[("SELECT", "writer")])];
    let can = |db: &str| pg.value(db, "SELECT string_agg(has_table_privilege(r, 'public.v', p)::text, ' ' ORDER BY r, p) FROM unnest(ARRAY['reader', 'writer']) r, unnest(ARRAY['INSERT', 'SELECT']) p");
    for (i, (old, new)) in states.iter().zip(&states[1..]).enumerate() {
        let (old, new) = (format!("{v}{old}"), format!("{v}{new}"));
        let name = format!("g{i}");
        assert!(apply_twice(&pg, &name, &old, &old, &new).is_empty(), "{name}");
        // The files of both migrations, as Flyway runs them on an empty database.
        let mut files: BTreeMap<String, String> = baseline(&sch(&old), "202501010000", "x").unwrap().into_iter().map(|f| (f.name, f.sql)).collect();
        files.extend(incremental(&sch(&new), &sch(&old), "202601010000", "change", "x", true).unwrap().into_iter().map(|f| (f.name, f.sql)));
        let empty = format!("{name}_empty");
        pg.psql("postgres", &format!("CREATE DATABASE {empty}")).unwrap();
        for (file, sql) in files.iter().filter(|(f, _)| f.starts_with('V')).chain(files.iter().filter(|(f, _)| f.starts_with('R'))) {
            pg.psql(&empty, &format!("BEGIN;\n{sql}\nCOMMIT;")).unwrap_or_else(|e| panic!("{empty}, {file}: {e}\n{sql}"));
        }
        assert_eq!((can(&empty), can(&format!("{name}_migrate"))), (can(&name), can(&name)), "{name}");
    }
    assert_eq!(can("g2"), "false false false true");
}

#[test]
fn a_column_goes_from_an_enum_to_another() {
    let Some(pg) = Pg::start(None) else { return };
    let types = "CREATE TYPE public.old AS ENUM ('a', 'b'); CREATE SCHEMA x; CREATE TYPE x.\"New one\" AS ENUM ('b', 'a', 'c');";
    let old = format!("{types} CREATE TABLE public.t (o public.old DEFAULT 'a'::public.old, l public.old[], s public.old);");
    let new = format!("{types} CREATE TABLE public.t (o x.\"New one\" DEFAULT 'c'::x.\"New one\", l x.\"New one\"[], s text);");
    assert!(apply_twice_with_data(&pg, "enums", &old, "INSERT INTO public.t VALUES ('b', '{a,b}', 'a');", &old, &new).is_empty());
    for db in ["enums", "enums_migrate"] {
        pg.psql(db, "INSERT INTO public.t (s) VALUES ('z');").unwrap();
        assert_eq!(pg.value(db, "SELECT string_agg(concat(o, l, s), ' ' ORDER BY s) FROM public.t"), "b{a,b}a cz", "{db}");
    }
}

#[test]
fn another_expression_applies_before_17_too() {
    let t = |e: &str| {
        format!(
            "CREATE TABLE public.t (id int PRIMARY KEY, a int, b int GENERATED ALWAYS AS ({e}) STORED, CONSTRAINT t_u UNIQUE (b), CONSTRAINT t_c CHECK (b > 0));
             CREATE INDEX t_b ON public.t (b);
             CREATE VIEW public.v AS SELECT b FROM public.t;"
        )
    };
    let (old, new) = (sch(&t("a * 2")), sch(&t("a * 3")));
    for major in [16, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        let version = pg.value("postgres", "SHOW server_version");
        let ds = pg.datasource("d1", "x");
        let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
        let cmp = compare(&new, &old, None, &o);
        let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
        let steps = |version| plan(&new, &old, &cmp, &ids, &PlanOptions::default(), &o, version).unwrap().steps.iter().map(|s| s.sql.clone()).collect::<Vec<_>>().join("\n");
        let files = incremental(&new, &old, "202601010000", "change", "x", false).unwrap().into_iter().map(|f| f.sql).collect::<Vec<_>>().join("\n");
        for (db, sql) in [("known", steps(Some(&version))), ("unknown", steps(None)), ("flyway", files)] {
            pg.psql("postgres", &format!("CREATE DATABASE {db}")).unwrap();
            pg.psql(db, &format!("{}\nINSERT INTO public.t VALUES (1, 1), (2, 2);", t("a * 2"))).unwrap();
            pg.psql(db, &format!("BEGIN;\n{sql}\nCOMMIT;")).unwrap_or_else(|e| panic!("{major}, {db}: {e}\n{sql}"));
            assert_eq!(pg.value(db, "SELECT string_agg(b::text, ',' ORDER BY b) FROM public.v"), "3,6", "{major}, {db}");
            assert_eq!(pg.value(db, "SELECT count(*) FROM pg_constraint WHERE conname IN ('t_u', 't_c')"), "2", "{major}, {db}");
            assert_eq!(pg.value(db, "SELECT count(*) FROM pg_indexes WHERE indexname = 't_b'"), "1", "{major}, {db}");
        }
    }
}

#[test]
fn views_compare_as_unchanged_on_older_versions_too() {
    let schema = "CREATE TABLE public.t (id int, a int);
        CREATE TABLE public.u (id int, b int);
        CREATE VIEW public.plain AS SELECT id, a AS x FROM public.t WHERE a > 0 ORDER BY id;
        CREATE VIEW public.named AS SELECT x.id FROM public.t x;
        CREATE VIEW public.both AS SELECT id FROM public.t UNION SELECT b AS id FROM public.u;
        CREATE VIEW public.inside AS SELECT id, (SELECT max(b) AS m FROM public.u) AS m FROM public.t;
        CREATE VIEW public.joined AS SELECT t.id, u.b FROM public.t JOIN public.u ON t.id = u.id;
        CREATE MATERIALIZED VIEW public.kept AS SELECT id FROM public.t;";
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        pg.psql("postgres", &format!("CREATE DATABASE views;\n\\c views\n{schema}")).unwrap();
        let ds = pg.datasource("d1", "views");
        let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
        let changes = compare(&sch(schema), &read(&pg, "views"), None, &o).changes;
        assert!(changes.is_empty(), "{major}: {:#?}", changes.iter().map(|c| (&c.project, &c.db)).collect::<Vec<_>>());
    }
}

#[test]
fn views_the_database_writes_again_are_marked_as_maybe_the_same() {
    let schema = "CREATE TABLE public.t (id int, a int, s text);
        CREATE VIEW public.v1 AS SELECT count(*) FROM public.t;
        CREATE VIEW public.v2 AS SELECT * FROM public.t;
        CREATE VIEW public.v3 AS SELECT id FROM public.t WHERE s = 'x';
        CREATE VIEW public.v4 AS SELECT id FROM public.t WHERE a IN (1, 2);
        CREATE VIEW public.v5 AS SELECT id FROM public.t WHERE a BETWEEN 1 AND 2;
        CREATE VIEW public.v6 AS SELECT id FROM public.t WHERE s LIKE 'x%';";
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", &format!("CREATE DATABASE again;\n\\c again\n{schema}")).unwrap();
    let ds = pg.datasource("d1", "again");
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    let changes = compare(&sch(schema), &read(&pg, "again"), None, &o).changes;
    assert_eq!(changes.len(), 6, "{changes:#?}");
    assert!(changes.iter().all(|c| c.maybe_same), "{changes:#?}");
}

#[test]
fn what_postgres_writes_in_its_own_words_compares_as_unchanged() {
    let schema = "CREATE TABLE public.p (a int, b int, PRIMARY KEY (a, b));
        CREATE TABLE public.x (a int CHECK (a IN (1, 2)), b text CHECK (b LIKE 'x%'), c int CHECK (c BETWEEN 1 AND 3), d text CHECK (d <> ''),
            e numeric(10,2) CHECK (e >= 0 AND e < 9.5 OR e IS NULL), f varchar(5) CHECK (f IN ('a', 'b')), g date CHECK (g > '2020-01-01'),
            h int CHECK (h NOT IN (-1, 5)), i char(2) CHECK (i = 'ab'), j text[][], k int[3], l bigint CHECK (l > -1), m double precision CHECK (m > 0),
            n varchar(9) CHECK (n <> 'q' AND n NOT LIKE 'z%'), o timestamptz CHECK (o < '2030-01-01 00:00:00+00'), p int CHECK (p NOT BETWEEN 1 AND 3), q int CHECK (q IN (7)),
            FOREIGN KEY (a, c) REFERENCES public.p MATCH FULL ON DELETE CASCADE);
        CREATE INDEX i1 ON public.x (a) WHERE b = 'q';
        CREATE INDEX i2 ON public.x (lower(b), (coalesce(d, 'none'))) WHERE a IN (1, 2) AND f = 'a';
        CREATE DOMAIN public.dm AS text CHECK (VALUE ~ '^x');
        CREATE FUNCTION public.f(a int, b text DEFAULT 'x', c date DEFAULT '2020-01-01') RETURNS int LANGUAGE sql AS $$ SELECT a $$;
        CREATE PROCEDURE public.pr(a int) LANGUAGE sql AS $$ SELECT 1 $$;";
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        pg.psql("postgres", &format!("CREATE DATABASE words;\n\\c words\n{schema}")).unwrap();
        let ds = pg.datasource("d1", "words");
        let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
        let changes = compare(&sch(schema), &read(&pg, "words"), None, &o).changes;
        assert!(changes.is_empty(), "{major}: {:#?}", changes.iter().map(|c| (&c.project, &c.db)).collect::<Vec<_>>());
    }
}

#[test]
fn a_column_a_policy_uses_changes_and_one_it_needs_stays() {
    let Some(pg) = Pg::start(None) else { return };
    let policies = "ALTER TABLE public.x ENABLE ROW LEVEL SECURITY;
        CREATE POLICY own ON public.x FOR UPDATE USING (a > 1) WITH CHECK (public.x.b <> 'q');
        CREATE POLICY other ON public.y USING (EXISTS (SELECT 1 FROM public.x WHERE x.d = y.id));";
    let y = "CREATE TABLE public.y (id int);";
    let db = format!("CREATE TABLE public.x (a int, b text, c int, d int, e int); {y} {policies}");
    let project = format!("CREATE TABLE public.x (a bigint DEFAULT 3, c bigint, d bigint); {y}");
    pg.psql("postgres", "CREATE DATABASE policies").unwrap();
    pg.psql("policies", &db).unwrap();
    let ds = pg.datasource("d1", "policies");
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    let (p, d) = (sch(&project), read(&pg, "policies"));
    let cmp = compare(&p, &d, None, &o);
    // Without the policies, which the Project does not have: they are not chosen.
    let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).filter(|i| i.starts_with("column:")).collect();
    let plan = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o, Some("18.1")).unwrap();
    let left: Vec<&str> = plan.excluded.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(left, ["column:public.x.b"], "{:?}", plan.excluded);
    assert!(plan.excluded[0].1.contains("The policy own uses the column"), "{:?}", plan.excluded);
    // The rest applies, and the policies are still there.
    pg.psql("policies", &format!("BEGIN;\n{}\nCOMMIT;", plan.steps.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>().join("\n"))).unwrap();
    let after = read(&pg, "policies");
    let columns: Vec<String> = after.tables.values().find(|t| t.name.name == "x").unwrap().columns.iter().map(|c| format!("{} {}", c.name, c.data_type)).collect();
    assert_eq!(columns, ["a bigint", "b text", "c bigint", "d bigint"]);
    assert_eq!(after.opaque.iter().filter(|s| s.sql.contains("CREATE POLICY")).count(), 2);

    // The files of a migration say so instead of failing on the database.
    let e = incremental(&sch(&format!("{project} {policies}")), &sch(&db), "202601010000", "change", "x", true).unwrap_err();
    assert!(e.iter().any(|m| m.contains("column:public.x.b") && m.contains("policy own")), "{e:?}");
}

/// Comments of views, functions and types are read, compared and applied without making their object again.
#[test]
fn comments_of_views_functions_and_types_apply() {
    let objects = "CREATE TYPE public.e AS ENUM ('a'); CREATE DOMAIN public.d AS int; CREATE TABLE public.t (a public.e, b public.d);
        CREATE FUNCTION public.f(a int, OUT b text) LANGUAGE sql AS 'SELECT ''x''::text'; CREATE FUNCTION public.f() RETURNS int LANGUAGE sql AS 'SELECT 1';
        CREATE PROCEDURE public.p(a numeric(10,2)) LANGUAGE sql AS 'SELECT 1'; CREATE VIEW public.v AS SELECT a FROM public.t; CREATE MATERIALIZED VIEW public.m AS SELECT 1 AS a;";
    let old = format!("{objects} COMMENT ON TYPE public.e IS 'it''s'; COMMENT ON DOMAIN public.d IS 'd'; COMMENT ON FUNCTION public.f(int) IS 'f1'; COMMENT ON FUNCTION public.f() IS 'f0';
        COMMENT ON PROCEDURE public.p(numeric) IS E'a\\nb'; COMMENT ON VIEW public.v IS 'v'; COMMENT ON MATERIALIZED VIEW public.m IS 'm';");
    let new = format!("{objects} COMMENT ON TYPE public.e IS 'new'; COMMENT ON FUNCTION public.f(int) IS 'f2'; COMMENT ON VIEW public.v IS 'w'; COMMENT ON MATERIALIZED VIEW public.m IS 'm';");
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        pg.psql("postgres", "CREATE DATABASE c").unwrap();
        pg.psql("c", &old).unwrap();
        let ds = pg.datasource("d1", "c");
        let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
        let same = compare(&sch(&old), &read(&pg, "c"), None, &o).changes;
        assert!(same.is_empty(), "{major}: {:#?}", same.iter().map(|c| (&c.project, &c.db)).collect::<Vec<_>>());
        let (p, d) = (sch(&new), read(&pg, "c"));
        let cmp = compare(&p, &d, None, &o);
        let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
        assert_eq!(ids.len(), 5, "{major}: {ids:?}");
        let made = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o, None).unwrap();
        assert!(made.excluded.is_empty() && !made.steps.iter().any(|s| s.sql.contains("DROP") || s.sql.contains("CREATE")), "{made:#?}");
        pg.psql("c", &made.steps.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>().join("\n")).unwrap();
        assert!(compare(&p, &read(&pg, "c"), None, &o).changes.is_empty(), "{major}");
    }
}

/// The role that owns a sequence is read, compared where the Project states one and applied.
#[test]
fn the_role_that_owns_a_sequence_is_read_and_applied() {
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        pg.psql("postgres", "CREATE ROLE keeper; CREATE ROLE other;").unwrap();
        let role = |db: &str| pg.value(db, "SELECT pg_get_userbyid(relowner) FROM pg_class WHERE oid = 'public.s'::regclass");
        let s = |options: &str, to: &str| format!("CREATE SEQUENCE public.s{options}; ALTER TABLE public.s OWNER TO {to};");
        assert!(apply_twice(&pg, "alone", &s("", "keeper"), "", &s(" INCREMENT BY 5", "other")).is_empty());
        assert_eq!((role("alone"), role("alone_migrate")), ("other".into(), "other".into()), "{major}");
        assert!(left(&pg, "alone", &s(" INCREMENT BY 5", "other").replace("ALTER TABLE", "ALTER SEQUENCE")).is_empty());
        assert_eq!(left(&pg, "alone", &s(" INCREMENT BY 5", "keeper")), ["sequence:public.s"]);
        // The Project that does not state it.
        assert!(left(&pg, "alone", "CREATE SEQUENCE public.s INCREMENT BY 5;").is_empty());
        apply_all(&pg, "alone", "CREATE SEQUENCE public.s INCREMENT BY 7;");
        assert_eq!(role("alone"), "other");

        // PostgreSQL wants one owner for a table and the sequence of its column.
        let table = |to: &str| format!("CREATE TABLE public.t (id int); ALTER TABLE public.t OWNER TO {to};");
        let inside = |to: &str| format!("{} {}", table(to), s(" OWNED BY public.t.id", to));
        let apart = format!("{} {} ALTER SEQUENCE public.s OWNED BY public.t.id;", table("keeper"), s("", "keeper"));
        for (name, old, new) in [("new", String::new(), inside("keeper")), ("new_apart", String::new(), apart.clone()), ("moved", apart.clone(), inside("other"))] {
            assert!(apply_twice(&pg, name, &old, "", &new).is_empty(), "{name}");
            assert!(left(&pg, name, &new).is_empty(), "{name}");
        }
        assert_eq!((role("new"), role("new_apart"), role("moved")), ("keeper".into(), "keeper".into(), "other".into()));
        // The Project names the sequence that a `serial` made: it stays the same one.
        let spelled = "CREATE SEQUENCE public.t_id_seq AS integer; ALTER SEQUENCE public.t_id_seq OWNER TO keeper; CREATE TABLE public.t (id int DEFAULT nextval('public.t_id_seq') NOT NULL); ALTER TABLE public.t OWNER TO keeper; ALTER SEQUENCE public.t_id_seq OWNED BY public.t.id;";
        assert!(apply_twice_with_data(&pg, "spelled", "CREATE TABLE public.t (id serial); ALTER TABLE public.t OWNER TO keeper;", "INSERT INTO public.t DEFAULT VALUES;", "", spelled).is_empty());
        assert_eq!((pg.value("spelled", "SELECT nextval('public.t_id_seq')"), left(&pg, "spelled", spelled)), ("2".into(), vec![]));
        // The whole script, also of what is read from a database.
        for (db, schema) in [("script_inside", sch(&inside("keeper"))), ("script_apart", sch(&apart)), ("script_read", read(&pg, "new"))] {
            pg.psql("postgres", &format!("CREATE DATABASE {db}")).unwrap();
            pg.psql(db, &format!("BEGIN;\n{}\nCOMMIT;", full_script(&schema).unwrap().join("\n"))).unwrap_or_else(|e| panic!("{db}: {e}"));
            assert!(left(&pg, db, &inside("keeper")).is_empty(), "{db}");
        }
    }
}

/// `pg_dump` states the owner of every sequence.
#[test]
fn the_sequences_of_pagila_are_not_differences() {
    let Some(pg) = Pg::start(None) else { return };
    let project = open_schema_core::project::Project::open(format!("{}/../../fixtures/pagila", env!("CARGO_MANIFEST_DIR"))).unwrap().schema;
    pg.psql("postgres", "CREATE DATABASE pagila").unwrap();
    pg.psql("pagila", &full_script(&project).unwrap().join("\n")).unwrap();
    let ds = pg.datasource("d1", "pagila");
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    let different: Vec<String> = compare(&project, &read(&pg, "pagila"), None, &o).changes.into_iter().map(|c| c.id).filter(|i| i.starts_with("sequence:")).collect();
    assert_eq!(different, Vec::<String>::new());
}

/// A function keeps its privileges, its owner and what uses it when only its body changes.
#[test]
fn a_function_with_another_body_keeps_its_privileges() {
    let Some(pg) = Pg::start(None) else { return };
    let f = |body: &str| format!("CREATE FUNCTION public.f(a int DEFAULT 1) RETURNS int LANGUAGE sql SECURITY DEFINER AS 'SELECT {body}';");
    let table = "CREATE TABLE public.t (a int DEFAULT public.f());";
    pg.psql("postgres", "CREATE DATABASE privileges").unwrap();
    pg.psql("privileges", &format!("CREATE ROLE app; {} {table} REVOKE EXECUTE ON FUNCTION public.f(int) FROM PUBLIC; ALTER FUNCTION public.f(int) OWNER TO app;", f("1"))).unwrap();
    let kept = || pg.value("privileges", "SELECT proowner::regrole || ' ' || proacl::text || ' ' || prosrc FROM pg_proc WHERE proname = 'f' AND pronargs = 1 AND proargtypes[0] = 'int'::regtype");
    assert_eq!(kept(), "app {app=X/app} SELECT 1");
    let ds = pg.datasource("d1", "privileges");
    let o = CompareOptions { ds: &ds, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
    // Also with another function of the same name.
    for project in [format!("{} {table}", f("2")), format!("{} {table} CREATE FUNCTION public.f(a text) RETURNS int LANGUAGE sql AS 'SELECT 3';", f("2"))] {
        let (p, d) = (sch(&project), read(&pg, "privileges"));
        let cmp = compare(&p, &d, None, &o);
        let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
        let plan = plan(&p, &d, &cmp, &ids, &PlanOptions::default(), &o, Some("18.1")).unwrap();
        assert_eq!(plan.excluded, []);
        pg.psql("privileges", &plan.steps.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!(kept(), "app {app=X/app} SELECT 2");
    }
}

/// Also in the files of `open-schema migrate`, where the views have their own.
#[test]
fn a_renamed_table_takes_the_name_of_a_view() {
    let Some(pg) = Pg::start(None) else { return };
    let left = apply_twice(&pg, "taken", "CREATE TABLE public.x (a int); CREATE VIEW public.z AS SELECT a FROM public.x;", "", "-- @prior x\nCREATE TABLE public.z (a int);");
    assert!(left.is_empty(), "{left:?}");
}

/// Who owns a function and who may run it is not in the Project: Apply gives it back when it creates the function again.
#[test]
fn a_function_created_again_keeps_its_owner_and_privileges() {
    let Some(pg) = Pg::start(None) else { return };
    let functions = |returns: &str, name: &str| {
        let one = |f: &str| format!("CREATE FUNCTION public.{f}({name} int, b varchar) RETURNS {returns} LANGUAGE sql SECURITY DEFINER AS 'SELECT 1';");
        format!("{} {} {} {} CREATE PROCEDURE public.p({name} int) LANGUAGE sql AS 'SELECT 1';", one("closed"), one("usual"), one("shared"), one("mine"))
    };
    let make = |db: &str, defaults: &str| {
        pg.psql("postgres", &format!("CREATE DATABASE {db}")).unwrap();
        pg.psql(db, &format!("{} {defaults} REVOKE EXECUTE ON FUNCTION public.closed FROM PUBLIC; REVOKE EXECUTE ON PROCEDURE public.p FROM PUBLIC;
            GRANT EXECUTE ON PROCEDURE public.p TO app; GRANT EXECUTE ON FUNCTION public.shared TO \"The app\" WITH GRANT OPTION;
            ALTER FUNCTION public.closed OWNER TO app; ALTER FUNCTION public.mine OWNER TO app; REVOKE EXECUTE ON FUNCTION public.mine FROM app;", functions("int", "a"))).unwrap();
    };
    pg.psql("postgres", "CREATE ROLE app; CREATE ROLE \"The app\"; CREATE ROLE late;").unwrap();
    make("rights", "");
    // Privileges that every new function gets later: these have not got them.
    make("rights_default", "");
    pg.psql("rights_default", "ALTER DEFAULT PRIVILEGES REVOKE EXECUTE ON FUNCTIONS FROM PUBLIC; ALTER DEFAULT PRIVILEGES GRANT EXECUTE ON FUNCTIONS TO late;").unwrap();
    for db in ["rights", "rights_default"] {
        let rights = || pg.value(db, "SELECT string_agg(proname || ' ' || proowner::regrole || ' ' || (SELECT string_agg(a::text, ' ' ORDER BY a::text) FROM (SELECT grantee, privilege_type, is_grantable FROM aclexplode(coalesce(proacl, acldefault('f', proowner)))) a), '; ' ORDER BY proname) FROM pg_proc WHERE pronamespace = 'public'::regnamespace");
        let before = rights();
        assert!(before.contains("closed app") && !read(&pg, db).function_rights.is_empty(), "{before}");
        let project = functions("bigint", "x");
        let plan = apply_all(&pg, db, &project);
        assert_eq!(plan.steps.iter().filter(|s| s.sql.starts_with("DROP ") && !s.destructive).count(), 5, "{:#?}", plan.steps);
        assert_eq!(rights(), before, "{db}");
        assert_eq!(apply_all(&pg, db, &project).steps, []);
    }
}

/// The sequence of a new serial starts after the values that are there, or from 1 (#270).
#[test]
fn a_serial_over_negative_values_starts_from_one() {
    let Some(pg) = Pg::start(None) else { return };
    let project = "CREATE TABLE public.t (id serial, n int);";
    for (db, rows, next) in [("negative", "(-9, 1), (-5, 2)", "1"), ("mixed", "(-9, 1), (4, 2)", "5"), ("minus", "(-1, 1)", "1")] {
        let data = format!("INSERT INTO public.t VALUES {rows};");
        apply_with_data(&pg, db, "CREATE TABLE public.t (id int NOT NULL, n int);", &data, project);
        assert_eq!(pg.value(db, "INSERT INTO public.t (n) VALUES (3) RETURNING id").lines().next().unwrap(), next, "{db}");
    }
}

/// What is dropped and created again keeps the owner that the Project does not state (#272).
#[test]
fn what_is_created_again_keeps_its_owner() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE ROLE keeper; CREATE ROLE other; CREATE DATABASE one").unwrap();
    let table = "CREATE TABLE public.t (a int, b int);";
    let after = |more: &str| format!("{table} CREATE VIEW public.v AS SELECT b FROM public.t; {more} CREATE VIEW public.w AS SELECT b FROM public.v; CREATE MATERIALIZED VIEW public.m AS SELECT b FROM public.t; CREATE TYPE public.e AS (x int, y int); CREATE UNLOGGED SEQUENCE public.s;");
    pg.psql("one", &format!("{table} CREATE VIEW public.v AS SELECT a AS b FROM public.t; CREATE VIEW public.w AS SELECT b FROM public.v; CREATE MATERIALIZED VIEW public.m AS SELECT a FROM public.t; CREATE TYPE public.e AS (x int); CREATE SEQUENCE public.s;
        ALTER VIEW public.v OWNER TO keeper; ALTER VIEW public.w OWNER TO keeper; ALTER MATERIALIZED VIEW public.m OWNER TO keeper; ALTER TYPE public.e OWNER TO keeper; ALTER SEQUENCE public.s OWNER TO keeper; GRANT SELECT ON public.t TO keeper;")).unwrap();
    let owners = || pg.value("one", "SELECT string_agg(relname || ' ' || pg_get_userbyid(relowner), ', ' ORDER BY relname) FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relname <> 't'");
    assert!(apply_all(&pg, "one", &after("")).excluded.is_empty());
    assert_eq!(owners(), "e keeper, m keeper, s keeper, v keeper, w keeper");
    assert_eq!(left(&pg, "one", &after("")), Vec::<String>::new());
    // One that the Project states wins.
    apply_all(&pg, "one", &after("ALTER VIEW public.v OWNER TO other;").replace("SELECT b FROM public.t; ALTER", "SELECT a AS b FROM public.t; ALTER"));
    assert_eq!(owners(), "e keeper, m keeper, s keeper, v other, w keeper");
}
