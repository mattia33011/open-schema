//! The plan for SQLite, run on a real one: what it leaves out is what still differs afterwards.

use open_schema_core::compare::{compare, follow_names, CompareOptions, Comparison};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_core::model::*;
use open_schema_core::plan::{plan, script, Phase, Plan, PlanOptions};
use rusqlite::Connection;

const LIBRARY: &str = include_str!("../../../fixtures/library.sql");
const REBUILD: &str = "SQLite has to rebuild the table for this change: this version does not do it yet";

fn read(sql: &str) -> Schema {
    let (s, issues) = Dialect::Sqlite.language().unwrap().read("schema/main/f.sql", sql).unwrap_or_else(|e| panic!("{e}\n{sql}"));
    assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
    s
}

fn datasource() -> Datasource {
    Datasources::parse("datasources: [{id: x, dialect: sqlite, path: ~/x.db}]").unwrap().datasources.remove(0)
}

fn made(sql: &str) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(sql).unwrap_or_else(|e| panic!("{e}\n{sql}"));
    db
}

fn current(db: &Connection, project: &Schema) -> Schema {
    let mut st = db.prepare("SELECT sql || ';' FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'book_search_%'").unwrap();
    let sql = st.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap().join("\n");
    let mut s = read(&sql);
    follow_names(project, &mut s);
    s
}

fn differences(project: &Schema, db: &Schema) -> Comparison {
    compare(project, db, None, &CompareOptions { ds: &datasource(), manage_grants: true, ignore: vec![], lint_errors: Default::default() }).unwrap()
}

fn planned(project: &Schema, db: &Schema, version: Option<&str>) -> Plan {
    let (ds, cmp) = (datasource(), differences(project, db));
    let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    plan(project, db, &cmp, &ids, &PlanOptions::default(), &CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() }, version).unwrap()
}

/// Runs the plan on `db`: what was left out, with why, is exactly what is still different.
fn applied(db: &Connection, project: &str, version: Option<&str>) -> Plan {
    let project = read(project);
    let p = planned(&project, &current(db, &project), version);
    assert!(p.steps.iter().all(|s| !s.sql.contains("-- @") && s.item.is_some() == (s.phase == Phase::Inside)), "{p:?}");
    let of = |phase: Phase| p.steps.iter().filter(|s| s.phase == phase).map(|s| s.sql.as_str()).collect::<Vec<_>>();
    let text = of(Phase::Inside);
    db.execute_batch(&format!("{}BEGIN;{}COMMIT;{}", of(Phase::Before).join(""), text.join("\n"), of(Phase::After).join(""))).unwrap_or_else(|e| panic!("{e}\n{text:#?}"));
    let left: Vec<String> = differences(&project, &current(db, &project)).changes.into_iter().map(|c| c.id).collect();
    let mut out: Vec<&String> = p.excluded.iter().map(|(id, _)| id).collect();
    out.sort();
    assert_eq!(left.iter().collect::<Vec<_>>(), out, "{text:#?}");
    p
}

