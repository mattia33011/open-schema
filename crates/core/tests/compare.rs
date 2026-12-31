//! Three-way compare, Sync and baseline (SPEC §5.2).

use open_schema_core::compare::baseline::{self, Meta, Source};
use open_schema_core::compare::sync::{base_after_apply, base_after_sync, get_part, set_part, sync_ops, PartValue, SyncChoice};
use open_schema_core::compare::*;
use open_schema_core::datasource::{add_ignore, load_ignore, remove_ignore, rename_ignore, Datasource, Datasources, SshTunnel};
use open_schema_core::model::*;
use open_schema_core::project::Project;
use open_schema_core::session::{Op, Session};
use open_schema_core::sql::{assemble, parse_file};
use proptest::prelude::*;
use std::collections::BTreeSet;
use std::fs;

fn compare(project: &Schema, db: &Schema, base: Option<&Baseline>, o: &CompareOptions) -> Comparison {
    open_schema_core::compare::compare(project, db, base, o).unwrap()
}

pub fn sch(sql: &str) -> Schema {
    let (stmts, _) = parse_file(sql).unwrap_or_else(|e| panic!("{e}\n{sql}"));
    assemble(vec![("t.sql".into(), stmts)]).0
}

fn ds(extra: &str) -> Datasource {
    let y = format!("datasources:\n- id: d1\n  host: h\n  database: d\n  user: u\n{extra}");
    Datasources::parse(&y).unwrap().datasources.remove(0)
}

fn opts(ds: &Datasource) -> CompareOptions<'_> {
    CompareOptions { ds, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() }
}

fn base(p: &str, d: &str, o: &CompareOptions) -> Baseline {
    Baseline { project: prepare_project(&sch(p), o), db: prepare_db(&sch(d), o) }
}

fn run(p: &str, d: &str, b: Option<(&str, &str)>, o: &CompareOptions) -> Comparison {
    compare(&sch(p), &sch(d), b.map(|(bp, bd)| base(bp, bd, o)).as_ref(), o)
}

fn ids(c: &Comparison) -> Vec<&str> {
    c.changes.iter().map(|c| c.id.as_str()).collect()
}

fn get<'a>(c: &'a Comparison, id: &str) -> &'a Change {
    c.changes.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{id} not in {:?}", ids(c)))
}

fn side(c: &Comparison, id: &str) -> Side {
    get(c, id).side
}

fn q(s: &str, n: &str) -> QName {
    QName::new(s, n)
}

// ---------------------------------------------------------------- two-way

const TWO_P: &str = "
CREATE TABLE s.u (id bigint PRIMARY KEY);
CREATE TABLE s.t (id bigint NOT NULL, a text, b int, CONSTRAINT t_pk PRIMARY KEY (id), CONSTRAINT ck CHECK (b > 0));
CREATE INDEX t_a_idx ON s.t (a);
ALTER TABLE s.t ADD CONSTRAINT t_fk FOREIGN KEY (b) REFERENCES s.u (id);
COMMENT ON TABLE s.t IS 'P';
ALTER TABLE s.t OWNER TO alice;
";
const TWO_D: &str = "
CREATE TABLE s.u (id bigint PRIMARY KEY);
CREATE TABLE s.t (id bigint NOT NULL, a varchar(5), c date, CONSTRAINT t_pk PRIMARY KEY (id), CONSTRAINT ck CHECK (id > 0));
COMMENT ON TABLE s.t IS 'D';
ALTER TABLE s.t OWNER TO bob;
";

#[test]
fn two_way_differences_per_part_kind() {
    let d = ds("");
    let c = run(TWO_P, TWO_D, None, &opts(&d));
    assert!(c.first);
    assert_eq!(ids(&c), ["column:s.t.a", "column:s.t.b", "column:s.t.c", "constraint:s.t:ck", "fk:s.t:t_fk", "index:s.t:t_a_idx", "props:s.t"]);
    assert!(c.changes.iter().all(|c| c.side == Side::TwoWay && c.rename.is_none() && c.blocked.is_none()));
    let b = get(&c, "column:s.t.b");
    assert_eq!((b.project.as_deref(), b.db.as_deref()), (Some("b integer"), None));
    let cc = get(&c, "column:s.t.c");
    assert_eq!((cc.project.as_ref(), cc.db.as_deref()), (None, Some("c date")));
    let a = get(&c, "column:s.t.a");
    assert_eq!((a.project.as_deref(), a.db.as_deref()), (Some("a text"), Some("a varchar(5)")));
    let p = get(&c, "props:s.t");
    assert_eq!(p.project.as_deref(), Some("COMMENT ON TABLE s.t IS 'P';\nALTER TABLE s.t OWNER TO alice;"));
    assert!(p.db.as_deref().unwrap().contains("bob"));
    assert_eq!(get(&c, "index:s.t:t_a_idx").db, None);
    assert!(get(&c, "fk:s.t:t_fk").project.as_deref().unwrap().starts_with("ALTER TABLE s.t ADD CONSTRAINT t_fk"));
}

#[test]
fn identical_sides_have_no_changes_and_annotations_do_not_count() {
    let d = ds("");
    let annotated = "-- @flag red\nCREATE TABLE s.t (\n  -- @note x\n  id bigint NOT NULL,\n  -- @prior nothing\n  CONSTRAINT pk PRIMARY KEY (id)\n);\n-- @note index\nCREATE INDEX t_i ON s.t (id);";
    let plain = "CREATE TABLE s.t (id bigint NOT NULL, CONSTRAINT pk PRIMARY KEY (id));\nCREATE INDEX t_i ON s.t (id);";
    let c = run(annotated, plain, None, &opts(&d));
    assert!(c.changes.is_empty() && c.first, "{:?}", c.changes);
    let c = run(annotated, plain, Some((plain, plain)), &opts(&d));
    assert!(c.changes.is_empty() && !c.first);
}

#[test]
fn table_on_one_side_only_is_one_table_item() {
    let d = ds("");
    let p = "CREATE TABLE s.only_p (id bigint, x text);";
    let dbs = "CREATE TABLE s.only_d (n date);";
    let c = run(p, dbs, None, &opts(&d));
    assert_eq!(ids(&c), ["table:s.only_d", "table:s.only_p"]);
    assert_eq!(side(&c, "table:s.only_p"), Side::TwoWay);
    assert!(get(&c, "table:s.only_p").project.as_deref().unwrap().contains("CREATE TABLE s.only_p"));
    assert_eq!(get(&c, "table:s.only_p").db, None);
    assert_eq!(get(&c, "table:s.only_d").project, None);
    // With a baseline: new in the Project → Project; new in the database → Db; dropped in the
    // database (still in both snapshots) → Db with the Project text.
    let c = run(p, dbs, Some(("", "")), &opts(&d));
    assert_eq!((side(&c, "table:s.only_p"), side(&c, "table:s.only_d")), (Side::Project, Side::Db));
    let both = "CREATE TABLE s.gone (id bigint, x text);";
    let c = run(both, "", Some((both, both)), &opts(&d));
    assert_eq!(ids(&c), ["table:s.gone"]);
    assert_eq!(side(&c, "table:s.gone"), Side::Db);
    assert!(get(&c, "table:s.gone").project.is_some() && get(&c, "table:s.gone").db.is_none());
}

// ---------------------------------------------------------------- three-way

#[test]
fn three_way_sides() {
    let d = ds("");
    let t = |ty: &str| format!("CREATE TABLE s.t (id bigint, a {ty});");
    let (b, x, y) = (t("text"), t("varchar(5)"), t("varchar(9)"));
    let o = opts(&d);
    // Nothing changed.
    assert!(run(&b, &b, Some((&b, &b)), &o).changes.is_empty());
    // Project only.
    assert_eq!(side(&run(&x, &b, Some((&b, &b)), &o), "column:s.t.a"), Side::Project);
    // Database only.
    assert_eq!(side(&run(&b, &x, Some((&b, &b)), &o), "column:s.t.a"), Side::Db);
    // Both changed to the same thing: no item.
    assert!(run(&x, &x, Some((&b, &b)), &o).changes.is_empty());
    // Both changed differently.
    let c = run(&x, &y, Some((&b, &b)), &o);
    assert_eq!(side(&c, "column:s.t.a"), Side::Conflict);
    assert_eq!(get(&c, "column:s.t.a").project.as_deref(), Some("a varchar(5)"));
    assert_eq!(get(&c, "column:s.t.a").db.as_deref(), Some("a varchar(9)"));
    // The two snapshots differ (the database rewrote the text) but each side matches its own.
    let rewritten = "CREATE TABLE s.t (id bigint, a text, CONSTRAINT ck CHECK (id >= (0)::bigint));";
    let written = "CREATE TABLE s.t (id bigint, a text, CONSTRAINT ck CHECK (id >= 0));";
    assert!(run(written, rewritten, Some((written, rewritten)), &o).changes.is_empty());
    // A part added in the Project only, one removed in the database only.
    let with_b = "CREATE TABLE s.t (id bigint, a text, b date);";
    assert_eq!(side(&run(with_b, &b, Some((&b, &b)), &o), "column:s.t.b"), Side::Project);
    assert_eq!(side(&run(&b, with_b, Some((with_b, with_b)), &o), "column:s.t.b"), Side::Project);
    assert_eq!(side(&run(&b, with_b, Some((&b, &b)), &o), "column:s.t.b"), Side::Db);
}

// ---------------------------------------------------------------- renames

#[test]
fn declared_table_rename() {
    let d = ds("");
    let p = "-- @prior old_t\nCREATE TABLE s.new_t (id bigint, x text);";
    let db = "CREATE TABLE s.old_t (id bigint, x text);";
    let c = run(p, db, None, &opts(&d));
    assert_eq!(ids(&c), ["table:s.new_t"]);
    let ch = get(&c, "table:s.new_t");
    assert_eq!(ch.rename, Some(Rename { from: "s.old_t".into(), proposed: false }));
    assert_eq!(ch.side, Side::TwoWay);
    assert!(ch.project.as_deref().unwrap().contains("CREATE TABLE s.new_t"));
    assert!(ch.db.as_deref().unwrap().contains("CREATE TABLE s.old_t"), "shows the old DB definition");
    let c = run(p, db, Some((p, db)), &opts(&d));
    assert_eq!(side(&c, "table:s.new_t"), Side::Project);
    // The rename plus a changed column: parts compare after the rename.
    let db2 = "CREATE TABLE s.old_t (id bigint, x varchar(3));";
    let c = run(p, db2, Some((p, db)), &opts(&d));
    assert_eq!(ids(&c), ["column:s.new_t.x", "table:s.new_t"]);
    // A @prior whose old name is not in the database, or whose new table exists, is no rename.
    let c = run("-- @prior zzz\nCREATE TABLE s.new_t (id bigint);", "CREATE TABLE s.new_t (id bigint, y date);", None, &opts(&d));
    assert_eq!(ids(&c), ["column:s.new_t.y"]);
    // The old name is still in the Project: not a rename.
    let both = "-- @prior old_t\nCREATE TABLE s.new_t (id bigint);\nCREATE TABLE s.old_t (id bigint);";
    let c = run(both, "CREATE TABLE s.old_t (id bigint);", None, &opts(&d));
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{c:?}");
}

#[test]
fn declared_column_rename() {
    let d = ds("");
    let p = "CREATE TABLE s.t (id bigint,\n  -- @prior old_c\n  new_c text);";
    let db = "CREATE TABLE s.t (id bigint, old_c text);";
    let c = run(p, db, None, &opts(&d));
    assert_eq!(ids(&c), ["column:s.t.new_c"]);
    let ch = get(&c, "column:s.t.new_c");
    assert_eq!(ch.rename, Some(Rename { from: "old_c".into(), proposed: false }));
    assert_eq!((ch.project.as_deref(), ch.db.as_deref()), (Some("new_c text"), Some("old_c text")));
    assert_eq!(ch.side, Side::TwoWay);
    let c = run(p, db, Some((p, db)), &opts(&d));
    assert_eq!(side(&c, "column:s.t.new_c"), Side::Project);
}

#[test]
fn guessed_table_rename_is_a_db_proposal() {
    let d = ds("");
    let p = "CREATE TABLE s.a (id bigint, x text);";
    let db = "CREATE TABLE s.b (id bigint, x text);";
    for b in [None, Some((p, p))] {
        let c = run(p, db, b, &opts(&d));
        assert_eq!(ids(&c), ["table:s.b"]);
        let ch = get(&c, "table:s.b");
        assert_eq!(ch.rename, Some(Rename { from: "s.a".into(), proposed: true }));
        assert_eq!(ch.side, Side::Db);
        assert!(ch.project.as_deref().unwrap().contains("CREATE TABLE s.a"), "old definition from the Project");
        assert!(ch.db.as_deref().unwrap().contains("CREATE TABLE s.b"));
    }
    // Two candidates with the same shape: no guess, plain table items.
    let p2 = "CREATE TABLE s.a1 (id bigint, x text);\nCREATE TABLE s.a2 (id bigint, x text);";
    let d2 = "CREATE TABLE s.b1 (id bigint, x text);\nCREATE TABLE s.b2 (id bigint, x text);";
    let c = run(p2, d2, None, &opts(&d));
    assert_eq!(ids(&c), ["table:s.a1", "table:s.a2", "table:s.b1", "table:s.b2"]);
    assert!(c.changes.iter().all(|c| c.rename.is_none()));
    // A different shape or schema is no rename either.
    let c = run(p, "CREATE TABLE t.b (id bigint, x text);", None, &opts(&d));
    assert!(c.changes.iter().all(|c| c.rename.is_none()));
}

#[test]
fn guessed_column_rename_is_a_db_proposal() {
    let d = ds("");
    let p = "CREATE TABLE s.t (id bigint, old_c text NOT NULL);";
    let db = "CREATE TABLE s.t (id bigint, new_c text NOT NULL);";
    for b in [None, Some((p, p))] {
        let c = run(p, db, b, &opts(&d));
        assert_eq!(ids(&c), ["column:s.t.new_c"]);
        let ch = get(&c, "column:s.t.new_c");
        assert_eq!(ch.rename, Some(Rename { from: "old_c".into(), proposed: true }));
        assert_eq!(ch.side, Side::Db);
        assert_eq!((ch.project.as_deref(), ch.db.as_deref()), (Some("old_c text NOT NULL"), Some("new_c text NOT NULL")));
    }
    // Two columns of the same shape on one side: ambiguous.
    let p2 = "CREATE TABLE s.t (id bigint, a text, b text);";
    let d2 = "CREATE TABLE s.t (id bigint, c text, d text);";
    let c = run(p2, d2, None, &opts(&d));
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{c:?}");
    assert_eq!(c.changes.len(), 4);
}

// ---------------------------------------------------------------- filters, ignore, lint

