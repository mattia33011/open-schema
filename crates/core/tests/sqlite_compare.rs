//! Comparing, checking and writing whole a SQLite schema: only text, no database.

use open_schema_core::compare::sync::{sync_ops, SyncChoice};
use open_schema_core::compare::{compare, follow_names, prepare_db, CompareOptions, Comparison};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_core::lint::{lint, usages};
use open_schema_core::model::*;
use open_schema_core::project::config::Config;
use open_schema_core::project::Project;
use open_schema_core::session::{Op, Session};
use std::collections::BTreeMap;

const LIBRARY: &str = include_str!("../../../fixtures/library.sql");

fn read(sql: &str) -> Schema {
    let (s, issues) = Dialect::Sqlite.language().unwrap().read("schema/main/f.sql", sql).unwrap_or_else(|e| panic!("{e}\n{sql}"));
    assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
    s
}

fn q(name: &str) -> QName {
    QName::new("main", name)
}

fn datasource(more: &str) -> Datasource {
    Datasources::parse(&format!("datasources: [{{id: x, dialect: sqlite, path: ~/x.db{more}}}]")).unwrap().datasources.remove(0)
}

fn options(ds: &Datasource) -> CompareOptions<'_> {
    CompareOptions { ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() }
}

fn compared(project: &str, db: &str) -> Comparison {
    compare(&read(project), &read(db), None, &options(&datasource(""))).unwrap()
}

fn ids(c: &Comparison) -> Vec<&str> {
    c.changes.iter().map(|x| x.id.as_str()).collect()
}

#[test]
fn how_it_is_written_does_not_count() {
    for (a, b) in [
        // SQLite puts in quotes the names it changes itself.
        ("CREATE TABLE t (a INT CHECK (a > 0), b AS (a + 1)); CREATE INDEX i ON t (a) WHERE a > 1;", "create table \"t\" (\"a\" int check (\"a\">0), [b] as (`a`+1)); CREATE INDEX i ON \"t\"(\"a\") WHERE \"a\">1;"),
        ("CREATE VIEW IF NOT EXISTS main.v AS SELECT Count(*) AS n FROM t;", "CREATE VIEW v AS select count( * ) as \"n\"\n  from t -- all\n"),
        ("CREATE TABLE t (a); CREATE TRIGGER main.r AFTER INSERT ON t BEGIN SELECT 1; END;", "CREATE TABLE t (a); CREATE TRIGGER r after insert on \"t\" begin select 1 ; end"),
        ("CREATE TABLE t (a TEXT COLLATE nocase);", "CREATE TABLE t (a TEXT COLLATE NOCASE);"),
        ("-- @comment one\nCREATE TABLE t (\n  -- @comment two\n  -- @note x\n  a);", "CREATE TABLE t (a);"),
        ("CREATE TABLE a (id INTEGER PRIMARY KEY); CREATE TABLE b (a REFERENCES a);", "CREATE TABLE a (id INTEGER PRIMARY KEY); CREATE TABLE b (a REFERENCES A (ID));"),
    ] {
        let c = compared(a, b);
        assert!(c.changes.is_empty(), "{a}\n{b}\n{:?}", c.changes);
    }
}

#[test]
fn what_changes_the_database_is_a_difference() {
    let t = "CREATE TABLE t (id TEXT PRIMARY KEY, a INT DEFAULT 'x');";
    for (db, id) in [
        // Unlike in PostgreSQL, a primary key may be NULL.
        ("CREATE TABLE t (id TEXT NOT NULL PRIMARY KEY, a INT DEFAULT 'x');", "column:main.t.id"),
        ("CREATE TABLE t (id TEXT PRIMARY KEY, a INT DEFAULT 'X');", "column:main.t.a"),
        ("CREATE TABLE t (id TEXT PRIMARY KEY, a INT DEFAULT 'x' COLLATE NOCASE);", "column:main.t.a"),
        ("CREATE TABLE t (id TEXT PRIMARY KEY ON CONFLICT IGNORE, a INT DEFAULT 'x');", "constraint:main.t:t_pkey"),
        ("CREATE TABLE t (id TEXT PRIMARY KEY, a INT DEFAULT 'x') STRICT;", "props:main.t"),
    ] {
        assert_eq!(ids(&compared(t, db)), [id], "{db}");
    }
    let view = |s: &str| format!("CREATE VIEW v AS SELECT {s};");
    let c = compared(&view("'a OWNER TO b'"), &view("'a OWNER TO c'"));
    assert_eq!(ids(&c), ["view:main.v"]);
    // The text comes back as it was: there is no doubt that it differs.
    assert!(!c.changes[0].maybe_same);
    assert_eq!(ids(&compared("", &view("'a OWNER TO b'"))), ["view:main.v"]);
}

