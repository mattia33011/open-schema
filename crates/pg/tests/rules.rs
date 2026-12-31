//! Rules, statistics and disabled triggers, compared and applied on a real Postgres.
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

mod common;

use common::Pg;
use open_schema_core::compare::sync::{base_after_sync, sync_ops, SyncChoice};
use open_schema_core::compare::{compare, prepare_db, CompareOptions, Comparison};
use open_schema_core::datasource::Datasource;
use open_schema_core::model::{QName, Schema};
use open_schema_core::ops::{apply_model_op, State};
use open_schema_core::plan::{plan, Plan, PlanOptions};
use open_schema_core::sql::{assemble, parse_file};
use open_schema_db::driver::Driver;
use open_schema_pg::driver::Postgres;
use std::collections::BTreeSet;

fn sch(sql: &str) -> Schema {
    assemble(vec![("t.sql".into(), parse_file(sql).unwrap().0)]).0
}

struct Db<'a> {
    pg: &'a Pg,
    ds: Datasource,
}

impl<'a> Db<'a> {
    fn new(pg: &'a Pg, name: &str, sql: &str) -> Self {
        pg.psql("postgres", &format!("CREATE DATABASE {name}")).unwrap();
        pg.psql(name, sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
        Self { pg, ds: pg.datasource("d1", name) }
    }

    fn read(&self) -> Schema {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let r = rt.block_on(async { Postgres.read(&self.ds, None).await.unwrap().schema(&self.ds, &[], true).await.unwrap() });
        assert_eq!(r.warnings, Vec::<String>::new());
        r.schema
    }

    fn options(&self) -> CompareOptions<'_> {
        CompareOptions { ds: &self.ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() }
    }

    fn compare(&self, project: &Schema) -> Comparison {
        compare(project, &self.read(), None, &self.options()).unwrap()
    }

    fn plan(&self, project: &Schema, ids: &[String]) -> Plan {
        let cmp = self.compare(project);
        plan(project, &self.read(), &cmp, ids, &PlanOptions::default(), &self.options(), Some("18.1")).unwrap()
    }

