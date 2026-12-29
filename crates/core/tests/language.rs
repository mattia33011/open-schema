//! The language side of a dialect, the dialect a schema carries, and native options.

use open_schema_core::compare::baseline::{self, Meta};
use open_schema_core::compare::sync::{get_part, set_part};
use open_schema_core::compare::{prepare_project, Baseline, CompareOptions, Comparison, ItemKey, Part};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_core::model::*;
use open_schema_core::ops::{apply_model_op, DiagramOp, ModelOp, State};
use open_schema_core::project::layout::render_schema;
use open_schema_core::project::Project;
use open_schema_core::review;
use open_schema_core::session::{Op, Session};
use open_schema_core::sql::ScriptLanguage;
use std::collections::BTreeSet;
use std::fs;

fn compare(project: &Schema, db: &Schema, base: Option<&Baseline>, o: &CompareOptions) -> Comparison {
    open_schema_core::compare::compare(project, db, base, o).unwrap()
}

const SQL: &str = "CREATE TABLE s.t (id bigint NOT NULL, n text DEFAULT 'x', CONSTRAINT t_pk PRIMARY KEY (id));\n";

fn pg() -> &'static dyn ScriptLanguage {
    Dialect::Postgres.script_language().unwrap()
}

fn schema() -> Schema {
    pg().read("t.sql", SQL).unwrap().0
}

fn t() -> QName {
    QName::new("s", "t")
}

/// The same schema with one native option on the table, a column and a constraint.
fn with_options() -> Schema {
    let mut s = schema();
    let x = s.tables.get_mut(&t()).unwrap();
    x.native_options = vec!["STRICT".into()];
    x.columns[1].native_options = vec!["ON UPDATE now()".into()];
    x.constraints[0].native_options = vec!["ON CONFLICT REPLACE".into()];
    s
}

fn datasource() -> Datasource {
    Datasources::parse("datasources:\n- id: d1\n  host: h\n  database: d\n  user: u\n").unwrap().datasources.remove(0)
}

fn options(ds: &Datasource) -> CompareOptions<'_> {
    CompareOptions { ds, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() }
}

#[test]
fn postgres_reads_writes_and_rewrites_its_sql() {
    let l = pg();
    let (s, issues) = l.read("t.sql", SQL).unwrap();
    assert!(issues.is_empty() && s.dialect == Dialect::Postgres && s.table_sources[&t()] == "t.sql", "{s:?} {issues:?}");
    let table = &s.tables[&t()];
    assert_eq!(l.read("t.sql", &l.write_table(table)).unwrap().0, s);
    assert_eq!(l.write_column(&table.columns[1]), "n text DEFAULT 'x'");
    assert_eq!(l.write_constraint(&table.constraints[0]), "CONSTRAINT t_pk PRIMARY KEY (id)");
    let view = l.read("v.sql", "-- @note a\nCREATE VIEW s.v AS SELECT 1;").unwrap().0.opaque.remove(0);
    assert_eq!(l.write_opaque(&view), "-- @note a\nCREATE VIEW s.v AS SELECT 1;\n");
    let fk = l.read("f.sql", "CREATE TABLE s.a (id int CONSTRAINT f REFERENCES s.t (id));").unwrap().0.tables.into_values().next().unwrap().foreign_keys.remove(0);
    assert_eq!(l.write_foreign_key(&QName::new("s", "a"), &fk), "ALTER TABLE s.a ADD CONSTRAINT f\n  FOREIGN KEY (id) REFERENCES s.t (id)");

    let ix = l.new_index(&t(), "I x", &["id".into(), "n".into()], true).unwrap();
    assert!(ix.unique && ix.columns == ["id", "n"]);
    assert_eq!(ix.definition, "CREATE UNIQUE INDEX \"I x\" ON s.t (id, n)");
    assert_eq!(l.rename_column_in_index(&ix.definition, "n", "m").unwrap(), "CREATE UNIQUE INDEX \"I x\" ON s.t (id, m)");
    assert_eq!(l.rename_table_in_index(&ix.definition, &QName::new("z", "u")).unwrap(), "CREATE UNIQUE INDEX \"I x\" ON z.u (id, n)");
    assert!(l.index_uses_column(&ix.definition, "n") && !l.index_uses_column(&ix.definition, "m"));

    // The limit is in bytes: "è" takes two.
    assert!(l.check_name(&"n".repeat(63)).is_ok() && l.check_name(&"è".repeat(31)).is_ok());
    for bad in ["", "a\0b", &"n".repeat(64), &"è".repeat(32)] {
        assert!(l.check_name(bad).is_err(), "{bad:?}");
    }
    assert_eq!((l.quote("id"), l.quote("I x")), ("id".into(), "\"I x\"".into()));
    assert_eq!(l.normalize_type("character varying ( 35 )").unwrap(), "varchar(35)");
    assert!(l.normalize_type("text NOT NULL").is_err());
    assert_eq!(l.normalize_expr("NOW( )").unwrap(), "now()");
    assert_eq!(l.rename_column_in_expr("a > 0 AND b > 0", "a", "c").unwrap(), "c > 0 AND b > 0");
    assert!(l.expr_uses_column("a > 0", "a") && !l.expr_uses_column("a > 0", "b"));
    assert!(l.read("t.sql", "CREATE TABL x").is_err());
}