#[test]
fn ignore_globs_and_lint_blocks() {
    let d = ds("");
    let p = "CREATE TABLE s.t (id bigint, c text, e int);\nCREATE TABLE s.skip_me (id bigint);\nCREATE VIEW s.v AS SELECT 1 AS x;";
    let db = "CREATE TABLE s.t (id bigint, c date, e date);\nCREATE VIEW s.v AS SELECT 2 AS x;";
    let mut o = opts(&d);
    let all = compare(&sch(p), &sch(db), None, &o);
    assert_eq!(ids(&all), ["column:s.t.c", "column:s.t.e", "table:s.skip_me", "view:s.v"]);
    o.ignore = vec!["s.t.c".into(), "s.skip*".into(), "s.v".into()];
    let c = compare(&sch(p), &sch(db), None, &o);
    assert_eq!(ids(&c), ["column:s.t.e"]);
    assert_eq!(c.ignored, 3);
    // Lint errors block the table's items, not other tables.
    let mut o = opts(&d);
    o.lint_errors.insert(q("s", "t"));
    let c = compare(&sch(p), &sch(db), None, &o);
    assert!(get(&c, "column:s.t.c").blocked.as_deref().unwrap().contains("Lint"));
    assert!(get(&c, "table:s.skip_me").blocked.is_none());
}

#[test]
fn datasource_filters() {
    let p = "CREATE TABLE s.t (id bigint);";
    let db = "CREATE TABLE s.t (id bigint);\nCREATE TABLE x.other (id bigint);\nCREATE TABLE s.tmp_a (id bigint);\nCREATE VIEW s.tmp_v AS SELECT 1 AS x;\nCREATE VIEW s.keep_v AS SELECT 1 AS x;\nCREATE EXTENSION pg_trgm;";
    let d = ds("");
    let c = run(p, db, None, &opts(&d));
    assert_eq!(ids(&c), ["extension:pg_trgm", "table:s.tmp_a", "table:x.other", "view:s.keep_v", "view:s.tmp_v"]);
    let d = ds("  include:\n  - s.*\n");
    let c = run(p, db, None, &opts(&d));
    assert_eq!(ids(&c), ["extension:pg_trgm", "table:s.tmp_a", "view:s.keep_v", "view:s.tmp_v"]);
    // `exclude` wins, and objects of excluded names go too; extensions and schemas stay.
    let d = ds("  include:\n  - s.*\n  exclude:\n  - s.tmp*\n");
    let c = run(p, db, None, &opts(&d));
    assert_eq!(ids(&c), ["extension:pg_trgm", "view:s.keep_v"]);
}

// ---------------------------------------------------------------- roles, owner, grants

#[test]
fn role_map_maps_owner_and_grantees_back() {
    let d = ds("  role_map:\n    app_owner: real_owner\n    reader: real_reader\n");
    let mut o = opts(&d);
    o.manage_grants = true;
    let p = "CREATE TABLE s.t (id bigint);\nALTER TABLE s.t OWNER TO app_owner;\nGRANT SELECT ON s.t TO reader;";
    let db = "CREATE TABLE s.t (id bigint);\nALTER TABLE s.t OWNER TO real_owner;\nGRANT SELECT ON s.t TO real_reader;";
    assert!(compare(&sch(p), &sch(db), None, &o).changes.is_empty());
    let prepared = prepare_db(&sch(db), &o);
    assert_eq!(prepared.tables[&q("s", "t")].owner.as_deref(), Some("app_owner"));
    assert!(prepared.opaque[0].sql.ends_with("TO reader"), "{}", prepared.opaque[0].sql);
    // An unmapped role is compared as it is.
    let other = db.replace("real_owner", "bob");
    let c = compare(&sch(p), &sch(&other), None, &o);
    assert_eq!(ids(&c), ["props:s.t"]);
}

#[test]
fn owner_rules() {
    let p = "CREATE TABLE s.t (id bigint);\nALTER TABLE s.t OWNER TO alice;";
    let db = "CREATE TABLE s.t (id bigint);\nALTER TABLE s.t OWNER TO bob;";
    let d = ds("");
    assert_eq!(ids(&run(p, db, None, &opts(&d))), ["props:s.t"]);
    // ignore_owner: the owner is not compared.
    let d2 = ds("  ignore_owner: true\n");
    assert!(run(p, db, None, &opts(&d2)).changes.is_empty());
    // The Project has no owner: unmanaged.
    assert!(run("CREATE TABLE s.t (id bigint);", db, None, &opts(&d)).changes.is_empty());
    // A comment still counts without an owner.
    let c = run("CREATE TABLE s.t (id bigint);\nCOMMENT ON TABLE s.t IS 'x';", db, None, &opts(&d));
    assert_eq!(ids(&c), ["props:s.t"]);
    // New table: the owner is in its text unless ignored.
    let c = run(p, "", None, &opts(&d));
    assert!(get(&c, "table:s.t").project.as_deref().unwrap().contains("OWNER TO alice"));
    let c = run(p, "", None, &opts(&d2));
    assert!(!get(&c, "table:s.t").project.as_deref().unwrap().contains("OWNER"));
}

#[test]
fn grants_compared_only_when_managed() {
    let tbl = "CREATE TABLE s.t (id bigint);\n";
    let p = format!("{tbl}GRANT SELECT ON s.t TO a;");
    let db = format!("{tbl}GRANT SELECT, INSERT ON s.t TO a;");
    let d = ds("");
    let mut o = opts(&d);
    // manage_grants off.
    assert!(compare(&sch(&p), &sch(&db), None, &o).changes.is_empty());
    o.manage_grants = true;
    let c = compare(&sch(&p), &sch(&db), None, &o);
    assert_eq!(ids(&c), ["grants:s.t"]);
    assert!(get(&c, "grants:s.t").db.as_deref().unwrap().contains("INSERT, SELECT"));
    // Same set written differently.
    let same = format!("{tbl}GRANT INSERT ON TABLE s.t TO a;\nGRANT SELECT ON s.t TO a, PUBLIC;");
    let c = compare(&sch(&same), &sch(&format!("{tbl}GRANT SELECT, INSERT ON s.t TO a;\nGRANT SELECT ON s.t TO PUBLIC;")), None, &o);
    assert!(c.changes.is_empty(), "{:?}", c.changes);
    // The Project has no GRANT for the object: its grants are not managed.
    assert!(compare(&sch(tbl), &sch(&db), None, &o).changes.is_empty());
    // ignore_grants of the datasource.
    let d2 = ds("  ignore_grants: true\n");
    let mut o2 = opts(&d2);
    o2.manage_grants = true;
    assert!(compare(&sch(&p), &sch(&db), None, &o2).changes.is_empty());
    // REVOKE and other statements stay as written, grouped by object.
    let c = compare(&sch(&format!("{tbl}GRANT SELECT ON s.t TO a;\nREVOKE SELECT ON s.t FROM b;")), &sch(&format!("{tbl}GRANT SELECT ON s.t TO a;")), None, &o);
    assert_eq!(ids(&c), ["grants:s.t"]);
}

// ---------------------------------------------------------------- opaque, unnamed

#[test]
fn opaque_objects_compare_after_normalization() {
    let d = ds("");
    let o = opts(&d);
    let a = "CREATE VIEW s.v AS SELECT 1   AS  x;\nCREATE FUNCTION s.f(a int) RETURNS int LANGUAGE sql AS 'select 1';";
    let b = "create view s.v as\n  select 1 as x;\nCREATE FUNCTION s.f(a int) RETURNS int LANGUAGE sql AS 'select 1';";
    assert!(run(a, b, None, &o).changes.is_empty());
    let c = run(a, "CREATE VIEW s.v AS SELECT 2 AS x;", None, &o);
    assert_eq!(ids(&c), ["function:s.f", "view:s.v"]);
    assert_eq!(get(&c, "function:s.f").db, None);
    assert!(get(&c, "view:s.v").project.as_deref().unwrap().ends_with("x;"));
    // Statements of one object are grouped; order does not matter; trigger and comment too.
    let g1 = "CREATE VIEW s.v AS SELECT 1 AS x;\nCOMMENT ON VIEW s.v IS 'c';";
    let g2 = "COMMENT ON VIEW s.v IS 'c';\nCREATE VIEW s.v AS SELECT 1 AS x;";
    assert!(run(g1, g2, None, &o).changes.is_empty());
}

#[test]
fn unnamed_statements_are_counted() {
    let d = ds("");
    let one = "COMMENT ON COLUMN s.nope.x IS 'a';";
    let c = run(one, &format!("{one}\n{}", "COMMENT ON COLUMN s.nope.y IS 'b';"), None, &opts(&d));
    assert_eq!(c.unnamed, 3);
    assert!(c.changes.is_empty());
}

// ---------------------------------------------------------------- ids and keys

#[test]
fn keys_ids_paths_and_object_names() {
    let k = |s: &str, n: &str, part| ItemKey::new(q(s, n), part);
    assert_eq!(k("s", "t", Part::Table).path(), "s.t");
    assert_eq!(k("s", "t", Part::Props).id(), "props:s.t");
    assert_eq!(k("s", "t", Part::Constraint { name: "c".into() }).path(), "s.t:c");
    assert_eq!(k("s", "t", Part::ForeignKey { name: "f".into() }).path(), "s.t:f");
    assert_eq!(k("s", "v", Part::Object { object: "view".into() }).path(), "s.v");
    assert_eq!(object_name(&q("", "pg_trgm")), "pg_trgm");
    assert_eq!(object_name(&q("a", "a")), "a");
    assert_eq!(object_name(&q("a", "b")), "a.b");
}

// ---------------------------------------------------------------- sync

const SYNC_P: &str = "
-- @note keep me
CREATE TABLE s.t (
  -- @flag red
  id bigint NOT NULL,
  a text,
  CONSTRAINT pk PRIMARY KEY (id)
);
COMMENT ON TABLE s.t IS 'mine';
CREATE VIEW s.v AS SELECT 1 AS x;
CREATE TABLE s.gone (id bigint);
";
const SYNC_D: &str = "
CREATE TABLE s.t (id bigint NOT NULL, a varchar(9), b date, CONSTRAINT pk PRIMARY KEY (id));
COMMENT ON TABLE s.t IS 'theirs';
ALTER TABLE s.t OWNER TO bob;
CREATE VIEW s.v AS SELECT 2 AS x;
CREATE TABLE s.fresh (id bigint, n int);
";

fn session(sql: &str) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/all.sql"), sql).unwrap();
    let p = Project::open(dir.path()).unwrap();
    (dir, Session::new(p))
}

fn choice(import: &[&str]) -> SyncChoice {
    SyncChoice { import: import.iter().map(|s| s.to_string()).collect(), ..Default::default() }
}

/// Applies the Sync of `import` and returns the new Project.
fn sync(project: &str, db: &str, base: Option<(&str, &str)>, c: &SyncChoice) -> Result<Schema, String> {
    let d = ds("");
    let o = opts(&d);
    let (_dir, mut s) = session(project);
    let cmp = compare(&s.project.schema, &sch(db), base.map(|(a, b)| self::base(a, b, &o)).as_ref(), &o);
    let ops = sync_ops(&s.project.schema, &prepare_db(&sch(db), &o), &cmp, c)?;
    s.apply(ops.into_iter().map(Op::Model).collect(), None)?;
    Ok(s.project.schema.clone())
}

#[test]
fn sync_imports_parts_keeping_annotations() {
    let all = ["column:s.t.a", "column:s.t.b", "props:s.t", "table:s.fresh", "table:s.gone", "view:s.v"];
    let out = sync(SYNC_P, SYNC_D, None, &choice(&all)).unwrap();
    let t = &out.tables[&q("s", "t")];
    assert_eq!(t.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["id", "a", "b"]);
    assert_eq!(t.columns[0].annotations[0].raw, "@flag red", "annotations of the Project stay on parts");
    assert_eq!(t.columns[1].data_type, "varchar(9)");
    assert_eq!(t.comment.as_deref(), Some("theirs"));
    assert_eq!(t.owner, None, "an owner the Project does not manage stays unmanaged");
    assert_eq!(t.annotations[0].raw, "@note keep me");
    assert!(out.tables.contains_key(&q("s", "fresh")) && !out.tables.contains_key(&q("s", "gone")));
    assert!(out.opaque.iter().any(|o| o.kind == "view" && o.sql.contains("SELECT 2")), "objects replaced");
}

#[test]
fn sync_partial_import_and_table_with_annotations() {
    // Importing a whole table that exists on both sides keeps its annotations.
    let out = sync(SYNC_P, SYNC_D.replace("varchar(9)", "text").as_str(), None, &choice(&["props:s.t"])).unwrap();
    assert_eq!(out.tables[&q("s", "t")].comment.as_deref(), Some("theirs"));
    // Nothing chosen: no ops.
    let d = ds("");
    let o = opts(&d);
    let p = sch(SYNC_P);
    let cmp = compare(&p, &sch(SYNC_D), None, &o);
    assert!(sync_ops(&p, &prepare_db(&sch(SYNC_D), &o), &cmp, &SyncChoice::default()).unwrap().is_empty());
}

#[test]
fn sync_removes_objects_and_grants_replaced() {
    let d = ds("");
    let mut o = opts(&d);
    o.manage_grants = true;
    let p = "CREATE TABLE s.t (id bigint);\nGRANT SELECT ON s.t TO a;\nCREATE VIEW s.v AS SELECT 1 AS x;";
    let db = "CREATE TABLE s.t (id bigint);\nGRANT INSERT ON s.t TO a;";
    let (_dir, mut s) = session(p);
    let cmp = compare(&s.project.schema, &sch(db), None, &o);
    let ops = sync_ops(&s.project.schema, &prepare_db(&sch(db), &o), &cmp, &choice(&["grants:s.t", "view:s.v"])).unwrap();
    s.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    let grants: Vec<_> = s.project.schema.opaque.iter().filter(|o| o.kind == "grant").map(|o| o.sql.as_str()).collect();
    assert_eq!(grants, ["GRANT INSERT ON TABLE s.t TO a"]);
    assert!(s.project.schema.opaque.iter().all(|o| o.kind != "view"), "removed object");
}

#[test]
fn sync_errors() {
    // An item changed in the Project goes to the database with Applica.
    let e = sync("CREATE TABLE s.t (id bigint, a int);", "CREATE TABLE s.t (id bigint);", Some(("CREATE TABLE s.t (id bigint);", "CREATE TABLE s.t (id bigint);")), &choice(&["column:s.t.a"])).unwrap_err();
    assert!(e.contains("column:s.t.a") && e.contains("with Apply"), "{e}");
    // A part of a table the Project does not have yet (its guessed rename is not imported).
    let e = sync("CREATE TABLE s.a (id bigint, x text);", "CREATE TABLE s.b (id bigint, x text);\nCREATE INDEX b_i ON s.b (x);", Some(("CREATE TABLE s.a (id bigint, x text);", "CREATE TABLE s.a (id bigint, x text);")), &choice(&["index:s.b:b_i"])).unwrap_err();
    assert!(e.contains("index:s.b:b_i") && e.contains("s.b"), "{e}");
}