    fn run(&self, plan: &Plan) {
        let sql = plan.steps.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>().join("\n");
        self.pg.psql(&self.ds.database, &format!("BEGIN;\n{sql}\nCOMMIT;")).unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// Applies every difference; what is left can only be the same in other words.
    fn apply(&self, project: &Schema) -> Plan {
        let made = self.plan(project, &ids(&self.compare(project)));
        assert_eq!(made.excluded, []);
        self.run(&made);
        let left = self.compare(project).changes;
        assert!(left.iter().all(|c| c.maybe_same), "{left:#?}\n{:#?}", made.steps);
        made
    }
}

fn ids(c: &Comparison) -> Vec<String> {
    c.changes.iter().map(|c| c.id.clone()).collect()
}

const X: &str = "CREATE TABLE public.x (a int, b text, c int); CREATE TABLE public.log (a int, b text);";
const RULES: &str = "CREATE RULE nothing AS ON DELETE TO public.x DO INSTEAD NOTHING;
    CREATE RULE written AS ON INSERT TO public.x DO ALSO INSERT INTO public.log (a, b) VALUES (new.a, new.b);
    CREATE RULE \"Only big\" AS ON UPDATE TO public.x WHERE old.a > 10 DO INSTEAD NOTHING;";
const STATISTICS: &str = "CREATE STATISTICS public.all_kinds ON a, c FROM public.x; CREATE STATISTICS public.one (ndistinct) ON c, b FROM public.x;
    CREATE SCHEMA s; CREATE STATISTICS s.apart (mcv, dependencies) ON a, b FROM public.x;";

#[test]
fn they_are_read_as_they_are_written() {
    let view = "CREATE VIEW public.v AS SELECT a, b FROM public.x; CREATE RULE into_x AS ON INSERT TO public.v DO INSTEAD INSERT INTO public.x (a, b) VALUES (new.a, new.b);";
    let all = format!("{X} {RULES} {STATISTICS} CREATE STATISTICS public.expr ON (a + 1), lower(b) FROM public.x; {view}");
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        let project = sch(&all);
        let db = Db::new(&pg, "one", &all);
        let found = db.compare(&project);
        assert!(found.changes.is_empty() && found.unnamed == 0, "{major}: {found:#?}");
        for (from, to, id) in [
            ("ON DELETE TO", "ON UPDATE TO", "rule:public.x:nothing"),
            ("log (a, b) VALUES (new.a, new.b)", "log (a, b) VALUES (new.a, 'z')", "rule:public.x:written"),
            ("old.a > 10", "old.a > 11", "rule:public.x:Only big"),
            ("(ndistinct)", "(mcv)", "statistics:public.x:one"),
            ("ON a, c FROM", "ON a, b, c FROM", "statistics:public.x:all_kinds"),
            ("(a + 1)", "(a + 2)", "statistics:public.x:expr"),
            ("s.apart (mcv, dependencies)", "s.apart (mcv)", "statistics:public.x:s.apart"),
        ] {
            assert_eq!(ids(&db.compare(&sch(&all.replace(from, to)))), [id], "{major} {from}");
        }
        // The order of the columns and of the kinds says nothing.
        let other = all.replace("ON a, c FROM", "(mcv, ndistinct, dependencies) ON c, a FROM").replace("(mcv, dependencies) ON a, b", "(dependencies, mcv) ON b, a");
        assert_eq!(ids(&db.compare(&sch(&other))), Vec::<String>::new());
        // From nothing to all, and back.
        let two = Db::new(&pg, "two", "");
        two.apply(&project);
        assert_eq!(pg.value("two", "SELECT (SELECT count(*) FROM pg_rewrite WHERE rulename <> '_RETURN' AND oid >= 16384) || ' ' || (SELECT count(*) FROM pg_statistic_ext)"), "4 4");
        two.apply(&sch(""));
        assert_eq!(pg.value("two", "SELECT (SELECT count(*) FROM pg_rewrite WHERE rulename <> '_RETURN' AND oid >= 16384) || ' ' || (SELECT count(*) FROM pg_statistic_ext)"), "0 0");
    }
}

#[test]
fn what_only_the_database_has_goes_with_a_confirmation() {
    let Some(pg) = Pg::start(None) else { return };
    let db = Db::new(&pg, "gone", &format!("{X} {RULES} {STATISTICS}"));
    let made = db.apply(&sch(&format!("{X} CREATE SCHEMA s;")));
    let dropped: Vec<(&str, bool)> = made.steps.iter().map(|s| (s.sql.as_str(), s.destructive)).collect();
    assert_eq!(dropped, [
        ("DROP RULE \"Only big\" ON public.x;", true),
        ("DROP RULE nothing ON public.x;", true),
        ("DROP RULE written ON public.x;", true),
        ("DROP STATISTICS public.all_kinds;", true),
        ("DROP STATISTICS public.one;", true),
        ("DROP STATISTICS s.apart;", true),
    ]);
    // Changed: dropped and made again, without a confirmation.
    let db = Db::new(&pg, "changed", &format!("{X} {RULES} {STATISTICS}"));
    let made = db.apply(&sch(&format!("{X} {} {}", RULES.replace("> 10", "> 11"), STATISTICS.replace("(ndistinct)", "(mcv)"))));
    assert!(made.steps.iter().all(|s| !s.destructive), "{:#?}", made.steps);
    assert_eq!(pg.value("changed", "SELECT pg_get_statisticsobjdef(oid) FROM pg_statistic_ext WHERE stxname = 'one'"), "CREATE STATISTICS public.one (mcv) ON b, c FROM x");
}

