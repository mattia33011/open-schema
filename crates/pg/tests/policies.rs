//! Policies and row level security, compared and applied on a real Postgres.
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

mod common;

use common::Pg;
use open_schema_core::compare::sync::{base_after_sync, sync_ops, SyncChoice};
use open_schema_core::compare::{compare, prepare_db, Baseline, CompareOptions, Comparison};
use open_schema_core::datasource::Datasource;
use open_schema_core::model::Schema;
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

    fn compare(&self, project: &Schema, base: Option<&Baseline>) -> Comparison {
        compare(project, &self.read(), base, &self.options()).unwrap()
    }

    fn plan(&self, project: &Schema, ids: &[String]) -> Plan {
        let cmp = self.compare(project, None);
        plan(project, &self.read(), &cmp, ids, &PlanOptions::default(), &self.options(), Some("18.1")).unwrap()
    }

    fn run(&self, plan: &Plan) {
        let sql = plan.steps.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>().join("\n");
        self.pg.psql(&self.ds.database, &format!("BEGIN;\n{sql}\nCOMMIT;")).unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// Applies every difference, and nothing is left.
    fn apply(&self, project: &Schema) -> Plan {
        let made = self.plan(project, &ids(&self.compare(project, None)));
        assert_eq!(made.excluded, []);
        self.run(&made);
        let left = self.compare(project, None).changes;
        assert!(left.is_empty(), "{left:#?}\n{:#?}", made.steps);
        made
    }
}

fn ids(c: &Comparison) -> Vec<String> {
    c.changes.iter().map(|c| c.id.clone()).collect()
}

const X: &str = "CREATE TABLE public.x (a int, b text, c int, u name DEFAULT CURRENT_USER);";

#[test]
fn they_are_read_as_they_are_written() {
    let all = format!("{X} CREATE TABLE public.y (id int, k int) PARTITION BY LIST (k); CREATE TABLE public.\"Odd one\" (\"A b\" int);
        ALTER TABLE public.x ENABLE ROW LEVEL SECURITY, FORCE ROW LEVEL SECURITY; ALTER TABLE public.y ENABLE ROW LEVEL SECURITY; ALTER TABLE public.\"Odd one\" FORCE ROW LEVEL SECURITY;
        CREATE POLICY plain ON public.x; CREATE POLICY own ON public.x AS RESTRICTIVE FOR UPDATE TO bob, \"Al ice\" USING (x.a > 1 AND b IN ('q', 'r')) WITH CHECK (public.x.b <> 'q');
        CREATE POLICY mine ON public.x FOR SELECT TO PUBLIC USING (u = CURRENT_USER); CREATE POLICY \"New: one\" ON public.x FOR INSERT WITH CHECK (true); CREATE POLICY gone ON public.x FOR DELETE USING (a BETWEEN 1 AND 3);
        CREATE POLICY part ON public.y USING (k = 1); CREATE POLICY odd ON public.\"Odd one\" USING (\"A b\" > 0);");
    for major in [15, 18] {
        let Some(pg) = Pg::start_version(major, None) else { return };
        pg.psql("postgres", "CREATE ROLE bob; CREATE ROLE \"Al ice\";").unwrap();
        let project = sch(&all);
        let db = Db::new(&pg, "one", &all);
        let found = db.compare(&project, None);
        assert!(found.changes.is_empty() && found.unnamed == 0, "{major}: {found:#?}");
        // Another command, another role, another condition, permissive: each is a difference.
        for (from, to) in [("FOR UPDATE", "FOR ALL"), ("TO bob, \"Al ice\"", "TO bob"), ("x.a > 1", "x.a > 2"), ("AS RESTRICTIVE ", ""), ("<> 'q'", "<> 'z'")] {
            assert_eq!(ids(&db.compare(&sch(&all.replace(from, to)), None)), ["policy:public.x:own"], "{from}");
        }
        assert_eq!(ids(&db.compare(&sch(&all.replace(", FORCE ROW LEVEL SECURITY", "")), None)), ["row-security:public.x"]);
        // From nothing to all, and back.
        let two = Db::new(&pg, "two", "");
        two.apply(&project);
        two.apply(&sch(""));
        assert_eq!(pg.value("two", "SELECT count(*) FROM pg_policy"), "0");
    }
}