#[test]
fn sync_proposed_renames_add_prior() {
    let p = "-- @note n\nCREATE TABLE s.a (id bigint, x text NOT NULL);";
    let db = "CREATE TABLE s.b (id bigint, x text NOT NULL);";
    let out = sync(p, db, None, &choice(&["table:s.b"])).unwrap();
    let t = &out.tables[&q("s", "b")];
    assert!(!out.tables.contains_key(&q("s", "a")));
    assert_eq!(t.annotations.iter().map(|a| a.raw.as_str()).collect::<Vec<_>>(), ["@prior a", "@note n"]);
    // Column rename inside a table.
    let p = "CREATE TABLE s.t (id bigint,\n  -- @flag x\n  old_c text NOT NULL);";
    let db = "CREATE TABLE s.t (id bigint, new_c text NOT NULL);";
    let out = sync(p, db, None, &choice(&["column:s.t.new_c"])).unwrap();
    let c = &out.tables[&q("s", "t")].columns[1];
    assert_eq!(c.name, "new_c");
    assert_eq!(c.annotations.iter().map(|a| a.raw.as_str()).collect::<Vec<_>>(), ["@prior old_c", "@flag x"]);
    // Split: not a rename, the old goes and the new comes in.
    let mut ch = choice(&["table:s.b"]);
    ch.split = vec!["table:s.b".into()];
    let out = sync("CREATE TABLE s.a (id bigint, x text);", "CREATE TABLE s.b (id bigint, x text);", None, &ch).unwrap();
    assert!(out.tables.contains_key(&q("s", "b")) && !out.tables.contains_key(&q("s", "a")));
    assert!(out.tables[&q("s", "b")].annotations.is_empty());
    let mut ch = choice(&["column:s.t.new_c"]);
    ch.split = vec!["column:s.t.new_c".into()];
    let out = sync("CREATE TABLE s.t (id bigint, old_c text NOT NULL);", db, None, &ch).unwrap();
    let names: Vec<_> = out.tables[&q("s", "t")].columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "new_c"]);
}

/// PostgreSQL renames the column in the keys, checks and indexes too: they are not differences.
#[test]
fn sync_of_a_guessed_rename_leaves_nothing() {
    const P: &str = "CREATE TABLE s.t (id bigint, x int, g int GENERATED ALWAYS AS (x * 2) STORED, CONSTRAINT t_pkey PRIMARY KEY (id), CONSTRAINT x_ok CHECK (x > 0));
        CREATE INDEX i ON s.t (x) WHERE x > 1;
        CREATE TABLE s.r (n int, t_id bigint, CONSTRAINT r_fk FOREIGN KEY (t_id) REFERENCES s.t (id));";
    let d = ds("");
    let o = opts(&d);
    let id = P.replace("t (id", "t (id2").replace("(id)", "(id2)");
    let x = P.replace(" x ", " x2 ").replace("(x", "(x2");
    let r = P.replace("t_id", "t_id2");
    let moved = P.replace("s.t ", "s.t2 ").replace("n int", "n bigint");
    for (db, id, rename) in [(&id, "column:s.t.id2", true), (&x, "column:s.t.x2", true), (&r, "column:s.r.t_id2", true), (&moved, "table:s.t2", true), (&id, "column:s.t.id2", false), (&moved, "table:s.t2", false)] {
        let (_dir, mut s) = session(P);
        let start = base(P, P, &o);
        let prepared = prepare_db(&sch(db), &o);
        let cmp = compare(&s.project.schema, &sch(db), Some(&start), &o);
        assert!(get(&cmp, id).rename.is_some(), "{id}");
        let all: Vec<&str> = cmp.changes.iter().map(|c| c.id.as_str()).collect();
        let c = SyncChoice { split: if rename { vec![] } else { vec![id.to_string()] }, ..choice(&all) };
        let ops = sync_ops(&s.project.schema, &prepared, &cmp, &c).unwrap();
        s.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
        let b = base_after_sync(Some(start), &prepared, &cmp, &c);
        assert_eq!(compare(&s.project.schema, &sch(db), Some(&b), &o).changes, [], "{id} {rename}");
        assert_eq!(compare(&s.project.schema, &sch(db), None, &o).changes, [], "{id} {rename}");
        assert_eq!((&b.project.tables, &b.db.tables), (&prepared.tables, &prepared.tables), "{id} {rename}");
        assert!(s.issues().iter().all(|i| i.code != "missing-reference"), "{id} {rename}");
    }
}

#[test]
fn a_renamed_table_is_imported_with_what_it_has_new() {
    const P: &str = "CREATE TABLE s.r (id bigint, CONSTRAINT r_pk PRIMARY KEY (id));\n-- @note mine\nCREATE TABLE s.t (id bigint, a text);";
    let db = "CREATE TABLE s.r (id bigint, CONSTRAINT r_pk PRIMARY KEY (id));
        CREATE TABLE s.u (id bigint, a text, CONSTRAINT u_ok CHECK (id > 0), CONSTRAINT u_fk FOREIGN KEY (id) REFERENCES s.r (id)); CREATE INDEX i ON s.u (a);";
    let d = ds("");
    let o = opts(&d);
    for split in [false, true] {
        let (_dir, mut s) = session(P);
        let start = base(P, P, &o);
        let prepared = prepare_db(&sch(db), &o);
        let cmp = compare(&s.project.schema, &sch(db), Some(&start), &o);
        let all: Vec<&str> = cmp.changes.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(all, ["constraint:s.u:u_ok", "fk:s.u:u_fk", "index:s.u:i", "table:s.u"]);
        let c = SyncChoice { split: if split { vec!["table:s.u".into()] } else { vec![] }, ..choice(&all) };
        let ops = sync_ops(&s.project.schema, &prepared, &cmp, &c).unwrap();
        s.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
        assert_eq!(s.project.schema.tables[&q("s", "u")].annotations.len(), if split { 0 } else { 2 });
        let b = base_after_sync(Some(start), &prepared, &cmp, &c);
        for b in [Some(&b), None] {
            assert_eq!(compare(&s.project.schema, &sch(db), b, &o).changes, [], "{split}");
        }
    }
}

#[test]
fn sync_of_a_renamed_table_in_a_schema_with_a_dot() {
    let out = sync("CREATE TABLE \"a.b\".c (id int, x text);", "CREATE TABLE \"a.b\".d (id int, x text);", None, &choice(&["table:a.b.d"])).unwrap();
    assert_eq!(out.tables.keys().collect::<Vec<_>>(), [&q("a.b", "d")]);
}

#[test]
fn sync_declared_rename_imports_part_of_renamed_table() {
    // @prior table: the Project already has the new name; a database column change is imported on it.
    let p = "-- @prior old_t\nCREATE TABLE s.new_t (id bigint);";
    let db = "CREATE TABLE s.old_t (id bigint, y date);";
    let out = sync(p, db, Some((p, "CREATE TABLE s.old_t (id bigint);")), &choice(&["column:s.new_t.y"])).unwrap();
    assert_eq!(out.tables[&q("s", "new_t")].columns.len(), 2);
    // The baseline follows: the column is imported into it, so it is no longer a database change.
    let d = ds("");
    let o = opts(&d);
    let (pp, dbs) = (sch(p), sch(db));
    let start = base("CREATE TABLE s.old_t (id bigint);", "CREATE TABLE s.old_t (id bigint);", &o);
    let cmp = compare(&pp, &dbs, Some(&start), &o);
    let b = base_after_sync(Some(start), &prepare_db(&dbs, &o), &cmp, &choice(&["column:s.new_t.y"]));
    let c = compare(&pp, &dbs, Some(&b), &o);
    assert!(c.changes.iter().all(|c| c.id != "column:s.new_t.y" || c.side != Side::Db), "{:?}", ids(&c));
}

#[test]
fn get_and_set_part_for_every_part() {
    let s = sch("CREATE TABLE s.t (id bigint NOT NULL, a int, CONSTRAINT pk PRIMARY KEY (id), CONSTRAINT ck CHECK (a > 0));\nALTER TABLE s.t ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES s.t (id);\nCREATE INDEX i ON s.t (a);\nCOMMENT ON TABLE s.t IS 'c';\nALTER TABLE s.t OWNER TO o;\nGRANT SELECT ON s.t TO a;\nCREATE VIEW s.v AS SELECT 1 AS x;");
    let k = |p| ItemKey::new(q("s", "t"), p);
    let parts = [
        Part::Table,
        Part::Column { name: "a".into() },
        Part::Constraint { name: "ck".into() },
        Part::ForeignKey { name: "f".into() },
        Part::Index { name: "i".into() },
        Part::Props,
    ];
    for p in parts {
        let key = k(p);
        let v = get_part(&s, &key).unwrap_or_else(|| panic!("{key:?}"));
        let mut c = s.clone();
        set_part(&mut c, &key, None);
        assert_ne!(c, s, "{key:?} removed");
        assert!(get_part(&c, &key).is_none() || matches!(key.part, Part::Props), "{key:?}");
        set_part(&mut c, &key, Some(v));
        if key.part != Part::Table {
            assert_eq!(c.tables[&q("s", "t")].columns.len(), 2);
        }
    }
    // Round trip for every part but Table (which replaces the whole table) restores the schema.
    let mut c = s.clone();
    for p in [Part::Column { name: "a".into() }, Part::Constraint { name: "ck".into() }, Part::ForeignKey { name: "f".into() }, Part::Index { name: "i".into() }] {
        let key = k(p);
        let v = get_part(&c, &key);
        set_part(&mut c, &key, None);
        set_part(&mut c, &key, v);
    }
    assert_eq!(c.tables[&q("s", "t")].constraints.len(), 2);
    assert_eq!(c.tables[&q("s", "t")].indexes.len(), 1);
    // Props.
    assert_eq!(get_part(&s, &k(Part::Props)), Some(PartValue::Props { native_options: vec![], comment: Some("c".into()), owner: Some("o".into()) }));
    let mut c = s.clone();
    set_part(&mut c, &k(Part::Props), Some(PartValue::Props { native_options: vec![], comment: None, owner: Some("z".into()) }));
    assert_eq!((c.tables[&q("s", "t")].comment.clone(), c.tables[&q("s", "t")].owner.clone()), (None, Some("z".into())));
    set_part(&mut c, &k(Part::Props), None);
    assert_eq!(c.tables[&q("s", "t")].owner, None);
    // Opaque groups.
    let gk = k(Part::Grants);
    let Some(PartValue::Opaque(g)) = get_part(&s, &gk) else { panic!() };
    assert_eq!(g.len(), 1);
    let vk = ItemKey::new(q("s", "v"), Part::Object { object: "view".into() });
    let mut c = s.clone();
    set_part(&mut c, &gk, None);
    set_part(&mut c, &vk, None);
    assert!(c.opaque.is_empty());
    set_part(&mut c, &gk, Some(PartValue::Opaque(g)));
    assert_eq!(c.opaque.len(), 1);
    assert!(get_part(&s, &ItemKey::new(q("s", "zz"), Part::Grants)).is_none());
    // Missing table; a part of a missing table creates it empty; wrong value kinds are no-ops.
    assert!(get_part(&s, &ItemKey::new(q("s", "nope"), Part::Props)).is_none());
    let mut c = Schema::default();
    let col = Column { not_null_name: None, native_options: vec![], name: "x".into(), data_type: "int".into(), not_null: false, default: None, identity: None, generated: None, collation: None, comment: None, annotations: vec![] };
    set_part(&mut c, &ItemKey::new(q("s", "n"), Part::Column { name: "x".into() }), Some(PartValue::Column(col)));
    assert_eq!(c.tables[&q("s", "n")].columns.len(), 1);
    set_part(&mut c, &ItemKey::new(q("s", "n"), Part::Index { name: "zz".into() }), None);
    set_part(&mut c, &ItemKey::new(q("s", "n"), Part::Table), None);
    assert!(c.tables.is_empty());
    set_part(&mut c, &ItemKey::new(q("s", "n"), Part::Constraint { name: "c".into() }), Some(PartValue::Props { native_options: vec![], comment: None, owner: None }));
    assert!(c.tables[&q("s", "n")].constraints.is_empty());
}

// ---------------------------------------------------------------- baseline updates

fn changes<'a>(c: &'a Comparison, ids: &[&str]) -> Vec<&'a Change> {
    ids.iter().map(|i| get(c, i)).collect()
}

#[test]
fn base_after_sync_rules() {
    let d = ds("");
    let o = opts(&d);
    let p = "CREATE TABLE s.t (id bigint, a text);\nCREATE TABLE s.k (id bigint, a text);";
    let db = "CREATE TABLE s.t (id bigint, a int);\nCREATE TABLE s.k (id bigint, a date);";
    let dbp = prepare_db(&sch(db), &o);
    // First time: the baseline is the database on both sides; imported items are the same anyway.
    let cmp = compare(&sch(p), &sch(db), None, &o);
    let b = base_after_sync(None, &dbp, &cmp, &choice(&["column:s.t.a"]));
    assert_eq!(b.project, dbp);
    assert_eq!(b.db, dbp);
    // Later: imported items take the database version on both sides; keep_project only the db side.
    let start = base(p, p, &o);
    let cmp = compare(&sch(p), &sch(db), Some(&start), &o);
    assert_eq!(side(&cmp, "column:s.t.a"), Side::Db);
    let mut ch = choice(&["column:s.t.a"]);
    ch.keep_project = vec!["column:s.k.a".into()];
    let b = base_after_sync(Some(start.clone()), &dbp, &cmp, &ch);
    let col = |s: &Schema, t: &str| s.tables[&q("s", t)].columns[1].data_type.clone();
    assert_eq!((col(&b.project, "t"), col(&b.db, "t")), ("integer".into(), "integer".into()));
    assert_eq!((col(&b.project, "k"), col(&b.db, "k")), ("text".into(), "date".into()));
}