#[test]
fn what_they_use_changes_under_them() {
    let Some(pg) = Pg::start(None) else { return };
    let db = Db::new(&pg, "under", &format!("{X} {RULES} {STATISTICS} INSERT INTO public.x VALUES (1, 'q', 2);"));
    let project = sch(&format!("{} {RULES} {STATISTICS}", X.replace("a int", "a bigint").replace("c int", "c bigint")));
    let chosen: Vec<String> = ids(&db.compare(&project)).into_iter().filter(|i| i.starts_with("column:")).collect();
    assert_eq!(chosen, ["column:public.log.a", "column:public.x.a", "column:public.x.c"]);
    let made = db.plan(&project, &chosen);
    assert_eq!(made.excluded, []);
    assert!(made.steps.iter().all(|s| !s.sql.contains("STATISTICS")) && made.steps.iter().any(|s| s.sql.starts_with("DROP RULE written")), "{:#?}", made.steps);
    db.run(&made);
    assert_eq!(pg.value("under", "SELECT (SELECT count(*) FROM pg_rewrite WHERE rulename <> '_RETURN' AND oid >= 16384) || ' ' || (SELECT count(*) FROM pg_statistic_ext)"), "3 3");
    let left = db.compare(&project);
    assert!(left.changes.iter().all(|c| c.maybe_same), "{left:#?}");
    // A column waits for the statistics and the rules that use it, and goes with them.
    let less = sch(&format!("{} {} CREATE STATISTICS public.all_kinds ON a, c FROM public.x; CREATE SCHEMA s;", X.replace("a int, b text, c int", "a bigint, c bigint").replace("a int", "a bigint"), RULES.lines().filter(|l| !l.contains("written")).collect::<String>()));
    let alone = db.plan(&less, &["column:public.x.b".into()]);
    assert!(alone.steps.is_empty() && alone.excluded.len() == 1, "{alone:#?}");
    let without_rule = db.plan(&less, &["column:public.x.b".into(), "rule:public.x:written".into()]);
    assert!(without_rule.steps.iter().all(|s| !s.sql.contains("DROP COLUMN")) && without_rule.excluded[0].1.contains("statistics"), "{without_rule:#?}");
    db.apply(&less);
    assert_eq!(pg.value("under", "SELECT string_agg(stxname, ',') FROM pg_statistic_ext"), "all_kinds");
}

#[test]
fn renames_keep_them() {
    let Some(pg) = Pg::start(None) else { return };
    let db = Db::new(&pg, "renamed", &format!("{X} {RULES} {STATISTICS}"));
    let renamed = |s: &str| s.replace("public.x", "public.z").replace("new.a", "new.a2").replace("old.a", "old.a2").replace("ON a,", "ON a2,");
    let project = sch(&format!("-- @prior x\nCREATE TABLE public.z (\n  -- @prior a\n  a2 int,\n  b text,\n  c int\n); CREATE TABLE public.log (a int, b text); {} {}", renamed(RULES), renamed(STATISTICS)));
    let made = db.apply(&project);
    assert!(!made.steps.iter().any(|s| s.sql.contains("RULE") || s.sql.contains("STATISTICS")), "{:#?}", made.steps);
}

#[test]
fn a_view_made_again_keeps_its_rules() {
    let Some(pg) = Pg::start(None) else { return };
    let rule = "CREATE RULE into_x AS ON INSERT TO public.v DO INSTEAD INSERT INTO public.x (a) VALUES (new.a);";
    let db = Db::new(&pg, "views", &format!("{X} CREATE VIEW public.v AS SELECT a, b FROM public.x; {rule}"));
    // A column less: the view cannot be replaced.
    let project = sch(&format!("{X} CREATE VIEW public.v AS SELECT a FROM public.x; {rule}"));
    let made = db.plan(&project, &["view:public.v".into()]);
    db.run(&made);
    assert_eq!(pg.value("views", "SELECT count(*) FROM pg_rewrite WHERE rulename = 'into_x'"), "1", "{:#?}", made.steps);
    // And when the type of a column that it reads changes.
    let project = sch(&format!("{} CREATE VIEW public.v AS SELECT a FROM public.x; {rule}", X.replace("a int", "a bigint")));
    db.apply(&project);
    assert_eq!(pg.value("views", "SELECT count(*) FROM pg_rewrite WHERE rulename = 'into_x'"), "1");
}