#[test]
fn a_dialect_without_a_language_refuses_tables() {
    for d in Dialect::ALL.into_iter().filter(|d| !matches!(d, Dialect::Postgres | Dialect::Sqlite)) {
        assert!(d.script_language().err().unwrap().contains("not read yet"));
        assert!(d.language().err().unwrap().contains(d.as_str()));
        let mut s = State { dialect: d, ..State::default() };
        let e = apply_model_op(&mut s, ModelOp::CreateTable { table: Table::new(t()) }).unwrap_err();
        assert!(e.contains(d.as_str()) && s.tables.is_empty(), "{e}");
        assert!(render_schema(&Schema { dialect: d, ..Schema::default() }, &BTreeSet::new()).is_empty());
    }
}

/// Unreleased dialects open only in development builds.
#[cfg(debug_assertions)]
#[test]
fn the_dialect_follows_the_schema_wherever_it_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "x").unwrap();
    fs::write(root.join("open-schema.yaml"), "name: x\ndialect: sqlite\n").unwrap();
    let text = "CREATE TABLE a (\n  id int\n) STRICT;\n";
    fs::create_dir_all(root.join("schema/main")).unwrap();
    fs::write(root.join("schema/main/a.sql"), text).unwrap();
    let p = Project::open(root).unwrap();
    assert!(p.schema.dialect == Dialect::Sqlite && p.schema.tables.contains_key(&QName::new("main", "a")) && p.invalid_files.is_empty());

    // Saving leaves a file that did not change alone.
    let mut s = Session::with_review(p).unwrap();
    s.apply(vec![Op::Diagram(DiagramOp::CreateDiagram { path: "diagrams/m.yaml".into(), name: "M".into() })], None).unwrap();
    s.save().unwrap();
    assert_eq!(fs::read_to_string(root.join("schema/main/a.sql")).unwrap(), text);
    assert!(root.join("diagrams/m.yaml").is_file());

    assert_eq!(s.state().dialect, Dialect::Sqlite);
    let accepted = review::initial(&s.state());
    review::store::save(root, &accepted).unwrap();
    assert_eq!(review::store::load(root).unwrap(), Some(accepted));

    let side = Schema { dialect: Dialect::Sqlite, ..Schema::default() };
    let meta = Meta { synced_at: "2026-01-01T00:00:00Z".into(), server_version: "3".into(), source: None };
    baseline::save(root, "d1", &Baseline { project: side.clone(), db: side.clone() }, &meta).unwrap();
    assert_eq!(baseline::load(root, "d1").unwrap().unwrap().0, Baseline { project: side.clone(), db: side.clone() });

    let ds = datasource();
    assert_eq!(prepare_project(&side, &options(&ds)).dialect, Dialect::Sqlite);
}

#[test]
fn native_options_are_written_and_compared() {
    let (plain, with) = (schema(), with_options());
    let text = pg().write_table(&with.tables[&t()]);
    assert_eq!(text, "CREATE TABLE s.t (\n  id bigint NOT NULL,\n  n text DEFAULT 'x' ON UPDATE now(),\n  CONSTRAINT t_pk PRIMARY KEY (id) ON CONFLICT REPLACE\n) STRICT;\n");

    let ds = datasource();
    let o = options(&ds);
    let c = compare(&with, &plain, None, &o);
    assert_eq!(c.changes.iter().map(|c| c.id.as_str()).collect::<BTreeSet<_>>(), BTreeSet::from(["column:s.t.n", "constraint:s.t:t_pk", "props:s.t"]));
    let props = c.changes.iter().find(|c| c.id == "props:s.t").unwrap();
    assert_eq!((props.project.as_deref(), props.db.as_deref()), (Some("STRICT"), None));
    assert!(compare(&with, &with, None, &o).changes.is_empty());

    // Taking the three parts from one side makes the two equal, and removing the last clears it.
    let mut to = plain.clone();
    for part in [Part::Column { name: "n".into() }, Part::Constraint { name: "t_pk".into() }, Part::Props] {
        let k = ItemKey::new(t(), part);
        set_part(&mut to, &k, get_part(&with, &k));
    }
    assert_eq!(to, with);
    set_part(&mut to, &ItemKey::new(t(), Part::Props), None);
    assert!(to.tables[&t()].native_options.is_empty());
}