#[test]
fn base_after_sync_and_apply_rename_remove_old_keys() {
    let d = ds("");
    let o = opts(&d);
    let p = "CREATE TABLE s.a (id bigint, x text NOT NULL);";
    let db = "CREATE TABLE s.b (id bigint, x text NOT NULL);";
    let dbp = prepare_db(&sch(db), &o);
    let start = base(p, p, &o);
    let cmp = compare(&sch(p), &sch(db), Some(&start), &o);
    assert!(get(&cmp, "table:s.b").rename.is_some());
    let b = base_after_sync(Some(start.clone()), &dbp, &cmp, &choice(&["table:s.b"]));
    assert!(!b.project.tables.contains_key(&q("s", "a")) && !b.db.tables.contains_key(&q("s", "a")));
    assert!(b.project.tables.contains_key(&q("s", "b")) && b.db.tables.contains_key(&q("s", "b")));
    // keep_project of a renamed item drops the old key on the database side only.
    let ch = SyncChoice { keep_project: vec!["table:s.b".into()], ..Default::default() };
    let b = base_after_sync(Some(start.clone()), &dbp, &cmp, &ch);
    assert!(b.project.tables.contains_key(&q("s", "a")) && !b.db.tables.contains_key(&q("s", "a")) && b.db.tables.contains_key(&q("s", "b")));

    // Applica of a declared rename: old key removed, both sides take the new key.
    let pp = "-- @prior a\nCREATE TABLE s.b (id bigint, x text NOT NULL);";
    let pd = "CREATE TABLE s.a (id bigint, x text NOT NULL);";
    let start = base(pp, pd, &o);
    let cmp = compare(&sch(pp), &sch(pd), Some(&base(pd, pd, &o)), &o);
    let after = prepare_db(&sch("CREATE TABLE s.b (id bigint, x text NOT NULL);"), &o);
    let applied = changes(&cmp, &["table:s.b"]);
    let b = base_after_apply(Some(start), &sch(pp), &after, &cmp, &applied);
    assert!(!b.project.tables.contains_key(&q("s", "a")) && !b.db.tables.contains_key(&q("s", "a")));
    assert!(b.project.tables.contains_key(&q("s", "b")) && b.db.tables.contains_key(&q("s", "b")));
    // Column rename.
    let pp = "CREATE TABLE s.t (id bigint,\n  -- @prior x\n  y text);";
    let pd = "CREATE TABLE s.t (id bigint, x text);";
    let cmp = compare(&sch(pp), &sch(pd), None, &o);
    let after = prepare_db(&sch("CREATE TABLE s.t (id bigint, y text);"), &o);
    let b = base_after_apply(None, &sch(pp), &after, &cmp, &changes(&cmp, &["column:s.t.y"]));
    assert_eq!(b.project, after, "no annotations in the baseline");
    assert_eq!(b.db, after);
    // GRANTs of the Project enter the baseline in canonical form (one per role).
    let mut og = opts(&d);
    og.manage_grants = true;
    let pg = "CREATE TABLE s.t (id bigint);\nGRANT SELECT, INSERT ON s.t TO a, b;";
    let cmp_g = compare(&sch(pg), &sch("CREATE TABLE s.t (id bigint);\nGRANT SELECT ON s.t TO a;"), None, &og);
    let b = base_after_apply(None, &sch(pg), &prepare_db(&sch(pg), &og), &cmp_g, &changes(&cmp_g, &["grants:s.t"]));
    let b = base_after_apply(Some(b), &sch(pg), &prepare_db(&sch(pg), &og), &cmp_g, &changes(&cmp_g, &["grants:s.t"]));
    assert!(compare(&sch(pg), &sch(pg), Some(&b), &og).changes.is_empty());
    let start = base(pd, pd, &o);
    let b = base_after_apply(Some(start), &sch(pp), &after, &cmp, &changes(&cmp, &["column:s.t.y"]));
    assert_eq!(b.db.tables[&q("s", "t")].columns[1].name, "y");
    assert_eq!(b.project.tables[&q("s", "t")].columns.len(), 2);
}

// ---------------------------------------------------------------- baseline on disk

#[test]
fn baseline_round_trip_list_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let d = ds("");
    let o = opts(&d);
    assert!(baseline::load(root, "d1").unwrap().is_none());
    assert!(baseline::list(root).is_empty());
    let mut o = o;
    o.manage_grants = true;
    let o = o;
    let b = base("CREATE TABLE s.t (id bigint NOT NULL, a text);\nCREATE VIEW s.v AS SELECT 1 AS x;\nGRANT SELECT ON s.t TO a, PUBLIC;", "CREATE TABLE s.t (id bigint NOT NULL, a text);\nCREATE VIEW s.v AS SELECT 2 AS x;", &o);
    let meta = Meta { synced_at: "2026-01-01T00:00:00Z".into(), server_version: "18".into(), source: Some(Source::of(&d)) };
    baseline::save(root, "d1", &b, &meta).unwrap();
    assert_eq!(fs::read_to_string(root.join(".open-schema/.gitignore")).unwrap(), "*\n");
    let (back, m) = baseline::load(root, "d1").unwrap().unwrap();
    // The files remember where objects were read from; the content is the same.
    assert_eq!((prepare_project(&back.project, &o), prepare_project(&back.db, &o), m), (b.project.clone(), b.db.clone(), meta.clone()));
    // Saving again replaces it; the .gitignore is left alone.
    let b2 = Baseline { project: Schema::default(), db: b.db.clone() };
    baseline::save(root, "d1", &b2, &Meta { synced_at: "later".into(), ..meta.clone() }).unwrap();
    let (back, m) = baseline::load(root, "d1").unwrap().unwrap();
    assert!(back.project.tables.is_empty() && !back.db.tables.is_empty() && m.synced_at == "later");
    baseline::save(root, "other", &b, &meta).unwrap();
    // A stray folder with an invalid id is not listed.
    fs::create_dir_all(root.join(".open-schema/baseline/Bad.Id")).unwrap();
    let l = baseline::list(root);
    assert_eq!(l.keys().collect::<Vec<_>>(), ["d1", "other"]);
    // Invalid ids are rejected everywhere.
    for id in ["", "../x", "A", "a/b", ".hidden"] {
        assert!(baseline::dir(root, id).is_err(), "{id}");
        assert!(baseline::load(root, id).is_err());
        assert!(baseline::save(root, id, &b, &meta).is_err());
    }
    // Corrupt pieces read as "no baseline".
    fs::write(root.join(".open-schema/baseline/d1/meta.yaml"), "{{{").unwrap();
    assert!(baseline::load(root, "d1").unwrap().is_none());
    baseline::save(root, "d1", &b, &meta).unwrap();
    fs::write(root.join(".open-schema/baseline/d1/db/schema/broken.sql"), "CREATE TABLE (").unwrap();
    assert!(baseline::load(root, "d1").unwrap().is_none());
    baseline::save(root, "d1", &b, &meta).unwrap();
    fs::remove_dir_all(root.join(".open-schema/baseline/d1/project")).unwrap();
    assert!(baseline::load(root, "d1").unwrap().is_none());
    assert!(!baseline::list(root).contains_key("d1"));
}

#[test]
fn baseline_belongs_to_one_database() {
    let d = ds("");
    let meta = Meta { source: Some(Source::of(&d)), ..Default::default() };
    assert!(meta.is_of(&d));
    // Who connects and what is compared do not change the database.
    assert!(meta.is_of(&Datasource { id: "other".into(), user: "x".into(), host: d.host.to_uppercase(), read_only: true, ..d.clone() }));
    let ssh = |host: &str, port| Some(SshTunnel { host: host.into(), user: None, port });
    for other in [
        Datasource { host: "elsewhere".into(), ..d.clone() },
        Datasource { port: d.port + 1, ..d.clone() },
        Datasource { database: "other".into(), ..d.clone() },
        Datasource { ssh: ssh("bastion", None), ..d.clone() },
    ] {
        assert!(!meta.is_of(&other), "{other:?}");
    }
    let tunnel = Meta { source: Some(Source::of(&Datasource { ssh: ssh("bastion", None), ..d.clone() })), ..Default::default() };
    assert!(tunnel.is_of(&Datasource { ssh: ssh("bastion", Some(22)), ..d.clone() }));
    assert!(!tunnel.is_of(&Datasource { ssh: ssh("bastion2", None), ..d.clone() }));
    // Written before the database was stored: readable, but of no known database.
    let old: Meta = serde_norway::from_str("synced_at: x\nserver_version: '18'\n").unwrap();
    assert!(old.source.is_none() && !old.is_of(&d));
}

#[test]
fn baseline_and_ignored_items_follow_the_datasource() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Nothing stored yet: nothing to do.
    baseline::remove(root, "a").unwrap();
    baseline::rename(root, "a", "b").unwrap();
    remove_ignore(root, "a").unwrap();
    rename_ignore(root, "a", "b").unwrap();

    let b = Baseline { project: Schema::default(), db: Schema::default() };
    let meta = |v: &str| Meta { synced_at: v.into(), ..Default::default() };
    baseline::save(root, "a", &b, &meta("a")).unwrap();
    baseline::save(root, "b", &b, &meta("left behind")).unwrap();
    add_ignore(root, "a", &["public.x".into()]).unwrap();
    add_ignore(root, "b", &["left.behind".into()]).unwrap();
    baseline::rename(root, "a", "b").unwrap();
    rename_ignore(root, "a", "b").unwrap();
    assert!(baseline::load(root, "a").unwrap().is_none() && load_ignore(root, "a").unwrap().is_empty());
    assert_eq!(baseline::load(root, "b").unwrap().unwrap().1, meta("a"));
    assert_eq!(load_ignore(root, "b").unwrap(), ["public.x"]);

    baseline::remove(root, "b").unwrap();
    remove_ignore(root, "b").unwrap();
    assert!(baseline::list(root).is_empty() && load_ignore(root, "b").unwrap().is_empty());
    for id in ["", "../x"] {
        assert!(baseline::remove(root, id).is_err() && baseline::rename(root, "a", id).is_err());
        assert!(remove_ignore(root, id).is_err() && rename_ignore(root, "a", id).is_err());
    }
    // What cannot be deleted or moved is an error, not a silent leftover.
    fs::create_dir_all(root.join(".open-schema/ignore/c.yaml")).unwrap();
    assert!(remove_ignore(root, "c").is_err());
}

// ---------------------------------------------------------------- property tests

const NAMES: &[&str] = &["id", "name", "Price", "a b", "x\"y", "tot_2"];
const TYPES: &[&str] = &["bigint", "integer", "text", "varchar(35)", "numeric(10,2)", "timestamptz", "boolean"];

fn table_sql(i: usize, cols: &[(usize, usize, bool)], idx: bool, owner: bool) -> String {
    let mut seen = BTreeSet::new();
    let cols: Vec<_> = cols.iter().filter(|(n, ..)| seen.insert(*n)).collect();
    let body: Vec<String> = cols.iter().map(|(n, t, nn)| format!("\"{}\" {}{}", NAMES[*n].replace('"', "\"\""), TYPES[*t], if *nn { " NOT NULL" } else { "" })).collect();
    let mut s = format!("CREATE TABLE s.t{i} ({});\n", body.join(", "));
    if idx {
        s.push_str(&format!("CREATE INDEX t{i}_ix ON s.t{i} (\"{}\");\n", NAMES[cols[0].0].replace('"', "\"\"")));
    }
    if owner {
        s.push_str(&format!("ALTER TABLE s.t{i} OWNER TO o{i};\n"));
    }
    s
}

fn schema_strategy() -> impl Strategy<Value = String> {
    let col = (0..NAMES.len(), 0..TYPES.len(), any::<bool>());
    prop::collection::vec((prop::collection::vec(col, 1..5), any::<bool>(), any::<bool>()), 0..4).prop_map(|ts| ts.iter().enumerate().map(|(i, (c, ix, ow))| table_sql(i, c, *ix, *ow)).collect())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(150))]

    #[test]
    fn compare_with_itself_is_empty(x in schema_strategy()) {
        let d = ds("");
        let o = opts(&d);
        let c = run(&x, &x, None, &o);
        prop_assert!(c.changes.is_empty(), "{:?}", ids(&c));
        let c = run(&x, &x, Some((&x, &x)), &o);
        prop_assert!(c.changes.is_empty(), "{:?}", ids(&c));
    }

    #[test]
    fn ids_are_unique(a in schema_strategy(), b in schema_strategy()) {
        let d = ds("");
        let o = opts(&d);
        for base in [None, Some((a.as_str(), b.as_str())), Some((b.as_str(), a.as_str()))] {
            let c = run(&a, &b, base, &o);
            let set: BTreeSet<&str> = ids(&c).into_iter().collect();
            prop_assert_eq!(set.len(), c.changes.len(), "{:?}", ids(&c));
        }
    }
}

#[test]
fn implicit_not_null_is_not_a_difference() {
    let ds = ds("");
    let c = run("CREATE TABLE public.t (id bigint GENERATED BY DEFAULT AS IDENTITY, k integer, CONSTRAINT t_pkey PRIMARY KEY (k));", "CREATE TABLE public.t (id bigint GENERATED BY DEFAULT AS IDENTITY NOT NULL, k integer NOT NULL, CONSTRAINT t_pkey PRIMARY KEY (k));", None, &opts(&ds));
    assert!(c.changes.is_empty(), "{:?}", c.changes);
}

// ---------------------------------------------------------------- adversarial review regressions

#[test]
fn filters_hide_project_objects_too() {
    let d = ds("  exclude: ['public.legacy_*']\n");
    let c = run("CREATE TABLE public.legacy_x (id int);\nCREATE TABLE public.t (id int);", "CREATE TABLE public.t (id int);", None, &opts(&d));
    assert!(c.changes.is_empty(), "{:?}", c.changes);
}

#[test]
fn picked_schemas_limit_both_sides_and_the_baseline() {
    let (p, db) = ("CREATE SCHEMA a;\nCREATE TABLE a.t (id int);\nCREATE SCHEMA b;\nCREATE TABLE b.t (id int);", "CREATE SCHEMA a;\nCREATE TABLE a.t (id int, n int);\nCREATE SCHEMA b;\nCREATE TABLE b.t (id int, m int);\nCREATE SCHEMA c;");
    let all = ds("");
    let mut only_a = all.clone();
    only_a.scope = vec!["a".into()];
    let (oa, oall) = (opts(&only_a), opts(&all));
    // Only schema `a`: nothing of `b` or `c` (tables, schema statements) shows up on either side.
    let cmp = run(p, db, None, &oa);
    assert!(!cmp.changes.is_empty() && cmp.changes.iter().all(|c| c.key.name.schema == "a"), "{:?}", ids(&cmp));
    // Sync of `a` writes the baseline; the next read of everything still offers `b` and `c`, and `a` is clean.
    let b = base_after_sync(None, &prepare_db(&sch(db), &oa), &cmp, &SyncChoice { import: cmp.changes.iter().map(|c| c.id.clone()).collect(), ..Default::default() });
    let imported = p.replace("a.t (id int)", "a.t (id int, n int)");
    let rest = compare(&sch(&imported), &sch(db), Some(&b), &oall);
    assert!(!rest.changes.is_empty() && rest.changes.iter().all(|c| c.key.name.schema != "a"), "{:?}", ids(&rest));
    // And the baseline of other schemas does not leak into a scoped compare.
    let again = compare(&sch(&imported), &sch(db), Some(&b), &oa);
    assert!(again.changes.is_empty(), "{:?}", ids(&again));
}

#[test]
fn a_table_kept_as_text_never_shares_an_id_with_a_modeled_one() {
    // Modeled in the Project, partitioned (kept as text) in the database: two changes, two ids.
    let d = ds("");
    let o = opts(&d);
    let cmp = run("CREATE TABLE s.p (id int);", "CREATE TABLE s.p (id int) PARTITION BY LIST (id);", Some(("", "")), &o);
    let all = ids(&cmp);
    let unique: BTreeSet<&str> = all.iter().copied().collect();
    assert_eq!(unique.len(), all.len(), "{all:?}");
    assert!(all.contains(&"table:s.p") && all.contains(&"table-text:s.p"), "{all:?}");
    // Syncing the database one must not drag in the Project's change.
    let db = prepare_db(&sch("CREATE TABLE s.p (id int) PARTITION BY LIST (id);"), &o);
    sync_ops(&sch("CREATE TABLE s.p (id int);"), &db, &cmp, &SyncChoice { import: vec!["table-text:s.p".into()], ..Default::default() }).unwrap();
}