#[test]
fn a_sync_brings_them_into_the_project() {
    let Some(pg) = Pg::start(None) else { return };
    let db = Db::new(&pg, "sync", &format!("{F} {X} {RULES} {STATISTICS} {TRIGGERS} {STATES} COMMENT ON TRIGGER off ON public.x IS 't'; COMMENT ON STATISTICS s.apart IS 's'; CREATE INDEX xi ON public.x (a); COMMENT ON INDEX public.xi IS 'i';"));
    let project = sch(&format!("{F} {X} CREATE SCHEMA s;"));
    let found = db.compare(&project);
    let read = prepare_db(&db.read(), &db.options());
    let choice = SyncChoice { import: ids(&found), ..Default::default() };
    let mut state = State { tables: project.tables.clone(), opaque: project.opaque.clone(), ..Default::default() };
    for op in sync_ops(&project, &read, &found, &choice).unwrap() {
        apply_model_op(&mut state, op).unwrap();
    }
    let after = Schema { tables: state.tables, opaque: state.opaque, ..Schema::default() };
    assert_eq!(ids(&db.compare(&after)), Vec::<String>::new());
    let base = base_after_sync(None, &read, &found, &choice);
    assert_eq!(ids(&compare(&after, &db.read(), Some(&base), &db.options()).unwrap()), Vec::<String>::new());
}

const F: &str = "CREATE FUNCTION public.f() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NEW; END';";
const TRIGGERS: &str = "CREATE TRIGGER off BEFORE UPDATE OF a ON public.x FOR EACH ROW EXECUTE FUNCTION public.f(); CREATE TRIGGER \"On all\" AFTER INSERT ON public.x FOR EACH ROW EXECUTE FUNCTION public.f();
    CREATE TRIGGER plain AFTER DELETE ON public.x FOR EACH ROW EXECUTE FUNCTION public.f();";
const STATES: &str = "ALTER TABLE public.x DISABLE TRIGGER off; ALTER TABLE public.x ENABLE ALWAYS TRIGGER \"On all\"; ALTER TABLE public.x ENABLE REPLICA RULE written; ALTER TABLE public.x DISABLE RULE \"Only big\";";
const AS_THEY_ARE: &str = "SELECT (SELECT string_agg(tgname || tgenabled::text, ',' ORDER BY tgname COLLATE \"C\") FROM pg_trigger WHERE NOT tgisinternal) || ' ' || (SELECT string_agg(rulename || ev_enabled::text, ',' ORDER BY rulename COLLATE \"C\") FROM pg_rewrite WHERE rulename <> '_RETURN' AND oid >= 16384)";

#[test]
fn what_is_disabled_is_read_applied_and_kept() {
    let all = format!("{F} {X} {RULES} {TRIGGERS} {STATES}");
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        let project = sch(&all);
        let db = Db::new(&pg, "states", &all);
        assert_eq!(ids(&db.compare(&project)), Vec::<String>::new());
        assert_eq!(ids(&db.compare(&sch(&all.replace("DISABLE TRIGGER off", "ENABLE TRIGGER off")))), ["trigger:public.x"]);
        assert_eq!(ids(&db.compare(&sch(&all.replace("ENABLE REPLICA RULE", "DISABLE RULE")))), ["rule:public.x:written"]);
        let states = "On allA,offD,plainO Only bigD,nothingO,writtenR";
        assert_eq!(pg.value("states", AS_THEY_ARE), states);
        // What a new type drops and creates again is as before.
        db.apply(&sch(&all.replace("a int", "a bigint")));
        assert_eq!(pg.value("states", AS_THEY_ARE), states);
        // Only the states, there and back, and all of it on an empty database.
        let plain = sch(&format!("{F} {} {RULES} {TRIGGERS}", X.replace("a int", "a bigint")));
        let made = db.apply(&plain);
        assert!(made.steps.len() == 4 && made.steps.iter().all(|s| s.sql.starts_with("ALTER TABLE public.x ENABLE ")), "{:#?}", made.steps);
        let made = db.apply(&sch(&all.replace("a int", "a bigint")));
        assert_eq!((made.steps.len(), made.steps.iter().filter(|s| s.destructive).count()), (4, 3), "{:#?}", made.steps);
        assert_eq!(pg.value("states", AS_THEY_ARE), states);
        Db::new(&pg, "empty", "").apply(&project);
        assert_eq!(pg.value("empty", AS_THEY_ARE), states);
    }
}