#[test]
fn what_a_policy_uses_changes_under_it() {
    let Some(pg) = Pg::start(None) else { return };
    let f = |body: &str, returns: &str| format!("CREATE FUNCTION public.f(i int) RETURNS {returns} LANGUAGE sql AS 'SELECT {body}';");
    let policies = "ALTER TABLE public.x ENABLE ROW LEVEL SECURITY; CREATE POLICY own ON public.x USING (a > 1); CREATE POLICY calls ON public.y USING (public.f(id) > 0);
        CREATE POLICY other ON public.y USING (EXISTS (SELECT 1 FROM public.x WHERE x.c = y.id)); CREATE POLICY still ON public.x USING (b = 'q');";
    let y = "CREATE TABLE public.y (id int);";
    let db = Db::new(&pg, "under", &format!("{} {X} {y} {policies} INSERT INTO public.x VALUES (5, 'q', 6);", f("i", "int")));
    // The types change, and so does what the function returns, that cannot be replaced.
    let project = sch(&format!("{} {} {y} {policies}", f("i::bigint", "bigint"), X.replace("a int", "a bigint").replace("c int", "c numeric(9,2)")));
    let chosen: Vec<String> = ids(&db.compare(&project, None)).into_iter().filter(|i| !i.starts_with("policy:")).collect();
    assert_eq!(chosen, ["column:public.x.a", "column:public.x.c", "function:public.f"]);
    let made = db.plan(&project, &chosen);
    assert_eq!(made.excluded, []);
    let of = |word: &str| made.steps.iter().filter(|s| s.sql.starts_with(word)).map(|s| (s.sql.split(' ').nth(2).unwrap().to_string(), s.destructive)).collect::<BTreeSet<_>>();
    let three: BTreeSet<_> = ["own", "calls", "other"].map(|n| (n.to_string(), false)).into();
    assert_eq!((of("DROP POLICY"), of("CREATE POLICY")), (three.clone(), three));
    db.run(&made);
    assert_eq!(pg.value("under", "SELECT count(*) || ' ' || (SELECT a || ' ' || c FROM public.x) FROM pg_policy"), "4 5 6.00");
    let left = db.compare(&project, None);
    assert!(left.changes.iter().all(|c| c.maybe_same), "{left:#?}");

    // A column goes with its policy; alone it waits.
    let without = sch(&format!("{} {} {y} {}", f("i::bigint", "bigint"), X.replace("a int, ", "").replace("c int", "c numeric(9,2)"), policies.replace("CREATE POLICY own ON public.x USING (a > 1);", "")));
    let alone = db.plan(&without, &["column:public.x.a".into()]);
    assert_eq!(alone.excluded.len(), 1);
    assert!(alone.excluded[0].1.contains("The policy own uses the column") && alone.steps.is_empty(), "{alone:#?}");
    let both = db.plan(&without, &["column:public.x.a".into(), "policy:public.x:own".into()]);
    assert!(both.excluded.is_empty() && both.steps.iter().any(|s| s.sql.starts_with("DROP POLICY own") && s.destructive), "{both:#?}");
    db.run(&both);
    assert_eq!(pg.value("under", "SELECT count(*) FROM pg_policy"), "3");
    // The function that a policy calls stays too.
    let no_function = db.plan(&sch(&format!("{} {y}", X.replace("a int, ", ""))), &["function:public.f".into()]);
    assert!(no_function.steps.is_empty() && no_function.excluded[0].1.contains("The policy calls uses it"), "{no_function:#?}");
}