#[test]
fn first_baseline_keeps_database_only_objects_importable() {
    let d = ds("");
    let o = opts(&d);
    let (p, db) = ("CREATE TABLE s.t (id int);", "CREATE TABLE s.t (id int);\nCREATE TABLE s.extra (id int);\nCREATE INDEX extra_i ON s.t (id);");
    let cmp = run(p, db, None, &o);
    // A first Sync that imports nothing: the database-only objects stay offered by Sync, not as drops.
    let b = base_after_sync(None, &prepare_db(&sch(db), &o), &cmp, &SyncChoice::default());
    let again = compare(&sch(p), &sch(db), Some(&b), &o);
    assert!(!again.changes.is_empty() && again.changes.iter().all(|c| c.side == Side::Db), "{:?}", again.changes);
    // Same after a first Applica of something else.
    let b = base_after_apply(None, &sch(p), &prepare_db(&sch(db), &o), &cmp, &[]);
    assert!(compare(&sch(p), &sch(db), Some(&b), &o).changes.iter().all(|c| c.side == Side::Db));
}

#[test]
fn applied_rename_does_not_hide_other_parts() {
    let d = ds("");
    let o = opts(&d);
    let pp = "-- @prior a\nCREATE TABLE s.b (id bigint, note text);";
    let pd = "CREATE TABLE s.a (id bigint);";
    let start = base(pd, pd, &o);
    let cmp = compare(&sch(pp), &sch(pd), Some(&start), &o);
    let after = prepare_db(&sch("CREATE TABLE s.b (id bigint);"), &o);
    let b = base_after_apply(Some(start), &sch(pp), &after, &cmp, &changes(&cmp, &["table:s.b"]));
    let next = compare(&sch(pp), &sch("CREATE TABLE s.b (id bigint);"), Some(&b), &o);
    assert_eq!(next.changes.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["column:s.b.note"]);
}

#[test]
fn sync_of_grants_keeps_the_ones_not_managed() {
    let p = Project::create(tempfile::tempdir().unwrap().keep(), "t").unwrap();
    let mut s = Session::new(p);
    let sql = "CREATE TABLE public.t (id int);";
    s.apply(vec![Op::Model(open_schema_core::ops::ModelOp::CreateTable { table: sch(sql).tables[&q("public", "t")].clone() })], None).unwrap();
    let mut st = s.state();
    st.opaque.push(Opaque { kind: "grant".into(), name: Some(q("public", "t")), sql: "GRANT SELECT (id) ON public.t TO a".into(), annotations: vec![], source: None });
    st.opaque.push(Opaque { kind: "grant".into(), name: Some(q("public", "t")), sql: "GRANT INSERT ON public.t TO b".into(), annotations: vec![], source: None });
    s.project.schema.opaque = st.opaque;
    s.apply(vec![Op::Model(open_schema_core::ops::ModelOp::ReplaceObjects { kind: "grant".into(), name: q("public", "t"), sql: "GRANT SELECT ON TABLE public.t TO b;".into() })], None).unwrap();
    let left: Vec<&str> = s.project.schema.opaque.iter().filter(|o| o.kind == "grant").map(|o| o.sql.as_str()).collect();
    assert!(left.contains(&"GRANT SELECT (id) ON public.t TO a") && left.contains(&"GRANT SELECT ON TABLE public.t TO b") && !left.contains(&"GRANT INSERT ON public.t TO b"), "{left:?}");
}

#[test]
fn sync_of_guessed_renames_keeps_annotations_of_every_part() {
    let d = ds("");
    let o = opts(&d);
    let p = "CREATE TABLE s.r (id int, CONSTRAINT r_pkey PRIMARY KEY (id));\n\
             -- @flag red tabella\nCREATE TABLE s.old (\n  id int,\n  -- @note colonna\n  ref int,\n  -- @note vincolo\n  CONSTRAINT old_k UNIQUE (id)\n);\n\
             -- @note fk\nALTER TABLE s.old ADD CONSTRAINT old_f FOREIGN KEY (ref) REFERENCES s.r (id);\n-- @note indice\nCREATE INDEX old_i ON s.old (ref);\n\
             CREATE TABLE s.c (id int, a text);";
    let db = "CREATE TABLE s.r (id int, CONSTRAINT r_pkey PRIMARY KEY (id));\n\
              CREATE TABLE s.new (id int, ref int, CONSTRAINT old_k UNIQUE (id));\nALTER TABLE s.new ADD CONSTRAINT old_f FOREIGN KEY (ref) REFERENCES s.r (id);\nCREATE INDEX old_i ON s.new (ref);\n\
              CREATE TABLE s.c (id int, b text);";
    let cmp = run(p, db, None, &o);
    let ids: Vec<&str> = cmp.changes.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["column:s.c.b", "table:s.new"]);
    let all: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    let ops = sync_ops(&sch(p), &prepare_db(&sch(db), &o), &cmp, &SyncChoice { import: all, ..Default::default() }).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Project::create(dir.path(), "t").unwrap());
    s.apply(vec![Op::Model(open_schema_core::ops::ModelOp::AddObjects { sql: String::new() })], None).ok();
    for t in sch(p).tables.into_values() {
        s.apply(vec![Op::Model(open_schema_core::ops::ModelOp::CreateTable { table: t })], None).unwrap();
    }
    s.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    let t = &s.project.schema.tables[&q("s", "new")];
    let has = |anns: &[Annotation], v: &str| anns.iter().any(|a| a.raw.contains(v));
    assert!(has(&t.annotations, "@prior old") && has(&t.annotations, "@flag red"));
    assert!(has(&t.columns[1].annotations, "colonna") && has(&t.constraints[0].annotations, "vincolo"));
    assert!(has(&t.foreign_keys[0].annotations, "fk") && has(&t.indexes[0].annotations, "indice"));
    let c = &s.project.schema.tables[&q("s", "c")];
    assert_eq!(c.columns[1].name, "b");
    assert!(has(&c.columns[1].annotations, "@prior a"));
}

// ---------------------------------------------------------------- mutation survivors

#[test]
fn prepared_objects_carry_no_annotations_or_origin() {
    let d = ds("");
    let mut s = sch("-- @flag red\nCREATE VIEW public.v AS SELECT 1 AS x;");
    s.opaque[0].source = Some("schema/public/views/v.sql".into());
    let p = prepare_project(&s, &opts(&d));
    assert!(p.opaque[0].annotations.is_empty() && p.opaque[0].source.is_none());
}

#[test]
fn or_replace_is_the_same_object_and_column_comments_count() {
    let d = ds("");
    let o = opts(&d);
    let f = "CREATE FUNCTION public.f() RETURNS int LANGUAGE sql AS 'select 1';";
    let fr = "CREATE OR REPLACE FUNCTION public.f() RETURNS int LANGUAGE sql AS 'select 1';";
    assert!(run(f, fr, None, &o).changes.is_empty());
    assert!(run("CREATE VIEW public.v AS SELECT 1 AS x;", "CREATE OR REPLACE VIEW public.v AS SELECT 1 AS x;", None, &o).changes.is_empty());
    let c = run("CREATE TABLE s.t (a int);\nCOMMENT ON COLUMN s.t.a IS 'uno';", "CREATE TABLE s.t (a int);\nCOMMENT ON COLUMN s.t.a IS 'due';", None, &o);
    assert_eq!(c.changes.len(), 1);
    assert!(c.changes[0].project.as_deref().unwrap().contains("'uno'"));
}

#[test]
fn declared_column_rename_carries_keys_indexes_and_foreign_keys() {
    let d = ds("");
    let o = opts(&d);
    let p = "CREATE TABLE s.t (\n  id int,\n  -- @prior old\n  new int,\n  other int,\n  CONSTRAINT t_k UNIQUE (new),\n  CONSTRAINT t_c CHECK (new > 0)\n);\nCREATE INDEX t_i ON s.t (new);\n\
             ALTER TABLE s.t ADD CONSTRAINT t_f FOREIGN KEY (new) REFERENCES s.t (new);\nCREATE TABLE s.u (r int);\nALTER TABLE s.u ADD CONSTRAINT u_f FOREIGN KEY (r) REFERENCES s.t (new);";
    let db = "CREATE TABLE s.t (\n  id int,\n  old int,\n  other int,\n  CONSTRAINT t_k UNIQUE (old),\n  CONSTRAINT t_c CHECK (old > 0)\n);\nCREATE INDEX t_i ON s.t (old);\n\
              ALTER TABLE s.t ADD CONSTRAINT t_f FOREIGN KEY (old) REFERENCES s.t (old);\nCREATE TABLE s.u (r int);\nALTER TABLE s.u ADD CONSTRAINT u_f FOREIGN KEY (r) REFERENCES s.t (old);";
    let c = run(p, db, None, &o);
    assert_eq!(c.changes.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["column:s.t.new"], "{:?}", c.changes);
    let ch = &c.changes[0];
    assert!(ch.project.as_deref().unwrap().starts_with("new int") && ch.db.as_deref().unwrap().starts_with("old int"));
    assert_eq!(ch.rename.as_ref().unwrap().from, "old");
}

#[test]
fn declared_column_rename_needs_old_in_db_and_not_in_project() {
    let d = ds("");
    let o = opts(&d);
    // The database does not have the old name: an added column, no rename.
    let c = run("CREATE TABLE s.t (id int,\n  -- @prior gone\n  new int);", "CREATE TABLE s.t (id int);", None, &o);
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{:?}", c.changes);
    // The Project still has the old name too: not a rename.
    let c = run("CREATE TABLE s.t (id int, old int,\n  -- @prior old\n  new int);", "CREATE TABLE s.t (id int, old int);", None, &o);
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{:?}", c.changes);
}

#[test]
fn guessed_renames_need_a_new_name_absent_from_the_project() {
    let d = ds("");
    let o = opts(&d);
    // `old` is gone from the database, but `common` (same shape) exists on both sides: not a rename.
    let c = run("CREATE TABLE s.old (id int);\nCREATE TABLE s.common (id int);", "CREATE TABLE s.common (id int);", None, &o);
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{:?}", c.changes);
    // With a baseline: a column gone from the database since then and a new one with the same type.
    let (bp, bd) = ("CREATE TABLE s.t (id int, a text);", "CREATE TABLE s.t (id int, a text);");
    let c = run("CREATE TABLE s.t (id int, a text);", "CREATE TABLE s.t (id int, b text);", Some((bp, bd)), &o);
    let r = c.changes.iter().find(|c| c.id == "column:s.t.b").unwrap();
    assert_eq!((r.side, r.rename.as_ref().map(|r| (r.from.as_str(), r.proposed))), (Side::Db, Some(("a", true))));
    // A column the baseline already had on the database side is not new: no guess.
    let c = run("CREATE TABLE s.t (id int, a text);", "CREATE TABLE s.t (id int, b text);", Some(("CREATE TABLE s.t (id int, a text);", "CREATE TABLE s.t (id int, a text, b text);")), &o);
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{:?}", c.changes);
}

#[test]
fn ignore_owner_ignores_owners_of_objects_too() {
    let d = ds("  ignore_owner: true\n");
    let c = run("CREATE VIEW public.v AS SELECT 1 AS x;\nALTER TABLE public.v OWNER TO a;", "CREATE VIEW public.v AS SELECT 1 AS x;\nALTER TABLE public.v OWNER TO b;", None, &opts(&d));
    assert!(c.changes.is_empty(), "{:?}", c.changes);
    let d = ds("");
    let c = run("CREATE VIEW public.v AS SELECT 1 AS x;\nALTER TABLE public.v OWNER TO a;", "CREATE VIEW public.v AS SELECT 1 AS x;\nALTER TABLE public.v OWNER TO b;", None, &opts(&d));
    assert_eq!(c.changes.len(), 1);
}

#[test]
fn imported_parts_keep_the_project_annotations_and_managed_owner() {
    let d = ds("");
    let o = opts(&d);
    let p = "CREATE TABLE s.r (id int, CONSTRAINT r_pkey PRIMARY KEY (id));\n\
             CREATE TABLE s.t (\n  id int,\n  -- @note vincolo\n  CONSTRAINT t_c CHECK (id > 0)\n);\n\
             -- @note fk\nALTER TABLE s.t ADD CONSTRAINT t_f FOREIGN KEY (id) REFERENCES s.r (id);\n-- @note indice\nCREATE INDEX t_i ON s.t (id);\nALTER TABLE s.t OWNER TO a;";
    let db = "CREATE TABLE s.r (id int, CONSTRAINT r_pkey PRIMARY KEY (id));\n\
              CREATE TABLE s.t (\n  id int,\n  CONSTRAINT t_c CHECK (id > 1)\n);\n\
              ALTER TABLE s.t ADD CONSTRAINT t_f FOREIGN KEY (id) REFERENCES s.r (id) ON DELETE CASCADE;\nCREATE INDEX t_i ON s.t (id DESC);\nALTER TABLE s.t OWNER TO b;";
    let cmp = run(p, db, None, &o);
    let all: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    assert_eq!(all, ["constraint:s.t:t_c", "fk:s.t:t_f", "index:s.t:t_i", "props:s.t"]);
    let ops = sync_ops(&sch(p), &prepare_db(&sch(db), &o), &cmp, &SyncChoice { import: all, ..Default::default() }).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Project::create(dir.path(), "t").unwrap());
    for t in sch(p).tables.into_values() {
        s.apply(vec![Op::Model(open_schema_core::ops::ModelOp::CreateTable { table: t })], None).unwrap();
    }
    s.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    let t = &s.project.schema.tables[&q("s", "t")];
    let has = |anns: &[Annotation], v: &str| anns.iter().any(|a| a.raw.contains(v));
    assert!(has(&t.constraints[0].annotations, "vincolo") && has(&t.foreign_keys[0].annotations, "fk") && has(&t.indexes[0].annotations, "indice"));
    assert_eq!(t.owner.as_deref(), Some("b"), "an owner the Project manages takes the database's");
}

#[test]
fn a_table_on_both_sides_is_never_a_rename_source() {
    let d = ds("");
    let c = run("CREATE TABLE s.common (id int);", "CREATE TABLE s.common (id int);\nCREATE TABLE s.new (id int);", None, &opts(&d));
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{:?}", c.changes);
}

#[test]
fn grants_not_understood_lose_annotations_and_origin() {
    let mut o = sch("CREATE TABLE s.t (id int);\n-- @flag red\nGRANT SELECT (id) ON s.t TO a;").opaque.remove(0);
    o.source = Some("x.sql".into());
    let out = grants::normalize_all(&open_schema_core::sql::postgres::Postgres, &[&o], &|r| r.to_string());
    assert!(out[0].annotations.is_empty() && out[0].source.is_none(), "{out:?}");
}