#[test]
fn a_declared_rename_takes_its_triggers() {
    let trigger = |t: &str| {
        format!("CREATE TRIGGER r AFTER UPDATE OF author ON {t} WHEN new.n IS DISTINCT FROM old.n BEGIN UPDATE OR IGNORE {t} SET author = 1 WHERE {t}.n = 1; DELETE FROM {t} WHERE n IN (SELECT author FROM x, {t} JOIN y ON author = {t}.author); INSERT INTO {t} (author) VALUES ('author'); END;")
    };
    let table = |t: &str, more: &str| format!("{more}CREATE TABLE {t} (author, n);\n{}", trigger(t));
    let c = compared(&table("writer", "-- @prior author\n"), &table("author", ""));
    assert_eq!(ids(&c), ["table:main.writer"], "{:?}", c.changes);
    assert!(c.changes[0].rename.as_ref().is_some_and(|r| !r.proposed && r.from == "main.author"));
}

#[test]
fn filters_take_names_without_schema() {
    let sql = "CREATE TABLE a (x); CREATE TABLE ab (x); CREATE TABLE b (x); CREATE INDEX i ON b (x); CREATE VIEW av AS SELECT 1;";
    let left = |more: &str| {
        let ds = datasource(more);
        let s = prepare_db(&read(sql), &options(&ds));
        s.tables.into_keys().chain(s.opaque.into_iter().filter_map(|o| o.name)).map(|q| q.name).collect::<Vec<_>>()
    };
    assert_eq!(left(", include: ['a*'], exclude: [ab]"), ["a", "av"]);
    assert_eq!(left(", exclude: ['a*']"), ["b"]);
}

/// A Project with this text, imported from `db`.
fn synced(project: &str, db: &str, base: bool) -> (Schema, String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("schema/main")).unwrap();
    std::fs::write(dir.path().join("open-schema.yaml"), "name: x\ndialect: sqlite\n").unwrap();
    std::fs::write(dir.path().join("schema/main/t.sql"), project).unwrap();
    let project = Project::open(dir.path()).unwrap();
    let ds = datasource("");
    let o = options(&ds);
    let db = read(db);
    let first = open_schema_core::compare::Baseline { project: prepare_db(&project.schema, &o), db: prepare_db(&project.schema, &o) };
    let cmp = compare(&project.schema, &db, base.then_some(&first), &o).unwrap();
    let choice = SyncChoice { import: cmp.changes.iter().map(|c| c.id.clone()).collect(), ..SyncChoice::default() };
    let ops = sync_ops(&project.schema, &prepare_db(&db, &o), &cmp, &choice).unwrap();
    let mut session = Session::new(project);
    session.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    session.save().unwrap();
    let again = Project::open(dir.path()).unwrap().schema;
    let cmp = compare(&again, &db, None, &o).unwrap();
    assert!(cmp.changes.iter().all(|c| c.rename.is_some()), "{:?}", cmp.changes);
    let text = again.tables.values().map(|t| Dialect::Sqlite.language().unwrap().write_table(t)).collect();
    (again, text)
}