/// A partition has the triggers of its parent: only what it says of its own is not read, and that is said.
#[test]
fn the_triggers_of_a_partitioned_table_are_disabled_with_it() {
    let Some(pg) = Pg::start(None) else { return };
    let all = format!("{F} CREATE TABLE public.p (a int) PARTITION BY LIST (a); CREATE TABLE public.p1 PARTITION OF public.p FOR VALUES IN (1); CREATE TRIGGER g AFTER INSERT ON public.p FOR EACH ROW EXECUTE FUNCTION public.f(); ALTER TABLE public.p DISABLE TRIGGER g;");
    let db = Db::new(&pg, "parts", &all);
    assert_eq!(ids(&db.compare(&sch(&all))), Vec::<String>::new());
    let two = Db::new(&pg, "parts2", "");
    two.apply(&sch(&all));
    assert_eq!(pg.value("parts2", "SELECT string_agg(tgenabled::text, '') FROM pg_trigger"), "DD");
    pg.psql("parts", "ALTER TABLE public.p1 ENABLE TRIGGER g").unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let r = rt.block_on(async { Postgres.read(&db.ds, None).await.unwrap().schema(&db.ds, &[], true).await.unwrap() });
    assert_eq!(r.warnings, ["In the database, neither read nor compared: DISABLE TRIGGER (1)"]);
}

#[test]
fn comments_are_read_applied_and_kept() {
    let comments = "COMMENT ON TRIGGER off ON public.x IS 'it''s off'; COMMENT ON RULE \"Only big\" ON public.x IS 'r'; COMMENT ON POLICY own ON public.x IS 'p'; COMMENT ON STATISTICS s.apart IS 's';
        COMMENT ON SEQUENCE public.q IS 'q';";
    let base = format!("{F} {X} CREATE SEQUENCE public.q; CREATE POLICY own ON public.x USING (a > 1); {RULES} {TRIGGERS} {STATISTICS}");
    let all = format!("{base} {comments}");
    let count = "SELECT count(*) FROM pg_description WHERE objoid >= 16384 AND classoid IN ('pg_trigger'::regclass, 'pg_rewrite'::regclass, 'pg_policy'::regclass, 'pg_statistic_ext'::regclass, 'pg_class'::regclass)";
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        let project = sch(&all);
        let db = Db::new(&pg, "said", &all);
        let found = db.compare(&project);
        assert!(found.changes.is_empty() && found.unnamed == 0, "{found:#?}");
        for (from, id) in [("'it''s off'", "trigger:public.x"), ("'r'", "rule:public.x:Only big"), ("'p'", "policy:public.x:own"), ("'s'", "statistics:public.x:s.apart"), ("'q'", "sequence:public.q")] {
            assert_eq!(ids(&db.compare(&sch(&all.replace(from, "'new'")))), [id]);
        }
        // What a new type drops and creates again has them still.
        db.apply(&sch(&all.replace("a int", "a bigint")));
        assert_eq!(pg.value("said", count), "5");
        // Taken away and given back, without anything else.
        let wide = |s: &str| sch(&s.replace("a int", "a bigint"));
        let made = db.apply(&wide(&base));
        assert!(made.steps.len() == 5 && made.steps.iter().all(|s| s.sql.starts_with("COMMENT ON") && s.sql.ends_with(" IS NULL;")), "{:#?}", made.steps);
        assert_eq!(pg.value("said", count), "0");
        db.apply(&wide(&all));
        assert_eq!(pg.value("said", count), "5");
        Db::new(&pg, "empty", "").apply(&project);
        assert_eq!(pg.value("empty", count), "5");
    }
}