#[test]
fn a_table_the_baseline_had_in_the_database_is_not_new() {
    let d = ds("");
    let o = opts(&d);
    let c = run("CREATE TABLE s.a (id int);", "CREATE TABLE s.b (id int);", Some(("CREATE TABLE s.a (id int);", "CREATE TABLE s.a (id int);\nCREATE TABLE s.b (id int);")), &o);
    assert!(c.changes.iter().all(|c| c.rename.is_none()), "{:?}", c.changes);
}

#[test]
fn a_default_or_a_sequence_written_in_two_ways() {
    let ds = ds("");
    let o = opts(&ds);
    let t = |d: &str| format!("CREATE TABLE s.t (id int, a text DEFAULT {d});");
    let short = |more: &str| format!("{} CREATE SEQUENCE s.q {more} OWNED BY s.t.id;", t("'x'"));
    let full = |d: &str, by: i32, owner: &str| format!("{} CREATE SEQUENCE s.q AS bigint INCREMENT BY {by} MINVALUE 1 MAXVALUE 9223372036854775807 START WITH 1 CACHE 1; ALTER SEQUENCE s.q OWNED BY {owner};", t(d));
    let db = full("'x'::text", 1, "s.t.id");
    assert!(run(&short(""), &db, None, &o).changes.is_empty());
    // Both sides are shown as they are, the owner included.
    let c = run(&short(""), &full("'y'::text", 1, "s.t.a"), None, &o);
    assert_eq!(ids(&c), ["column:s.t.a", "sequence:s.q"]);
    assert!(get(&c, "column:s.t.a").db.as_ref().unwrap().contains("'y'::text"));
    assert!(get(&c, "sequence:s.q").db.as_ref().unwrap().ends_with("ALTER SEQUENCE s.q OWNED BY s.t.a;"));
    // With a baseline, each side against its own.
    let old = short("");
    assert_eq!(side(&run(&short("INCREMENT BY 5"), &db, Some((&old, &db)), &o), "sequence:s.q"), Side::Project);
    assert_eq!(side(&run(&old, &full("'x'::text", 1, "s.t.a"), Some((&old, &db)), &o), "sequence:s.q"), Side::Db);
    // One written before the owner was compared does not have it.
    let without = db.replace("ALTER SEQUENCE s.q OWNED BY s.t.id;", "");
    assert_eq!(side(&run(&short("INCREMENT BY 5"), &db, Some((&old, &without)), &o), "sequence:s.q"), Side::Project);
}

#[test]
fn which_defaults_say_the_same() {
    let ds = ds("");
    let o = opts(&ds);
    let same = |ty: &str, a: &str, b: &str| {
        let t = |d: &str| format!("CREATE TABLE s.t (a {ty}{});", if d.is_empty() { String::new() } else { format!(" DEFAULT {d}") });
        run(&t(a), &t(b), None, &o).changes.is_empty()
    };
    for (ty, a, b) in [
        ("s.m", "'c'", "'c'::s.m"),
        ("public.m[]", "'{c}'", "'{c}'::public.m[]"),
        ("varchar(10)", "'it''s'", "'it''s'::character varying"),
        ("timestamptz", "'infinity'", "'infinity'::timestamp with time zone"),
        ("int", "-1", "'-1'::integer"),
        ("int", "'1'", "1"),
        ("numeric(5,2)", "-1.5", "'-1.5'::numeric"),
        ("varchar(10)", "NULL", ""),
        ("varchar(10)", "NULL::character varying", ""),
    ] {
        assert!(same(ty, a, b), "{ty}: {a} and {b}");
    }
    for (ty, a, b) in [
        ("s.m", "'c'", "'d'::s.m"),
        ("s.m", "'c'", "'c'::other.m"),
        ("varchar(10)", "'abcdef'", "'abcdef'::varchar(3)"),
        ("text", "'1'", "1"),
        ("int", "'x'", "'1'::integer"),
        ("float8", "0.1", "'0.1'::real"),
        ("text", "lower('A')", "'a'::text"),
        ("text", "NULL::int::text", ""),
        ("bit(3)", "B'101'", "B'100'"),
    ] {
        assert!(!same(ty, a, b), "{ty}: {a} and {b}");
    }
}

#[test]
fn the_owner_of_a_sequence_stated_in_every_way() {
    let ds = ds("");
    let o = opts(&ds);
    let t = "CREATE TABLE public.t (id int, a int);";
    let left = |p: &str, d: &str| !run(&format!("{t} CREATE SEQUENCE public.q {p};"), &format!("{t} CREATE SEQUENCE public.q; {d}"), None, &o).changes.is_empty();
    let to = |c: &str| format!("ALTER SEQUENCE public.q OWNED BY {c};");
    assert!(!left("OWNED BY t.id", &to("public.t.id")), "`public` is implied");
    assert!(!left("OWNED BY t.id", "ALTER SEQUENCE q OWNED BY t.id;"));
    assert!(!left("OWNED BY NONE", ""));
    assert!(!left("OWNED BY NONE", &format!("{} {}", to("t.id"), to("NONE"))), "the last one counts");
    assert!(left("OWNED BY NONE", &to("t.id")));
    assert!(left("OWNED BY t.a", &to("t.id")));
    assert!(left("OWNED BY t.id", ""));
    assert!(!left("", &to("t.id")), "not stated in the Project");
    // Other statements that say `OWNED BY` in some way are not an owner.
    assert!(left("OWNED BY t.id", "ALTER SEQUENCE public.q CACHE 2 OWNED BY t.id; COMMENT ON TABLE public.t IS 'owned by';"));
}

#[test]
fn the_baseline_learns_the_owner_of_a_sequence() {
    let ds = ds("");
    let o = opts(&ds);
    let t = "CREATE TABLE public.t (id int, a int);";
    let p = |c: &str, by: i32| format!("{t} CREATE SEQUENCE public.q INCREMENT BY {by} OWNED BY public.t.{c};");
    let d = |c: &str| format!("{t} CREATE SEQUENCE public.q; ALTER SEQUENCE public.q OWNED BY public.t.{c};");
    let (old, new) = (p("id", 1), p("a", 1));
    let b = base(&old, &d("id"), &o);
    let cmp = compare(&sch(&new), &sch(&d("id")), Some(&b), &o);
    assert_eq!(side(&cmp, "sequence:public.q"), Side::Project);
    let applied: Vec<&Change> = cmp.changes.iter().collect();
    let b = base_after_apply(Some(b), &prepare_project(&sch(&new), &o), &prepare_db(&sch(&d("a")), &o), &cmp, &applied);
    // The next change is one of the Project only: the database is as the Apply left it.
    let next = compare(&sch(&p("a", 5)), &sch(&d("a")), Some(&b), &o);
    assert_eq!(side(&next, "sequence:public.q"), Side::Project);
}

#[test]
fn a_view_without_a_baseline_may_be_the_same() {
    let d = ds("");
    let o = opts(&d);
    let t = "CREATE TABLE s.t (id int);\n";
    let (p, db) = (format!("{t}CREATE VIEW s.v AS SELECT id FROM s.t WHERE id IN (1, 2);"), format!("{t}CREATE VIEW s.v AS SELECT id FROM s.t WHERE id = ANY (ARRAY[1, 2]);"));
    let cmp = run(&p, &db, None, &o);
    let v = get(&cmp, "view:s.v");
    assert!(v.maybe_same && v.side == Side::TwoWay);
    // Only the text of a view is written again: a view that is missing on one side, or a table, is not in doubt.
    assert!(!get(&run(&p, t, None, &o), "view:s.v").maybe_same);
    assert!(run("CREATE TABLE s.t (id int);", "CREATE TABLE s.t (id bigint);", None, &o).changes.iter().all(|c| !c.maybe_same));

    // A Sync or an Apply of something else does not settle it: a real difference would be lost.
    for b in [base_after_sync(None, &prepare_db(&sch(&db), &o), &cmp, &SyncChoice::default()), base_after_apply(None, &sch(&p), &prepare_db(&sch(&db), &o), &cmp, &[])] {
        let again = compare(&sch(&p), &sch(&db), Some(&b), &o);
        assert_eq!(again.changes.iter().map(|c| (c.id.as_str(), c.maybe_same, c.side)).collect::<Vec<_>>(), [("view:s.v", true, Side::TwoWay)]);
    }
    // Applying it does: from then on each side is compared with its own text.
    let b = base_after_apply(None, &sch(&p), &prepare_db(&sch(&db), &o), &cmp, &changes(&cmp, &["view:s.v"]));
    assert!(compare(&sch(&p), &sch(&db), Some(&b), &o).changes.is_empty());
    let changed = p.replace("(1, 2)", "(1, 3)");
    let next = compare(&sch(&changed), &sch(&db), Some(&b), &o);
    assert!(get(&next, "view:s.v").side == Side::Project && !get(&next, "view:s.v").maybe_same);
}

#[test]
fn a_table_with_options_follows_the_project() {
    use open_schema_core::compare::{follow_project, PlainTable};
    let normal = "CREATE TABLE s.t (id int);\nCOMMENT ON TABLE s.t IS 'c';";
    let text = "CREATE TABLE s.t (id int) WITH (fillfactor=50);\nCOMMENT ON TABLE s.t IS 'c';";
    let plain = [PlainTable { table: sch(normal).tables.into_values().next().unwrap(), options: vec!["fillfactor=50".into()], attached: None }];
    let follow = |p: &str, base: Option<&Baseline>| {
        let mut db = sch(text);
        let w = follow_project(&sch(p), base, &mut db, &plain);
        (db, w)
    };
    // A normal table in the Project: as without the options, and it is said.
    let (db, w) = follow(normal, None);
    assert_eq!((db.tables.len(), db.opaque.len(), w.len()), (1, 0, 1));
    assert!(w[0].contains("s.t") && w[0].contains("fillfactor=50"), "{w:?}");
    let ds = ds("");
    assert!(compare(&sch(normal), &db, None, &opts(&ds)).changes.is_empty());
    // Kept as text, or only in the database: with the options.
    for p in [text, "", "CREATE TABLE s.other (x text);"] {
        assert_eq!(follow(p, None), (sch(text), vec![]), "{p}");
    }
    // Removed from the Project, or renamed there: still the same table.
    let o = opts(&ds);
    assert_eq!(follow("", Some(&base(normal, normal, &o))).0.tables.len(), 1);
    for p in ["-- @prior t\nCREATE TABLE s.new (id int, n int);", "CREATE TABLE s.new (id int);"] {
        assert_eq!(follow(p, None).0.tables.len(), 1, "{p}");
    }
}