#[test]
fn renames_keep_the_policies() {
    let Some(pg) = Pg::start(None) else { return };
    let db = Db::new(&pg, "renamed", "CREATE TABLE public.x (a int, b int); ALTER TABLE public.x ENABLE ROW LEVEL SECURITY; CREATE POLICY own ON public.x USING (a > 1); CREATE POLICY two ON public.x USING (b > 1);");
    let project = sch("-- @prior x\nCREATE TABLE public.z (\n  -- @prior a\n  a2 bigint,\n  b int\n); ALTER TABLE public.z ENABLE ROW LEVEL SECURITY; CREATE POLICY own ON public.z USING (a2 > 1); CREATE POLICY two ON public.z USING (b > 1);");
    let found = ids(&db.compare(&project, None));
    assert!(!found.iter().any(|i| i.starts_with("policy") || i.starts_with("row")), "{found:?}");
    let made = db.apply(&project);
    assert_eq!(made.steps.iter().filter(|s| s.sql.contains("POLICY")).count(), 2, "{:#?}", made.steps);
}

#[test]
fn what_only_the_database_has_comes_with_sync() {
    let Some(pg) = Pg::start(None) else { return };
    let policy = "ALTER TABLE public.x ENABLE ROW LEVEL SECURITY; CREATE POLICY own ON public.x USING (a > 1);";
    let new = "CREATE TABLE public.n (id int); ALTER TABLE public.n ENABLE ROW LEVEL SECURITY; CREATE POLICY np ON public.n USING (id > 0);";
    let db = Db::new(&pg, "synced", &format!("{X} {policy} {new}"));
    let project = sch(X);
    let cmp = db.compare(&project, None);
    assert_eq!(ids(&cmp), ["policy:public.x:own", "row-security:public.x", "table:public.n"]);
    assert!(cmp.changes[2].db.as_ref().unwrap().contains("CREATE POLICY np"), "{cmp:#?}");
    // Applied, it goes, and that is confirmed.
    let made = db.plan(&project, &["policy:public.x:own".into(), "row-security:public.x".into()]);
    assert!(made.steps.iter().filter(|s| s.item.is_some()).count() == 2 && made.steps.iter().filter(|s| s.item.is_some()).all(|s| s.destructive), "{made:#?}");

    // Imported, nothing is left, with the baseline or without.
    let o = db.options();
    let read = prepare_db(&db.read(), &o);
    let choice = SyncChoice { import: ids(&cmp), ..Default::default() };
    let mut s = State { tables: project.tables.clone(), opaque: project.opaque.clone(), ..Default::default() };
    for op in sync_ops(&project, &read, &cmp, &choice).unwrap() {
        apply_model_op(&mut s, op).unwrap();
    }
    let after = Schema { tables: s.tables, opaque: s.opaque, ..Schema::default() };
    let base = base_after_sync(None, &read, &cmp, &choice);
    assert!(db.compare(&after, None).changes.is_empty() && db.compare(&after, Some(&base)).changes.is_empty(), "{:#?}", db.compare(&after, Some(&base)));

    // A baseline written before: the database side has the policies, and nothing says it of the Project.
    let mut old = base.clone();
    old.project.opaque.retain(|o| o.kind != "policy" && o.kind != "row-security");
    old.db.opaque.retain(|o| o.kind != "row-security");
    assert_eq!(ids(&db.compare(&sch(&format!("{X} {new}")), Some(&old))), ["policy:public.x:own", "row-security:public.x"]);
    // Changed in the database since then.
    pg.psql("synced", "DROP POLICY np ON public.n; ALTER TABLE public.n DISABLE ROW LEVEL SECURITY; ALTER POLICY own ON public.x USING (a > 9);").unwrap();
    assert_eq!(ids(&db.compare(&after, Some(&base))), ["policy:public.n:np", "policy:public.x:own", "row-security:public.n"]);
}