#[test]
fn comments_of_indexes_and_constraints_are_read_applied_and_kept() {
    let base = "CREATE TABLE public.u (id int CONSTRAINT u_pk PRIMARY KEY); CREATE TABLE public.t (a int, b int CONSTRAINT nn NOT NULL, CONSTRAINT k CHECK (a > 0), CONSTRAINT uq UNIQUE (a), CONSTRAINT fk FOREIGN KEY (b) REFERENCES public.u (id));
        CREATE INDEX \"I i\" ON public.t (a); CREATE TABLE public.p (a int, CONSTRAINT pk2 CHECK (a > 0)) PARTITION BY LIST (a); CREATE TABLE public.p1 PARTITION OF public.p FOR VALUES IN (1); CREATE INDEX pi ON public.p (a);";
    let on = ["CONSTRAINT u_pk ON public.u", "CONSTRAINT k ON public.t", "CONSTRAINT uq ON public.t", "CONSTRAINT fk ON public.t", "INDEX public.\"I i\"", "CONSTRAINT pk2 ON public.p", "INDEX public.pi"];
    let all = format!("{base} {}", on.map(|on| format!("COMMENT ON {on} IS 'x';")).join(" "));
    let count = "SELECT count(*) FROM pg_description WHERE objoid >= 16384 AND classoid IN ('pg_constraint'::regclass, 'pg_class'::regclass)";
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        let project = sch(&all);
        let db = Db::new(&pg, "keys", &all);
        let found = db.compare(&project);
        assert!(found.changes.is_empty() && found.unnamed == 0, "{found:#?}");
        let wide = |s: &str| sch(&s.replace("a int, b int", "a bigint, b int").replace("a > 0), CONSTRAINT uq", "a > 1), CONSTRAINT uq").replace("ON public.t (a)", "ON public.t (a, b)"));
        db.apply(&wide(&all));
        assert_eq!(pg.value("keys", count), "7");
        let made = db.apply(&wide(base));
        assert!(made.steps.len() == 7 && made.steps.iter().all(|s| s.sql.ends_with(" IS NULL;")), "{:#?}", made.steps);
        db.apply(&wide(&all));
        assert_eq!(pg.value("keys", count), "7");
        Db::new(&pg, "empty", "").apply(&project);
        assert_eq!(pg.value("empty", count), "7");
    }
}

/// The name of a `NOT NULL`, that PostgreSQL keeps from 18.
#[test]
fn the_name_of_a_not_null_is_read_applied_and_kept() {
    let base = "CREATE TABLE public.t (id int CONSTRAINT has_id NOT NULL CONSTRAINT t_pk PRIMARY KEY, a int CONSTRAINT \"Has a\" NOT NULL, usual int NOT NULL, later int);
        CREATE TABLE public.p (a int CONSTRAINT part NOT NULL) PARTITION BY LIST (a); CREATE TABLE public.p1 PARTITION OF public.p FOR VALUES IN (1);";
    let names = "SELECT string_agg(conname, ',' ORDER BY conname) FROM pg_constraint WHERE contype = 'n' AND conrelid = 'public.t'::regclass";
    let next = base.replace("has_id", "with_id").replace("later int", "later int CONSTRAINT is_later NOT NULL");
    for (major, version) in [(15, "15.1"), (18, "18.1")] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        let db = Db::new(&pg, "names", base);
        let read = db.read();
        let got: Vec<Option<String>> = read.tables[&QName::new("public", "t")].columns.iter().map(|c| c.not_null_name.clone()).collect();
        assert_eq!(got, if major == 18 { vec![Some("has_id".to_string()), Some("Has a".into()), None, None] } else { vec![None; 4] });
        assert_eq!(read.opaque.iter().any(|o| o.sql.contains("CONSTRAINT part NOT NULL")), major == 18);
        assert_eq!(db.compare(&sch(base)).changes, []);
        let project = sch(&next);
        let cmp = db.compare(&project);
        let made = plan(&project, &read, &cmp, &ids(&cmp), &PlanOptions::default(), &db.options(), Some(version)).unwrap();
        db.run(&made);
        assert_eq!(db.compare(&project).changes, []);
        // A script made from the database gives the same names.
        let again = open_schema_core::ddl::full_script(&db.read()).unwrap().join("\n");
        let copy = Db::new(&pg, "copy", &again);
        assert_eq!(copy.compare(&project).changes, []);
        if major == 18 {
            assert_eq!(pg.value("names", names), "Has a,is_later,t_usual_not_null,with_id");
            assert_eq!(pg.value("copy", names), "Has a,is_later,t_usual_not_null,with_id");
        }
    }
}