#[test]
fn tables_kept_as_text_compare_by_what_they_are() {
    let d = ds("");
    let o = opts(&d);
    let same = |a: &str, b: &str| run(a, b, None, &o).changes.is_empty();
    for (project, db) in [
        ("CREATE UNLOGGED TABLE s.t (a int PRIMARY KEY, b int CHECK (b IN (1, 2)));", "CREATE UNLOGGED TABLE s.t (a integer NOT NULL, b integer, CONSTRAINT t_b_check CHECK (b = ANY (ARRAY[1, 2])), CONSTRAINT t_pkey PRIMARY KEY (a));"),
        ("CREATE TABLE s.t (a int, EXCLUDE USING gist (a WITH =));", "CREATE TABLE s.t (a integer, CONSTRAINT t_a_excl EXCLUDE USING gist (a WITH =));"),
        ("CREATE TABLE s.t (a int UNIQUE DEFERRABLE);", "CREATE TABLE s.t (a integer, CONSTRAINT t_a_key UNIQUE (a) DEFERRABLE);"),
        ("CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (START 5 MINVALUE 1)) WITH (fillfactor='50', user_catalog_table);", "CREATE TABLE s.t (a integer GENERATED ALWAYS AS IDENTITY (START WITH 5) NOT NULL) WITH (user_catalog_table=true, fillfactor=50);"),
        ("CREATE TABLE s.p (a int PRIMARY KEY);\nCREATE UNLOGGED TABLE s.t (a int REFERENCES s.p);", "CREATE TABLE s.p (a int PRIMARY KEY);\nCREATE UNLOGGED TABLE s.t (a int);\nALTER TABLE s.t ADD CONSTRAINT t_a_fkey FOREIGN KEY (a) REFERENCES s.p (a);"),
        ("CREATE TABLE s.t OF s.ty (a WITH OPTIONS DEFAULT 1);", "CREATE TABLE s.t OF s.ty (a WITH OPTIONS DEFAULT 1);"),
        ("CREATE TABLE s.t (a int, CONSTRAINT z NOT NULL a NO INHERIT);", "CREATE TABLE s.t (a int NOT NULL NO INHERIT);"),
        ("CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (SEQUENCE NAME foo START 5));", "CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (SEQUENCE NAME s.foo START WITH 5) NOT NULL);"),
        // Names that PostgreSQL gives, of a table or a column that had another name.
        ("CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (SEQUENCE NAME old_a_seq));", "CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY NOT NULL);"),
        ("CREATE UNLOGGED TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (SEQUENCE NAME old_a_seq1));", "CREATE UNLOGGED TABLE s.t (a int GENERATED ALWAYS AS IDENTITY NOT NULL);"),
        ("CREATE DOMAIN public.d AS varchar; ALTER DOMAIN d ADD CHECK (lower(VALUE) <> 'a') NOT VALID;", "CREATE DOMAIN public.d AS character varying; ALTER DOMAIN public.d ADD CONSTRAINT d_check CHECK ((lower((VALUE)::text) <> 'a'::text)) NOT VALID;"),
        // What an `ALTER TABLE` says apart.
        ("CREATE UNLOGGED TABLE s.t (a int, b int);\nALTER TABLE s.t ADD CONSTRAINT v NOT NULL a NOT VALID;\nALTER TABLE s.t ADD CONSTRAINT c CHECK (b > 0);", "CREATE UNLOGGED TABLE s.t (a int, b int, CONSTRAINT c CHECK (b > 0) NOT VALID);\nALTER TABLE s.t ADD CONSTRAINT w NOT NULL a NOT VALID;"),
        ("CREATE TABLE s.t (d int) INHERITS (s.p);\nALTER TABLE s.t ALTER b SET DEFAULT 1;\nALTER TABLE s.t ALTER a SET NOT NULL;\nALTER TABLE s.t ALTER a DROP DEFAULT;", "CREATE TABLE s.t (d int) INHERITS (s.p);\nALTER TABLE s.t ALTER a SET DEFAULT NULL;\nALTER TABLE s.t ALTER a SET NOT NULL;\nALTER TABLE s.t ALTER b SET DEFAULT 1;"),
        ("CREATE UNLOGGED TABLE s.t (a int, b int);\nALTER TABLE s.t ADD PRIMARY KEY (a), ADD CHECK (b > 0);\nALTER TABLE s.t ADD UNIQUE (b);", "CREATE UNLOGGED TABLE s.t (a int NOT NULL, b int, CONSTRAINT t_b_check CHECK ((b > 0)), CONSTRAINT t_b_key UNIQUE (b), CONSTRAINT t_pkey PRIMARY KEY (a));"),
        ("CREATE UNLOGGED TABLE s.t (a int, b text) WITH (fillfactor=40);\nALTER TABLE s.t SET (fillfactor=50);\nALTER TABLE s.t ALTER b SET STORAGE EXTERNAL;\nALTER TABLE s.t ALTER b SET COMPRESSION lz4;\nALTER TABLE s.t SET TABLESPACE x;\nALTER TABLE s.t SET ACCESS METHOD y;\nALTER TABLE s.t INHERIT s.p;\nALTER TABLE s.t ALTER a ADD GENERATED ALWAYS AS IDENTITY (START 5);\nALTER TABLE s.t SET LOGGED;", "CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (START 5) NOT NULL, b text STORAGE external COMPRESSION lz4) INHERITS (s.p) USING y WITH (fillfactor='50') TABLESPACE x;"),
        ("CREATE TABLE s.t (a int) INHERITS (s.p);\nALTER TABLE s.t SET UNLOGGED;", "CREATE UNLOGGED TABLE s.t (a int) INHERITS (s.p);"),
    ] {
        assert!(same(project, db), "{project}");
        assert!(same(db, project), "{project}");
    }
    // Every one of these is another table.
    let all = [
        "CREATE TABLE s.t (a int, b text);",
        "CREATE UNLOGGED TABLE s.t (a int, b text);",
        "CREATE UNLOGGED TABLE s.t (b text, a int);",
        "CREATE UNLOGGED TABLE s.t (a int, b text DEFAULT 'x');",
        "CREATE UNLOGGED TABLE s.t (a int, b text);\nCOMMENT ON COLUMN s.t.a IS 'x';",
        "CREATE UNLOGGED TABLE s.t (a int, b text);\nCOMMENT ON TABLE s.t IS 'x';",
        "CREATE UNLOGGED TABLE s.t (a int, b text);\nCREATE INDEX i ON s.t (a);",
        "CREATE TABLE s.t (a int, b text) WITH (fillfactor=50);",
        "CREATE TABLE s.t (a int, b text) WITH (fillfactor=60);",
        "CREATE TABLE s.t (a int, b text) WITH (toast.autovacuum_enabled=false);",
        "CREATE TABLE s.t (a int, b text) WITH (autovacuum_enabled=false);",
        "CREATE TABLE s.t (a int, b text) TABLESPACE x;",
        "CREATE TABLE s.t (a int, b text) USING x;",
        "CREATE TABLE s.t (a int, b text) INHERITS (s.p);",
        "CREATE TABLE s.t (a int, b text) INHERITS (s.q);",
        "CREATE TABLE s.t (a int, b text) PARTITION BY LIST (a);",
        "CREATE TABLE s.t (a int, b text) PARTITION BY RANGE (a);",
        "CREATE TABLE s.t PARTITION OF s.p FOR VALUES IN (1);",
        "CREATE TABLE s.t PARTITION OF s.p FOR VALUES IN (2);",
        "CREATE TABLE s.t PARTITION OF s.p DEFAULT;",
        "CREATE TABLE s.t (a int NOT NULL NO INHERIT, b text);",
        "CREATE UNLOGGED TABLE s.t (a int NOT NULL, b text);",
        "CREATE UNLOGGED TABLE s.t (a int, b text);\nALTER TABLE s.t ADD NOT NULL a NOT VALID;",
        "CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (SEQUENCE NAME foo), b text);",
        "CREATE TABLE s.t (a int, b text) INHERITS (s.p);\nALTER TABLE s.t ALTER c SET DEFAULT 1;",
        "CREATE TABLE s.t (a int, b text) INHERITS (s.p);\nALTER TABLE s.t ALTER c SET NOT NULL;",
        "CREATE TABLE s.t OF s.ty;",
        "CREATE TABLE s.t OF s.ty;\nALTER TABLE s.t ALTER b SET STORAGE EXTERNAL;",
        "CREATE TABLE s.t OF s.ty;\nALTER TABLE s.t ALTER b SET COMPRESSION lz4;",
        "CREATE TABLE s.t OF s.ty;\nALTER TABLE s.t ALTER b ADD GENERATED ALWAYS AS IDENTITY;",
        "CREATE TABLE s.t OF s.ty (a WITH OPTIONS NOT NULL);",
        "CREATE TABLE s.t (a int, b text STORAGE EXTERNAL);",
        "CREATE TABLE s.t (a int, b text STORAGE MAIN);",
        "CREATE TABLE s.t (a int, b text COMPRESSION lz4);",
        "CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (START 5), b text);",
        "CREATE TABLE s.t (a int GENERATED BY DEFAULT AS IDENTITY (START 5), b text);",
        "CREATE TABLE s.t (a int GENERATED ALWAYS AS IDENTITY (START 6), b text);",
        "CREATE TABLE s.t (a int, b text, EXCLUDE USING gist (a WITH =));",
        "CREATE TABLE s.t (a int, b text, EXCLUDE USING gist (a WITH <>));",
        "CREATE TABLE s.t (a int, b text, EXCLUDE USING gist (a WITH =) WHERE (a > 0));",
        "CREATE TABLE s.t (a int, b text, EXCLUDE USING gist (a WITH =) DEFERRABLE);",
        "CREATE TABLE s.t (a int, b text, CONSTRAINT x EXCLUDE USING gist (a WITH =));",
        "CREATE TABLE s.t (a int UNIQUE DEFERRABLE, b text);",
        "CREATE TABLE s.t (a int UNIQUE INITIALLY DEFERRED, b text);",
        "CREATE TABLE s.t (a int, b text, UNIQUE (a) INCLUDE (b));",
        "CREATE TABLE s.t (a int, b text, UNIQUE (a, b));",
        "CREATE TABLE s.t (a int, b text, UNIQUE (a, b WITHOUT OVERLAPS));",
        "CREATE TABLE s.t (a int, b text, UNIQUE (a) WITH (fillfactor=50));",
        "CREATE TABLE s.t (a int, b text, UNIQUE (a) USING INDEX TABLESPACE x);",
        "CREATE TABLE s.t (a int CHECK (a > 0) NO INHERIT, b text);",
        "CREATE TABLE s.t (a int CHECK (a > 0) NOT ENFORCED, b text);",
        "CREATE TABLE s.t (a int REFERENCES s.p (a) NOT ENFORCED, b text);",
        "CREATE TABLE s.t (a int, b text, FOREIGN KEY (a) REFERENCES s.p (a) ON DELETE SET NULL (a));",
        "CREATE TABLE s.t (LIKE s.p);",
        "CREATE TABLE s.t (LIKE s.q);",
    ];
    for (i, a) in all.iter().enumerate() {
        assert!(same(a, a), "{a}");
        for b in &all[i + 1..] {
            assert!(!same(a, b), "{a}\n{b}");
        }
    }
}

#[test]
fn the_storage_options_of_an_index_are_compared() {
    let d = ds("");
    let o = opts(&d);
    let t = |options: &str| format!("CREATE TABLE s.t (a int);\nCREATE INDEX i ON s.t (a){options};");
    assert!(run(&t(" WITH (fillfactor = 50, deduplicate_items)"), &t(" WITH (deduplicate_items='true', fillfactor='50')"), None, &o).changes.is_empty());
    for other in ["", " WITH (fillfactor='60')", " WITH (fillfactor='50', deduplicate_items='true')"] {
        assert_eq!(ids(&run(&t(" WITH (fillfactor = 50)"), &t(other), None, &o)), ["index:s.t:i"], "{other}");
    }
}

const SERIAL_DB: &str = "CREATE SEQUENCE s.x_id_seq AS integer INCREMENT BY 1 MINVALUE 1 MAXVALUE 2147483647 START WITH 1 CACHE 1;\nALTER SEQUENCE s.x_id_seq OWNED BY s.x.id;\nCREATE TABLE s.x (id integer DEFAULT nextval('s.x_id_seq'::regclass) NOT NULL, n integer);";

#[test]
fn a_serial_of_the_project_is_the_sequence_of_the_database() {
    use open_schema_core::compare::follow_serials;
    let d = ds("");
    let o = opts(&d);
    let follow = |p: &str, b: Option<&Baseline>, db: &str| {
        let mut db = sch(db);
        let w = follow_serials(&sch(p), b, &mut db);
        (db, w)
    };
    let serial = "CREATE TABLE s.x (id serial, n integer);";
    let (db, w) = follow(serial, None, SERIAL_DB);
    assert!(w.is_empty() && db.opaque.is_empty(), "{w:?} {:?}", db.opaque);
    assert!(compare(&sch(serial), &db, None, &o).changes.is_empty());
    // Its comment has no place in the Project: that is said.
    let (db, w) = follow(serial, None, &format!("{SERIAL_DB}\nCOMMENT ON SEQUENCE s.x_id_seq IS 'c';"));
    assert!(db.opaque.is_empty() && w.len() == 1 && w[0].starts_with("s.x.id: the comment of the sequence s.x_id_seq"), "{w:?} {:?}", db.opaque);
    // The table or the column has a new name in the Project.
    for p in ["-- @prior x\nCREATE TABLE s.y (id serial, n integer);", "CREATE TABLE s.x (\n  -- @prior id\n  code serial,\n  n integer\n);"] {
        assert!(follow(p, None, SERIAL_DB).0.opaque.is_empty(), "{p}");
    }
    // The Project changed it: the baseline says it was a serial.
    let was = base(serial, serial, &o);
    for p in ["CREATE TABLE s.x (id integer, n integer);", "CREATE TABLE s.other (id integer);"] {
        assert!(follow(p, Some(&was), SERIAL_DB).0.opaque.is_empty(), "{p}");
    }
    // As it is: the Project names the sequence, or never had a serial, or the sequence is not of the column.
    for (p, b, db) in [
        (SERIAL_DB, Some(&was), SERIAL_DB.to_string()),
        ("CREATE TABLE s.x (id integer, n integer);", None, SERIAL_DB.to_string()),
        (serial, None, SERIAL_DB.replace("OWNED BY s.x.id", "OWNED BY s.x.n")),
        (serial, None, SERIAL_DB.replace("nextval('s.x_id_seq'::regclass)", "7")),
        (serial, None, SERIAL_DB.replace(" NOT NULL", "")),
    ] {
        assert_eq!(follow(p, b, &db), (sch(&db), vec![]), "{p}\n{db}");
    }
    let (db, w) = follow(serial, None, &SERIAL_DB.replace("INCREMENT BY 1", "INCREMENT BY 5"));
    assert!(db.opaque.is_empty() && w.len() == 1 && w[0].contains("s.x_id_seq"), "{w:?}");
}

#[test]
fn a_body_the_database_writes_again_may_be_the_same() {
    let d = ds("");
    let o = opts(&d);
    let atomic = |b: &str| format!("CREATE FUNCTION s.f() RETURNS bigint LANGUAGE sql BEGIN ATOMIC {b}; END;");
    let (p, t) = (atomic("SELECT max(a) FROM s.x"), atomic("SELECT max(x.a) AS max FROM s.x"));
    let c = run(&p, &t, None, &o);
    assert!(c.changes.len() == 1 && c.changes[0].maybe_same && c.changes[0].side == Side::TwoWay, "{:?}", c.changes);
    // A baseline tells what changed; and a body kept as text is a difference.
    let c = run(&p, &t, Some((&t, &t)), &o);
    assert!(c.changes.len() == 1 && !c.changes[0].maybe_same);
    let text = |b: &str| format!("CREATE FUNCTION s.f() RETURNS bigint LANGUAGE sql AS '{b}';");
    assert!(!run(&text("SELECT 1"), &text("SELECT 2"), None, &o).changes[0].maybe_same);
}

#[test]
fn a_key_towards_a_table_kept_as_text_needs_no_columns() {
    let d = ds("");
    let o = opts(&d);
    for key in ["CREATE UNLOGGED TABLE s.a (b int, a int PRIMARY KEY);", "CREATE UNLOGGED TABLE s.a (b int, a int, PRIMARY KEY (a));", "CREATE UNLOGGED TABLE s.a (b int, a int); ALTER TABLE s.a ADD CONSTRAINT k PRIMARY KEY (a);"] {
        for kind in ["", "UNLOGGED"] {
            let p = format!("{key} CREATE {kind} TABLE s.x (q int REFERENCES s.a);");
            let t = |c: &str| format!("{key} CREATE {kind} TABLE s.x (q int); ALTER TABLE s.x ADD CONSTRAINT x_q_fkey FOREIGN KEY (q) REFERENCES s.a({c});");
            assert!(run(&p, &t("a"), None, &o).changes.is_empty(), "{p}");
            assert_eq!(run(&p, &t("b"), None, &o).changes.len(), 1, "{p}");
        }
    }
}

/// The tablespace of an index that the Project does not say is left out, and said.
#[test]
fn the_tablespace_of_an_index_follows_the_project() {
    use open_schema_core::compare::follow_project;
    let sql = |place: &str| format!("CREATE TABLE s.t (a int);\nCREATE INDEX i ON s.t (a){place} WHERE a > 0;\nCREATE INDEX j ON s.t (a);");
    let (with, without) = (sql(" TABLESPACE \"Fast\""), sql(""));
    let d = ds("");
    let o = opts(&d);
    let follow = |p: &str, base: Option<&Baseline>| {
        let mut db = sch(&with);
        let w = follow_project(&sch(p), base, &mut db, &[]);
        (compare(&sch(p), &db, base, &o).changes.len(), w)
    };
    let (changes, w) = follow(&without, None);
    assert_eq!((changes, w.len()), (0, 1));
    assert!(w[0].contains("s.t") && w[0].contains("i TABLESPACE \"Fast\""), "{w:?}");
    assert_eq!(follow(&with, None), (0, vec![]));
    // An index that the Project does not have, or in another place, keeps its own.
    assert_eq!(follow("CREATE TABLE s.t (a int);\nCREATE INDEX j ON s.t (a);", None), (1, vec![]));
    assert_eq!(follow(&sql(" TABLESPACE other"), None), (1, vec![]));
    // Removed from the Project: as the baseline has it.
    let b = base(&without, &without, &o);
    assert_eq!(follow("CREATE TABLE s.t (a int);", Some(&b)).1.len(), 1);
}