/// `(before, after, left out by the oldest version, left out by this one)`; every table may have rows.
#[test]
fn what_is_done_in_place_and_what_is_left_out() {
    let c = "CREATE TABLE p (id INTEGER PRIMARY KEY); ";
    for (before, after, old, new) in [
        ("", "CREATE TABLE a (x INT); CREATE UNIQUE INDEX i ON a (x); CREATE VIEW v AS SELECT x FROM a; CREATE TRIGGER r AFTER INSERT ON a BEGIN SELECT x FROM v; END;", "", ""),
        ("CREATE TABLE a (x INT); CREATE INDEX i ON a (x);", "", "", ""),
        ("CREATE TABLE a (x INT); CREATE INDEX i ON a (x);", "CREATE TABLE a (x INT); CREATE INDEX i ON a (x DESC); CREATE INDEX j ON a (x);", "", ""),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, b TEXT DEFAULT 'it''s', c INT DEFAULT -1 NOT NULL, d AS (x + 1), e TEXT COLLATE NOCASE);", "", ""),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, b DEFAULT CURRENT_TIMESTAMP, c DEFAULT (1 + 1), d AS (x) STORED);", "column:main.a.b column:main.a.c column:main.a.d", "column:main.a.b column:main.a.c column:main.a.d"),
        // What needs a column that is left out is left out too.
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, b DEFAULT (1 + 1), c AS (b + 1)); CREATE INDEX i ON a (b); CREATE VIEW v AS SELECT b FROM a;", "column:main.a.b column:main.a.c index:main.a:i view:main.v", "column:main.a.b column:main.a.c index:main.a:i view:main.v"),
        ("CREATE TABLE a (x INT, y INT, z INT); CREATE INDEX i ON a (y);", "CREATE TABLE a (z INT);", "", ""),
        ("CREATE TABLE a (x INT UNIQUE, y INT);", "CREATE TABLE a (y INT);", "column:main.a.x constraint:main.a:a_x_key", "column:main.a.x constraint:main.a:a_x_key"),
        ("CREATE TABLE a (x INT, y INT);", "CREATE TABLE a (x TEXT, y INT DEFAULT 3);", "column:main.a.x column:main.a.y", "column:main.a.x column:main.a.y"),
        ("CREATE TABLE a (x INT, y INT) STRICT;", "CREATE TABLE a (x INT, y INT);", "props:main.a", "props:main.a"),
        ("CREATE TABLE a (x INT, y INT);", "CREATE TABLE a (x INT NOT NULL ON CONFLICT IGNORE, y INT);", "column:main.a.x", ""),
        ("CREATE TABLE a (x INT NOT NULL, y INT);", "CREATE TABLE a (x INT, y INT);", "column:main.a.x", ""),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, CONSTRAINT k CHECK (x > 0));", "constraint:main.a:k", ""),
        ("CREATE TABLE a (x INT, CONSTRAINT k CHECK (x > 0));", "CREATE TABLE a (x INT, CONSTRAINT k CHECK (x > 1));", "constraint:main.a:k", ""),
        ("CREATE TABLE a (x INT, y INT, CONSTRAINT k CHECK (x > 0));", "CREATE TABLE a (y INT);", "column:main.a.x constraint:main.a:k", ""),
        // SQLite may not know the name.
        ("CREATE TABLE a (x INT CHECK (x > 0));", "CREATE TABLE a (x INT);", "constraint:main.a:a_x_check", "constraint:main.a:a_x_check"),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, UNIQUE (x), PRIMARY KEY (x));", "constraint:main.a:a_pkey constraint:main.a:a_x_key", "constraint:main.a:a_pkey constraint:main.a:a_x_key"),
        // The trigger of today reads the column: both stay.
        ("CREATE TABLE a (x INT, y INT); CREATE TRIGGER r AFTER INSERT ON a BEGIN UPDATE a SET x = 1 WHERE y = 2; END;", "CREATE TABLE a (x INT, z DEFAULT (1 + 1)); CREATE TRIGGER r AFTER INSERT ON a BEGIN UPDATE a SET x = 1 WHERE z = 2; END;", "column:main.a.y column:main.a.z trigger:main.a", "column:main.a.y column:main.a.z trigger:main.a"),
        // Perhaps a rename: nothing new can count on the column.
        ("CREATE TABLE a (x INT, y TEXT);", "CREATE TABLE a (x INT, \"z\" TEXT, CONSTRAINT k CHECK (\"z\" <> 7));", "column:main.a.y constraint:main.a:k", "column:main.a.y constraint:main.a:k"),
        // A foreign key comes only with its column.
        (&format!("{c}CREATE TABLE a (x INT);"), &format!("{c}CREATE TABLE a (x INT, \"p id\" INT, CONSTRAINT k FOREIGN KEY (\"p id\") REFERENCES p (id) ON DELETE CASCADE);"), "", ""),
        (&format!("{c}CREATE TABLE a (x INT);"), &format!("{c}CREATE TABLE a (x INT, p INT DEFAULT 1 REFERENCES p, FOREIGN KEY (x) REFERENCES p);"), "fk:main.a:a_p_fkey fk:main.a:a_x_fkey", "fk:main.a:a_p_fkey fk:main.a:a_x_fkey"),
        (&format!("{c}CREATE TABLE a (x INT, CONSTRAINT k FOREIGN KEY (x) REFERENCES p);"), &format!("{c}CREATE TABLE a (x INT);"), "fk:main.a:k", ""),
        // Dropping it would delete the rows of `a`.
        (&format!("{c}CREATE TABLE a (x INT CONSTRAINT k REFERENCES p (id) ON DELETE CASCADE);"), "CREATE TABLE a (x INT);", "fk:main.a:k table:main.p", ""),
        (&format!("{c}CREATE TABLE a (x INT REFERENCES p);"), "", "", ""),
        // A trigger of a view that is made again comes back.
        ("CREATE VIEW v AS SELECT 1 AS a; CREATE TRIGGER r INSTEAD OF INSERT ON v BEGIN SELECT 1; END;", "CREATE VIEW v AS SELECT 2 AS a; CREATE TRIGGER r INSTEAD OF INSERT ON v BEGIN SELECT 1; END;", "", ""),
        ("CREATE TABLE a (x); CREATE TRIGGER r AFTER INSERT ON a BEGIN SELECT 1; END; CREATE TRIGGER s AFTER INSERT ON a BEGIN SELECT 1; END;", "CREATE TABLE a (x); CREATE TRIGGER r AFTER INSERT ON a BEGIN SELECT 2; END; CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; END;", "", ""),
        ("CREATE VIRTUAL TABLE book_search USING fts5(a);", "CREATE VIRTUAL TABLE book_search USING fts5(a, b);", "table-text:main.book_search", "table-text:main.book_search"),
        ("CREATE VIRTUAL TABLE book_search USING fts5(a);", "", "", ""),
        ("", LIBRARY, "", ""),
        (LIBRARY, "", "", ""),
    ] {
        for (version, left) in [(None, old), (Some(rusqlite::version()), new)] {
            let p = applied(&made(before), after, version);
            let mut out: Vec<&str> = p.excluded.iter().map(|(id, _)| id.as_str()).collect();
            out.sort();
            assert_eq!(out.join(" "), left, "{version:?}\n{before}\n{after}\n{:?}", p.excluded);
        }
    }
}