#[test]
fn sync_keeps_the_comments_of_the_project() {
    let project = "-- @comment The table.\nCREATE TABLE t (\n  -- @comment The key.\n  id INTEGER PRIMARY KEY,\n  -- @comment Two\n  -- @comment lines.\n  a TEXT,\n  -- @comment Goes away.\n  gone INT\n);";
    // What the database says in its own comments is not read.
    let (_, text) = synced(project, "CREATE TABLE t (\n  -- @comment other\n  id INTEGER PRIMARY KEY, a VARCHAR(9), b);", false);
    assert_eq!(text, "-- @comment The table.\nCREATE TABLE t (\n  -- @comment The key.\n  id INTEGER,\n  -- @comment Two\n  -- @comment lines.\n  a VARCHAR(9),\n  b,\n  CONSTRAINT t_pkey PRIMARY KEY (id)\n);\n");
    // A confirmed rename, of a column and of a table, takes them along.
    let (_, text) = synced(project, "CREATE TABLE t (id INTEGER PRIMARY KEY, renamed TEXT, gone INT);", true);
    assert!(text.contains("  -- @comment Two\n  -- @comment lines.\n  -- @prior a\n  renamed TEXT"), "{text}");
    let (s, text) = synced(project, "CREATE TABLE u (id INTEGER PRIMARY KEY, a TEXT, gone INT);", true);
    assert!(s.tables.contains_key(&q("u")) && text.contains("-- @comment The table.") && text.contains("-- @comment The key."), "{text}");
}

#[test]
fn an_import_keeps_everything() {
    let (s, text) = synced("", LIBRARY, false);
    assert_eq!((s.tables.len(), s.opaque.len()), (3, 5), "{text}");
    // A primary key that may be NULL stays so.
    assert!(text.contains("  isbn VARCHAR(13),\n") || text.contains("  isbn varchar(13),\n"), "{text}");
}

#[test]
fn lint_has_only_the_rules_that_make_sense() {
    let mut long = "CREATE TABLE \"select\" (id serial PRIMARY KEY, \"group\" nonsense); CREATE TABLE no_key (a, b); CREATE INDEX i1 ON no_key (a); CREATE INDEX i2 ON no_key (a, b); CREATE INDEX i3 ON no_key (a DESC); CREATE INDEX i4 ON no_key (a) WHERE a > 1; CREATE UNIQUE INDEX i5 ON no_key (a);".to_string();
    long += &format!("CREATE TABLE {} (id INTEGER PRIMARY KEY, a TEXT REFERENCES \"select\", b REFERENCES missing (x));", "n".repeat(30));
    long += "-- @prior old\nCREATE TABLE now (id INTEGER PRIMARY KEY); CREATE VIEW v AS SELECT 1 FROM now n, OLD; CREATE VIEW w AS SELECT old FROM now;";
    let found: Vec<(String, String)> = {
        let mut s = read_any(&long);
        s.table_sources.clear();
        lint(&s, &Config { dialect: Dialect::Sqlite, ..Config::new("x") }).into_iter().filter(|i| i.code != "no-comment").map(|i| (i.code, i.object.unwrap_or_default().replace(&"n".repeat(30), "N"))).collect()
    };
    let found: Vec<(&str, &str)> = found.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut want = [
        ("fk-without-index", "main.N.N_a_fkey"), ("fk-without-index", "main.N.N_b_fkey"), ("missing-reference", "main.N.N_b_fkey"),
        ("no-primary-key", "main.no_key"), ("redundant-index", "main.no_key.i1"), ("stale-reference", "main.v"),
    ];
    let mut found = found;
    found.sort();
    want.sort();
    assert_eq!(found, want);
}

fn read_any(sql: &str) -> Schema {
    Dialect::Sqlite.language().unwrap().read("f.sql", sql).unwrap().0
}

#[test]
fn views_and_triggers_are_uses() {
    let s = read(LIBRARY);
    let uses = |t: &str| usages(&s, &BTreeMap::new(), &q(t), None).into_iter().map(|u| (u.kind, u.object)).collect::<Vec<_>>();
    assert!(uses("copy").contains(&("view".into(), "main.shelf".into())), "{:?}", uses("copy"));
    // Names are the same whatever the case of their letters: the view says `book`.
    assert!(uses("Book").contains(&("view".into(), "main.cheap_book".into())), "{:?}", uses("Book"));
    assert!(uses("Book").iter().any(|(k, _)| k == "trigger") && uses("Book").contains(&("fk-in".into(), "main.copy".into())), "{:?}", uses("Book"));
}