/// Only an index that every partition has attached is whole; and only where the partitions are made as such.
#[test]
fn an_index_on_only_its_table_becomes_whole_with_its_partitions() {
    let d = ds("");
    let o = opts(&d);
    let tables = "CREATE TABLE s.p (a int) PARTITION BY RANGE (a);\nCREATE TABLE s.p1 PARTITION OF s.p FOR VALUES FROM (1) TO (2);\n";
    let whole = format!("{tables}CREATE INDEX i ON s.p (a);");
    let pieces = format!("{tables}CREATE INDEX i ON ONLY s.p (a);\nCREATE INDEX i1 ON s.p1 (a);\nALTER INDEX s.i ATTACH PARTITION s.i1;");
    assert!(run(&pieces, &whole, None, &o).changes.is_empty());
    let more = format!("CREATE TABLE s.p2 PARTITION OF s.p DEFAULT;\n{pieces}");
    assert_eq!(ids(&run(&more, &format!("CREATE TABLE s.p2 PARTITION OF s.p DEFAULT;\n{whole}"), None, &o)), ["table-text:s.p", "table-text:s.p1"]);
    let attached = format!("{pieces}\nCREATE TABLE s.p2 (a int);\nALTER TABLE s.p ATTACH PARTITION s.p2 DEFAULT;");
    assert!(ids(&run(&attached, &whole, None, &o)).contains(&"table-text:s.p"));
    let script = open_schema_core::ddl::full_script(&sch(&pieces)).unwrap().join("\n");
    assert!(!script.contains("ONLY") && !script.contains("ALTER INDEX") && script.contains("CREATE INDEX i ON s.p"), "{script}");
}

#[test]
fn an_attached_partition_follows_the_project() {
    use open_schema_core::compare::{follow_project, Attached, PlainTable};
    let d = ds("");
    let o = opts(&d);
    let text = "CREATE TABLE s.p (a int PRIMARY KEY, b int) PARTITION BY RANGE (a);\nCREATE TABLE s.p1 PARTITION OF s.p FOR VALUES FROM (1) TO (2);";
    let full = "CREATE TABLE s.p1 (a int GENERATED ALWAYS AS IDENTITY, b int REFERENCES s.r (a), CONSTRAINT p1_pkey PRIMARY KEY (a));\nCREATE INDEX x ON s.p1 (b);";
    let attached = Some(Attached { statement: "ALTER TABLE ONLY s.p ATTACH PARTITION s.p1 FOR VALUES FROM (1) TO (2)".into(), from_parent: vec!["p1_pkey".into(), "p1_b_fkey".into(), "x".into()], instants: false, text: vec![] });
    let plain = [PlainTable { table: sch(full).tables.into_values().next().unwrap(), options: vec![], attached }];
    let follow = |p: &str, base: Option<&Baseline>| {
        let mut db = sch(text);
        assert!(follow_project(&sch(p), base, &mut db, &plain).is_empty());
        db
    };
    let parent = "CREATE TABLE s.p (a int PRIMARY KEY, b int) PARTITION BY RANGE (a);\n";
    let project = format!("{parent}CREATE TABLE s.p1 (a int, b int);\nALTER TABLE s.p ATTACH PARTITION s.p1 FOR VALUES FROM (1) TO (2);");
    assert!(compare(&sch(&project), &follow(&project, None), None, &o).changes.is_empty());
    // What the Project states stays.
    let stated = project.replace("(a int, b int);\nALTER", "(a int, b int, CONSTRAINT p1_pkey PRIMARY KEY (a));\nALTER");
    let db = follow(&stated, None);
    assert_eq!(db.tables.values().next().unwrap().constraints.len(), 1);
    assert!(compare(&sch(&stated), &db, None, &o).changes.is_empty());
    // Not attached, attached elsewhere, or only in the database: a partition kept as text.
    for p in [project.replace("TO (2)", "TO (3)"), format!("{parent}CREATE TABLE s.p1 (a int, b int);"), parent.to_string()] {
        assert_eq!(follow(&p, None), sch(text), "{p}");
    }
    // Removed from the Project: the table it was.
    assert_eq!(follow(parent, Some(&base(&project, &project, &o))).tables.len(), 1);
}

/// Constants are the same when their value is, whatever the server.
#[test]
fn constants_compare_by_their_value() {
    let d = ds("");
    let o = opts(&d);
    let table = |t: &str, v: &str| format!("CREATE TABLE s.t (a {t} DEFAULT {v}, CHECK (a <> {v}));");
    for (t, a, b) in [
        ("interval", "'30 min'", "'00:30:00'::interval"),
        ("time", "'9:00'", "'09:00:00'::time without time zone"),
        ("timestamptz", "'2020-01-05 10:00:00+01'", "'2020-01-05 14:30:00+05:30'::timestamp with time zone"),
        ("numeric", "1e3", "'1000'::numeric"),
        ("numeric", "'1e3'", "'1000'::numeric"),
        ("float8", "1.5e-3", "0.0015"),
        ("integer", "1e3", "'1000'::numeric"),
    ] {
        assert!(run(&table(t, a), &table(t, b), None, &o).changes.is_empty(), "{t} {a} {b}");
    }
    for (t, a, b) in [("interval", "'30 min'", "'00:31:00'::interval"), ("date", "'now'", "'2020-01-01'::date"), ("timestamptz", "'2020-01-05 10:00:00'", "'2020-01-05 10:00:00+00'::timestamptz"), ("text", "'1e3'", "'1000'"), ("text", "'1 week'", "'7 days'"), ("numeric", "1e3", "'1000.0'::numeric")] {
        assert!(!run(&table(t, a), &table(t, b), None, &o).changes.is_empty(), "{t} {a} {b}");
    }
    // In a view 1000 is an integer, and 1e3 is not.
    let view = |v: &str| format!("CREATE VIEW s.v AS SELECT {v} AS a;");
    for (a, b, same) in [("1e3", "'1000'::numeric", true), ("interval '1 week'", "'7 days'::interval", true), ("1e3", "1000", false), ("'1 week'::text", "'7 days'::text", false)] {
        assert_eq!(run(&view(a), &view(b), None, &o).changes.is_empty(), same, "{a} {b}");
    }
}

#[test]
fn a_schema_in_use_is_not_a_removed_one() {
    let d = ds("");
    let o = opts(&d);
    let table = "CREATE TABLE ab.t (id int);";
    let db = format!("CREATE SCHEMA ab; {table}");
    let clean = |p: &str, b: Option<(&str, &str)>| assert_eq!(ids(&run(p, &db, b, &o)), Vec::<&str>::new(), "{p}");
    clean(table, None);
    clean(table, Some((table, &db)));
    clean(table, Some((&db, &db)));
    // A view uses it too; nothing left in it, it is removed as before.
    let c = run("CREATE VIEW ab.v AS SELECT 1 AS x;", &db, Some((&db, &db)), &o);
    assert_eq!(ids(&c), ["table:ab.t", "view:ab.v"]);
    let c = run("", &db, Some((&db, &db)), &o);
    assert_eq!((side(&c, "schema:ab"), side(&c, "table:ab.t")), (Side::Project, Side::Project));
    // Only in the database: Sync still brings it.
    assert_eq!(side(&run("", &db, Some(("", "")), &o), "schema:ab"), Side::Db);
}

/// PostgreSQL casts the arguments of a call to the parameters, and does not keep `%TYPE`.
#[test]
fn a_call_reads_the_parameters_of_its_function() {
    let ds = ds("");
    let changes = |project: &str, db: &str| compare(&sch(project), &sch(db), None, &opts(&ds)).changes.into_iter().map(|c| c.id).collect::<Vec<_>>();
    let f = |name: &str, takes: &str| format!("CREATE FUNCTION {name}({takes}) RETURNS int LANGUAGE sql IMMUTABLE AS 'SELECT 1';");
    let x = |check: &str| format!("CREATE TABLE public.x (q smallint, s varchar(3), CONSTRAINT k CHECK ({check}));");
    let one = f("public.f", "OUT z int, i int, r public.x, d date DEFAULT NULL") + &f("other.g", "t text");
    for (a, b) in [
        ("public.f(q, NULL) > 0", "public.f((q)::integer, NULL::public.x) > 0"),
        ("f(-1, x, '2020-01-01') > 0", "public.f('-1'::integer, x.*, '2020-01-01'::date) > 0"),
        ("other.g(s) > 0", "other.g((s)::text) > 0"),
    ] {
        assert_eq!(changes(&format!("{one}{}", x(a)), &format!("{one}{}", x(b))), Vec::<String>::new(), "{a}");
    }
    let index = |e: &str| format!("{one}CREATE TABLE public.x (q smallint DEFAULT public.f(1, NULL)); CREATE INDEX i ON public.x (public.f({e}));");
    assert_eq!(changes(&index("q, x"), &index("(q)::integer, x.*")), Vec::<String>::new());
    assert_eq!(changes(&index("q, x"), &index("(q + 1), x.*")), ["index:public.x:i"]);
    // Another cast changes the value, and with two functions the cast says which one is called.
    assert_eq!(changes(&format!("{one}{}", x("f(q, x) > 0")), &format!("{one}{}", x("f((q)::bigint, x.*) > 0"))), ["constraint:public.x:k"]);
    let two = f("public.f", "i int") + &f("public.f", "i smallint");
    assert_eq!(changes(&format!("{two}{}", x("f(q) > 0")), &format!("{two}{}", x("f((q)::integer) > 0"))), ["constraint:public.x:k"]);
    // A column with the name of the table is the column, and a variadic function takes any number.
    let own = |e: &str| format!("{}CREATE TABLE public.x (x int, CONSTRAINT k CHECK (public.f({e}) > 0));", f("public.f", "i int"));
    assert_eq!(changes(&own("x"), &own("x.*")), ["constraint:public.x:k"]);
    let many = |e: &str| format!("{}{}", f("public.f", "VARIADIC i int[]"), x(&format!("f({e}) > 0")));
    assert_eq!(changes(&many("q"), &many("(q)::integer")), ["constraint:public.x:k"]);

    let of = |takes: &str, returns: &str| format!("CREATE TABLE public.t (a serial, b varchar(3)); CREATE TABLE s.t (a date[]); CREATE FUNCTION public.g({takes}) RETURNS {returns} LANGUAGE sql AS 'SELECT 1';");
    assert_eq!(changes(&of("t.a%TYPE, public.t.b%TYPE, s.t.a%TYPE", "SETOF t.a%TYPE"), &of("integer, character varying, date[]", "SETOF integer")), Vec::<String>::new());
    assert_eq!(changes(&of("t.a%TYPE", "int"), &of("bigint", "int")), ["function:public.g"]);
    assert_eq!(changes(&of("t.missing%TYPE", "int"), &of("int", "int")), ["function:public.g"]);
}

#[test]
fn the_role_that_owns_a_sequence_counts_where_the_project_states_it() {
    let d = ds("");
    let o = opts(&d);
    let s = |more: &str| format!("CREATE SEQUENCE s.q; {more}");
    let (x, y) = (s("ALTER SEQUENCE s.q OWNER TO x;"), s("ALTER TABLE s.q OWNER TO y;"));
    assert!(run(&x.replace("SEQUENCE s.q OWNER", "TABLE s.q OWNER"), &x, None, &o).changes.is_empty());
    assert!(run(&s(""), &x, None, &o).changes.is_empty());
    let c = run(&y, &x, None, &o);
    assert_eq!(ids(&c), ["sequence:s.q"]);
    assert!(get(&c, "sequence:s.q").db.as_ref().unwrap().contains("OWNER TO x"));
    let steps = |p: &str, db: &str, o: &CompareOptions| -> Vec<String> {
        let (p, db) = (sch(p), sch(db));
        let c = compare(&p, &db, None, o);
        let all: Vec<String> = c.changes.iter().map(|c| c.id.clone()).collect();
        let made = open_schema_core::plan::plan(&p, &db, &c, &all, &Default::default(), o, None).unwrap();
        made.steps.into_iter().skip(1).map(|s| s.sql).collect()
    };
    assert_eq!(steps(&y, &x, &o), ["ALTER TABLE s.q OWNER TO y;"]);
    // An owner that is not stated, or not looked at, stays as it is.
    let by_5 = |t: &str| t.replace("s.q;", "s.q INCREMENT BY 5;");
    assert_eq!(steps(&by_5(&s("")), &x, &o), ["ALTER SEQUENCE s.q INCREMENT BY 5;"]);
    let ignoring = ds("  ignore_owner: true\n");
    assert!(run(&y, &x, None, &opts(&ignoring)).changes.is_empty());
    assert_eq!(steps(&by_5(&y), &x, &opts(&ignoring)), ["ALTER SEQUENCE s.q INCREMENT BY 5;"]);
    // The sequence of a `serial` is not one of the Project: as before, the statement has no name.
    let serial = sch("CREATE TABLE s.t (id serial); ALTER SEQUENCE s.t_id_seq OWNER TO x;");
    assert_eq!(serial.opaque.iter().map(|x| (x.kind.as_str(), x.name.clone())).collect::<Vec<_>>(), [("other", None)]);
    // A baseline from before the owner was read.
    assert!(run(&x, &x, Some((&x, &s(""))), &o).changes.is_empty());
    assert_eq!(side(&run(&y, &x, Some((&x, &s(""))), &o), "sequence:s.q"), Side::Project);
    // Sync does not write an owner the Project does not state.
    for (mine, written) in [(s(""), false), (x.clone(), true)] {
        let (p, db) = (sch(&mine), prepare_db(&sch(&by_5(&x)), &o));
        let ops = sync_ops(&p, &db, &compare(&p, &db, None, &o), &SyncChoice { import: vec!["sequence:s.q".into()], ..Default::default() }).unwrap();
        let text = format!("{ops:?}");
        assert!(text.contains("INCREMENT BY 5") && text.contains("OWNER TO") == written, "{text}");
    }
    // A column takes the sequence before the table and then the sequence get their role.
    let owned = sch("CREATE SEQUENCE s.q; ALTER SEQUENCE s.q OWNER TO x; CREATE TABLE s.t (a int); ALTER TABLE s.t OWNER TO x; ALTER SEQUENCE s.q OWNED BY s.t.a;");
    let script = open_schema_core::ddl::full_script(&owned).unwrap();
    let at = |t: &str| script.iter().position(|s| s.contains(t)).unwrap();
    assert!(at("OWNED BY") < at("TABLE s.t OWNER") && at("TABLE s.t OWNER") < at("SEQUENCE s.q OWNER"), "{script:#?}");
}

/// `ALTER VIEW … OWNER TO` counts as `ALTER TABLE … OWNER TO` (#284).
#[test]
fn the_owner_of_a_view_has_two_ways() {
    let d = ds("");
    let o = opts(&d);
    for (view, word) in [("CREATE VIEW v AS SELECT 1 AS a;", "VIEW v"), ("CREATE MATERIALIZED VIEW v AS SELECT 1 AS a;", "MATERIALIZED VIEW public.v")] {
        let of = |word: &str, role: &str| format!("{view} ALTER {word} OWNER TO {role};");
        assert!(run(&of(word, "x"), &of("TABLE public.v", "x"), None, &o).changes.is_empty());
        assert_eq!(ids(&run(&of(word, "x"), &of("TABLE public.v", "y"), None, &o)), ["view:public.v"]);
        assert!(run(view, &of("TABLE public.v", "y"), None, &o).changes.is_empty());
    }
    // Of a view that the Project does not have, it has no name.
    assert_eq!(sch("ALTER VIEW v OWNER TO x;").opaque[0].name, None);
}