#[test]
fn a_rename_keeps_the_rows() {
    const DB: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INT CHECK (a > 0), b TEXT); CREATE INDEX i ON t (a) WHERE a > 1;
        CREATE TABLE c (t_id INT REFERENCES t (id)); CREATE VIEW v AS SELECT a FROM t;
        CREATE TRIGGER r AFTER INSERT ON t BEGIN UPDATE t SET b = 'x' WHERE a = new.a; END;";
    let table = DB.replace("CREATE TABLE t ", "-- @prior t\nCREATE TABLE T2 ").replace(" ON t ", " ON T2 ").replace("REFERENCES t ", "REFERENCES T2 ").replace("FROM t;", "FROM T2;").replace("UPDATE t ", "UPDATE T2 ");
    let both = table.replace("a INT", "\n-- @prior a\n\"a b\" INT").replace("(a > 0)", "(\"a b\" > 0)").replace("(a) WHERE a", "(\"a b\") WHERE \"a b\"").replace("SELECT a ", "SELECT \"a b\" ").replace("a = new.a", "\"a b\" = new.\"a b\"");
    // Only the case of the letters.
    let letters = table.replace("T2", "T");
    for project in [&table, &both, &letters] {
        for version in [None, Some(rusqlite::version())] {
            let db = made(DB);
            db.execute_batch("INSERT INTO t VALUES (1, 5, NULL); INSERT INTO c VALUES (1);").unwrap();
            let p = applied(&db, project, version);
            assert!(p.excluded.is_empty() && p.steps.iter().all(|s| !s.destructive), "{p:?}");
            let name = if project == &letters { "T" } else { "T2" };
            let row: (i64, i64, String) = db.query_row(&format!("SELECT * FROM {name} JOIN c ON t_id = id"), [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
            assert_eq!(row, (1, 5, "x".into()));
        }
    }
}

#[test]
fn what_deletes_data_or_may_fail_is_said_with_its_count() {
    let db = made("CREATE TABLE t (a INT, b INT, c INT); CREATE TABLE gone (x); INSERT INTO t VALUES (1, NULL, NULL), (2, 3, NULL); INSERT INTO gone VALUES (1);");
    let project = read("-- @prior t\nCREATE TABLE u (a INT NOT NULL,\n-- @prior c\nd INT NOT NULL, e INT NOT NULL);");
    let p = planned(&project, &current(&db, &project), Some(rusqlite::version()));
    let found: Vec<(&str, bool, i64)> = p.steps.iter().filter_map(|s| Some((s.sql.as_str(), s.destructive, db.query_row(&s.impact.as_ref()?.sql, [], |r| r.get(0)).unwrap()))).collect();
    assert_eq!(
        found,
        [
            ("DROP TABLE gone;", true, 1),
            ("ALTER TABLE u ALTER COLUMN a SET NOT NULL;", false, 0),
            ("ALTER TABLE u ALTER COLUMN d SET NOT NULL;", false, 2),
            ("ALTER TABLE u ADD COLUMN e INT NOT NULL;", false, 2),
            ("ALTER TABLE u DROP COLUMN b;", true, 1),
        ]
    );
    let text = script(&p, "x", &PlanOptions::default());
    assert!(text.contains("DESTRUCTIVE: Drops the table") && !text.contains("@prior"), "{text}");
    let p = planned(&project, &current(&db, &project), Some("3.52.9"));
    assert!(p.excluded.iter().all(|(_, why)| why == REBUILD) && p.excluded.len() == 2, "{:?}", p.excluded);
}

/// A part chosen alone waits for what it needs.
#[test]
fn a_table_that_is_still_referred_to_is_not_dropped() {
    let db = made("CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE a (x INT CONSTRAINT k REFERENCES p (id) ON DELETE CASCADE);");
    let project = read("CREATE TABLE a (x INT);");
    let now = current(&db, &project);
    let (ds, cmp) = (datasource(), differences(&project, &now));
    let p = plan(&project, &now, &cmp, &["table:main.p".into()], &PlanOptions::default(), &CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() }, Some(rusqlite::version())).unwrap();
    assert!(p.steps.is_empty(), "{p:?}");
    assert_eq!(p.excluded, [("table:main.p".to_string(), "The foreign key k of main.a still uses it".to_string())]);
}