#[test]
fn native_options_are_reviewed_with_their_table() {
    let state = |s: Schema| State { dialect: s.dialect, tables: s.tables, opaque: s.opaque, ..State::default() };
    let (old, mut new) = (state(schema()), state(with_options()));
    let items = review::diff(&new, &old).unwrap();
    assert_eq!(items.len(), 3, "{items:?}");
    for i in &items {
        review::reject(&mut new, &old, &i.target).unwrap();
    }
    assert_eq!(new, old);
}

#[test]
fn postgres_refuses_options_it_does_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Project::create(dir.path(), "x").unwrap());
    for table in with_options().tables.into_values() {
        assert!(s.apply(vec![Op::Model(ModelOp::CreateTable { table })], None).is_err());
    }
    assert!(s.state().tables.is_empty());
}

#[test]
fn json_names_native_options_only_when_there_are_some() {
    let (plain, with) = (&schema().tables[&t()], &with_options().tables[&t()]);
    let json = serde_json::to_string(plain).unwrap();
    assert!(!json.contains("native_options"));
    assert_eq!(&serde_json::from_str::<Table>(&json).unwrap(), plain);
    assert_eq!(&serde_json::from_str::<Table>(&serde_json::to_string(with).unwrap()).unwrap(), with);
}

#[test]
fn schemas_of_two_dialects_are_not_compared() {
    let ds = datasource();
    let (postgres, sqlite) = (schema(), Schema { dialect: Dialect::Sqlite, ..Schema::default() });
    for (a, b) in [(&postgres, &sqlite), (&sqlite, &postgres)] {
        let e = open_schema_core::compare::compare(a, b, None, &options(&ds)).unwrap_err();
        assert_eq!(e, format!("Schemas of two dialects ({} and {}) cannot be compared", a.dialect, b.dialect));
    }
    // From one commit to another the dialect may differ too.
    let e = open_schema_core::flyway::incremental(&postgres, &sqlite, "202601010000", "x", "abc", false).unwrap_err();
    assert!(e.len() == 1 && e[0].contains("sqlite"), "{e:?}");
    // The same dialect, not read yet: there is no language to compare with.
    assert!(open_schema_core::compare::compare(&sqlite, &sqlite, None, &options(&ds)).unwrap_err().contains("not compared or applied yet"));
}

#[test]
fn postgres_writes_what_compare_shows() {
    let (l, q) = (pg(), QName::new("s", "T x"));
    assert_eq!(l.write_comment(&q, None, "it's"), "COMMENT ON TABLE s.\"T x\" IS 'it''s';");
    assert_eq!(l.write_comment(&q, Some("I"), "a"), "COMMENT ON COLUMN s.\"T x\".\"I\" IS 'a';");
    assert_eq!(l.write_owner(&q, "App"), "ALTER TABLE s.\"T x\" OWNER TO \"App\";");
    assert_eq!(l.write_sequence_owner(&q, "s.t.id"), "ALTER SEQUENCE s.\"T x\" OWNED BY s.t.id;");
    assert_eq!(l.comparable_statement("create or replace  view s.v as select 1"), "CREATE VIEW s.v AS SELECT 1");
}

#[test]
fn a_dialect_that_is_not_compared_yet_has_no_script() {
    let ds = datasource();
    let sqlite = Schema { dialect: Dialect::Sqlite, ..Schema::default() };
    let none = open_schema_core::compare::Comparison::default();
    let errors = [
        open_schema_core::ddl::full_script(&sqlite).unwrap_err(),
        open_schema_core::flyway::baseline(&sqlite, "202601010000", "x").unwrap_err(),
        open_schema_core::flyway::repeatable_files(&sqlite).unwrap_err(),
        open_schema_core::plan::plan(&sqlite, &sqlite, &none, &[], &Default::default(), &options(&ds), None).unwrap_err(),
    ];
    for e in errors {
        assert!(e.contains("sqlite") && e.contains("not compared or applied yet"), "{e}");
    }
}

#[test]
fn what_a_database_cannot_have_is_not_compared() {
    let ds = datasource();
    let sql = "CREATE TABLE s.t (id int);\nCOMMENT ON TABLE s.t IS 'a';\nCOMMENT ON COLUMN s.t.id IS 'b';\nALTER TABLE s.t OWNER TO app;\nGRANT SELECT ON s.t TO reader;";
    let mut s = pg().read("t.sql", sql).unwrap().0;
    let o = CompareOptions { manage_grants: true, ..options(&ds) };
    let left = |s: &Schema| {
        let p = prepare_project(s, &o);
        let t = p.tables.values().next().unwrap();
        (t.comment.is_some(), t.columns[0].comment.is_some(), t.owner.is_some(), p.opaque.iter().any(|x| x.kind == "grant"))
    };
    assert_eq!(left(&s), (true, true, true, true));
    s.dialect = Dialect::Sqlite;
    assert_eq!(left(&s), (false, false, false, false));
}