#[test]
fn the_whole_script_makes_the_same_database() {
    let s = read(&format!("-- @comment kept\n-- @note left out\nCREATE TABLE noted (a, b);\n-- @note left out\nCREATE INDEX nx ON noted (a);\n{LIBRARY}"));
    let script = open_schema_core::ddl::full_script(&s).unwrap().join("\n\n");
    assert!(script.contains("-- @comment kept") && !script.contains("left out"), "{script}");
    let made = |sql: &str| {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(sql).unwrap_or_else(|e| panic!("{e}\n{sql}"));
        let mut st = db.prepare("SELECT sql || ';' FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'book_search_%'").unwrap();
        st.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap().join("\n")
    };
    let c = compared(&made(&script), &made(LIBRARY));
    assert_eq!(ids(&c), ["table:main.noted"], "{:?}", c.changes);
}

/// The database after `alter`, as SQLite gives it back.
fn altered(sql: &str, alter: &str) -> Schema {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(sql).unwrap();
    db.execute_batch(alter).unwrap();
    let mut st = db.prepare("SELECT sql || ';' FROM sqlite_schema WHERE sql IS NOT NULL").unwrap();
    read(&st.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap().join("\n"))
}

#[test]
fn a_constraint_without_a_name_is_the_same_after_a_rename() {
    const DB: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INT CHECK (a > 0) REFERENCES t, b UNIQUE, CHECK (b > 1), CHECK (b > 1));
        CREATE TABLE r (t_id REFERENCES t);";
    let written = |sql: &str| -> String { read(sql).tables.values().map(|t| Dialect::Sqlite.language().unwrap().write_table(t)).collect() };
    let names = written(DB);
    assert!(names.contains("CONSTRAINT t_a_check"), "{names}");
    // The names of the import stay in the Project, or it has none either; the rename is done, or only declared.
    let table = |s: &str| s.replace("TABLE t ", "TABLE u ").replace("REFERENCES t", "REFERENCES u");
    let column = |s: &str| s.replace("a INT", "c INT").replace("(a", "(c");
    for (project, alter) in [
        (table(&names), "ALTER TABLE t RENAME TO u"),
        (column(&names), "ALTER TABLE t RENAME COLUMN a TO c"),
        (table(DB).replace("CREATE TABLE u", "-- @prior t\nCREATE TABLE u"), ""),
        (column(DB).replace("(id INTEGER PRIMARY KEY,", "(id INTEGER PRIMARY KEY,\n-- @prior a\n"), ""),
    ] {
        let (project, mut db) = (read(&project), altered(DB, alter));
        let differences = |db: &Schema| compare(&project, db, None, &options(&datasource(""))).unwrap().changes;
        assert!(differences(&db).iter().any(|c| c.rename.is_none()), "{alter}");
        follow_names(&project, &mut db);
        assert!(differences(&db).iter().all(|c| c.rename.is_some()), "{alter}: {:?}", differences(&db));
    }
    // One that is not the same stays a difference.
    let mut db = read("CREATE TABLE u (id INTEGER PRIMARY KEY, a INT CHECK (a > 5));");
    let project = read("CREATE TABLE u (id INTEGER, a INT, CONSTRAINT t_pkey PRIMARY KEY (id), CONSTRAINT t_a_check CHECK (a > 0));");
    follow_names(&project, &mut db);
    assert_eq!(ids(&compare(&project, &db, None, &options(&datasource(""))).unwrap()), ["constraint:main.u:t_a_check", "constraint:main.u:u_a_check"]);
}

#[test]
fn an_import_renames_what_is_already_there() {
    use open_schema_core::import::plan::{plan, Resolution};
    use open_schema_core::ops::ModelOp;
    let sql = "CREATE TABLE T (id INTEGER PRIMARY KEY, a REFERENCES t); CREATE INDEX i ON t (a); CREATE TRIGGER r AFTER INSERT ON t BEGIN DELETE FROM t WHERE t.a = 1; END;";
    let p = plan(&read(sql), sql, &[("main.T".to_string(), Resolution::Rename)].into(), None).unwrap();
    let Op::Model(ModelOp::CreateTable { table }) = &p.ops[0] else { panic!("{:?}", p.ops) };
    assert_eq!(table.indexes[0].definition, "CREATE INDEX T_imported_i ON T_imported (a)");
    let Op::Model(ModelOp::AddObjects { sql }) = &p.ops[1] else { panic!("{:?}", p.ops) };
    assert!(sql.contains("ON T_imported BEGIN DELETE FROM T_imported WHERE T_imported.a = 1"), "{sql}");
}
