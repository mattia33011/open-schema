//! The plan for SQLite, run on a real one: what it leaves out is what still differs afterwards.

use open_schema_core::compare::{compare, follow_names, CompareOptions, Comparison};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_core::model::*;
use open_schema_core::plan::{plan, script, Phase, Plan, PlanOptions};
use rusqlite::Connection;

const LIBRARY: &str = include_str!("../../../fixtures/library.sql");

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

fn run(db: &Connection, p: &Plan, phase: Phase) -> Result<(), String> {
    p.steps.iter().filter(|s| s.phase == phase).try_for_each(|s| db.execute_batch(&s.sql).map_err(|e| format!("{e}\n{}", s.sql)))
}

fn number(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap_or_else(|e| panic!("{e}\n{sql}"))
}

/// The verifications that fail.
fn failing(db: &Connection, p: &Plan) -> Vec<String> {
    p.verifications.iter().filter(|v| db.query_row(&v.sql, [], |r| r.get::<_, i64>(0)).map_err(|e| eprintln!("{e}")) != Ok(0)).map(|v| v.what.clone()).collect()
}

/// Runs the plan on `db`: what was left out, with why, is exactly what is still different.
fn applied(db: &Connection, project: &str, version: Option<&str>) -> Plan {
    let project = read(project);
    let p = planned(&project, &current(db, &project), version);
    assert!(p.steps.iter().all(|s| !s.sql.contains("-- @") && (s.phase == Phase::Inside || s.item.is_none())), "{p:?}");
    let text: Vec<&str> = p.steps.iter().map(|s| s.sql.as_str()).collect();
    let all = || {
        run(db, &p, Phase::Before)?;
        db.execute_batch("BEGIN").unwrap();
        run(db, &p, Phase::Inside)
    };
    all().unwrap_or_else(|e| panic!("{e}\n{text:#?}"));
    assert_eq!(failing(db, &p), Vec::<String>::new(), "{text:#?}");
    db.execute_batch("COMMIT").unwrap();
    run(db, &p, Phase::After).unwrap();
    assert_eq!(number(db, "SELECT count(*) FROM sqlite_temp_schema"), 0);
    let left: Vec<String> = differences(&project, &current(db, &project)).changes.into_iter().map(|c| c.id).collect();
    let mut out: Vec<&String> = p.excluded.iter().map(|(id, _)| id).collect();
    out.sort();
    assert_eq!(left.iter().collect::<Vec<_>>(), out, "{text:#?}");
    p
}

/// `(before, after, tables the oldest version rebuilds, tables this one rebuilds)`, and `!` with what is left out.
#[test]
fn what_is_done_in_place_and_what_needs_a_rebuild() {
    let c = "CREATE TABLE p (id INTEGER PRIMARY KEY); ";
    for (before, after, old, new) in [
        ("", "CREATE TABLE a (x INT); CREATE UNIQUE INDEX i ON a (x); CREATE VIEW v AS SELECT x FROM a; CREATE TRIGGER r AFTER INSERT ON a BEGIN SELECT x FROM v; END;", "", ""),
        ("CREATE TABLE a (x INT); CREATE INDEX i ON a (x);", "", "", ""),
        ("CREATE TABLE a (x INT); CREATE INDEX i ON a (x);", "CREATE TABLE a (x INT); CREATE INDEX i ON a (x DESC); CREATE INDEX j ON a (x);", "", ""),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, b TEXT DEFAULT 'it''s', c INT DEFAULT -1 NOT NULL, d AS (x + 1), e TEXT COLLATE NOCASE);", "", ""),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, b DEFAULT CURRENT_TIMESTAMP, c DEFAULT (1 + 1), d AS (x) STORED);", "main.a", "main.a"),
        // What needs the new column comes after the rebuild.
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, b DEFAULT (1 + 1), c AS (b + 1)); CREATE INDEX i ON a (b); CREATE VIEW v AS SELECT b FROM a;", "main.a", "main.a"),
        ("CREATE TABLE a (x INT, y INT, z INT); CREATE INDEX i ON a (y);", "CREATE TABLE a (z INT);", "", ""),
        ("CREATE TABLE a (x INT UNIQUE, y INT);", "CREATE TABLE a (y INT);", "main.a", "main.a"),
        ("CREATE TABLE a (x INT, y INT);", "CREATE TABLE a (x TEXT, y INT DEFAULT 3);", "main.a", "main.a"),
        ("CREATE TABLE a (x INT, y INT) STRICT;", "CREATE TABLE a (x INT, y INT);", "main.a", "main.a"),
        ("CREATE TABLE a (x INT, y INT);", "CREATE TABLE a (x INT NOT NULL ON CONFLICT IGNORE, y INT);", "main.a", ""),
        ("CREATE TABLE a (x INT NOT NULL, y INT);", "CREATE TABLE a (x INT, y INT);", "main.a", ""),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, CONSTRAINT k CHECK (x > 0));", "main.a", ""),
        ("CREATE TABLE a (x INT, CONSTRAINT k CHECK (x > 0));", "CREATE TABLE a (x INT, CONSTRAINT k CHECK (x > 1));", "main.a", ""),
        ("CREATE TABLE a (x INT, y INT, CONSTRAINT k CHECK (x > 0));", "CREATE TABLE a (y INT);", "main.a", ""),
        // SQLite may not know the name.
        ("CREATE TABLE a (x INT CHECK (x > 0));", "CREATE TABLE a (x INT);", "main.a", "main.a"),
        ("CREATE TABLE a (x INT);", "CREATE TABLE a (x INT, UNIQUE (x), PRIMARY KEY (x));", "main.a", "main.a"),
        // The trigger of today reads the column that goes.
        ("CREATE TABLE a (x INT, y INT); CREATE TRIGGER r AFTER INSERT ON a BEGIN UPDATE a SET x = 1 WHERE y = 2; END;", "CREATE TABLE a (x INT, z DEFAULT (1 + 1)); CREATE TRIGGER r AFTER INSERT ON a BEGIN UPDATE a SET x = 1 WHERE z = 2; END;", "main.a", "main.a"),
        // Perhaps a rename: nothing new can count on the column.
        ("CREATE TABLE a (x INT, y TEXT);", "CREATE TABLE a (x INT, \"z\" TEXT, CONSTRAINT k CHECK (\"z\" <> 7));", "!column:main.a.y !constraint:main.a:k", "!column:main.a.y !constraint:main.a:k"),
        // In place, a foreign key comes only with its column.
        (&format!("{c}CREATE TABLE a (x INT);"), &format!("{c}CREATE TABLE a (x INT, \"p id\" INT, CONSTRAINT k FOREIGN KEY (\"p id\") REFERENCES p (id) ON DELETE CASCADE);"), "", ""),
        (&format!("{c}CREATE TABLE a (x INT);"), &format!("{c}CREATE TABLE a (x INT, p INT DEFAULT 5 REFERENCES p, FOREIGN KEY (x) REFERENCES p);"), "main.a", "main.a"),
        (&format!("{c}CREATE TABLE a (x INT, CONSTRAINT k FOREIGN KEY (x) REFERENCES p);"), &format!("{c}CREATE TABLE a (x INT);"), "main.a", ""),
        // Dropping it would delete the rows of `a`.
        (&format!("{c}CREATE TABLE a (x INT CONSTRAINT k REFERENCES p (id) ON DELETE CASCADE);"), "CREATE TABLE a (x INT);", "main.a", ""),
        (&format!("{c}CREATE TABLE a (x INT REFERENCES p);"), "", "", ""),
        // A trigger of a view that is made again comes back.
        ("CREATE VIEW v AS SELECT 1 AS a; CREATE TRIGGER r INSTEAD OF INSERT ON v BEGIN SELECT 1; END;", "CREATE VIEW v AS SELECT 2 AS a; CREATE TRIGGER r INSTEAD OF INSERT ON v BEGIN SELECT 1; END;", "", ""),
        ("CREATE TABLE a (x); CREATE TRIGGER r AFTER INSERT ON a BEGIN SELECT 1; END; CREATE TRIGGER s AFTER INSERT ON a BEGIN SELECT 1; END;", "CREATE TABLE a (x); CREATE TRIGGER r AFTER INSERT ON a BEGIN SELECT 2; END; CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; END;", "", ""),
        ("CREATE VIRTUAL TABLE book_search USING fts5(a);", "CREATE VIRTUAL TABLE book_search USING fts5(a, b);", "!table-text:main.book_search", "!table-text:main.book_search"),
        ("CREATE VIRTUAL TABLE book_search USING fts5(a);", "", "", ""),
        ("", LIBRARY, "", ""),
        (LIBRARY, "", "", ""),
    ] {
        for (version, expected) in [(None, old), (Some(rusqlite::version()), new)] {
            let db = made(before);
            // A row in each table that takes it.
            for t in read(before).tables.values() {
                let columns: Vec<String> = t.columns.iter().filter(|c| c.generated.is_none()).map(|c| format!("\"{}\"", c.name)).collect();
                let _ = db.execute(&format!("INSERT INTO \"{}\" ({}) VALUES ({})", t.name.name, columns.join(", "), vec!["5"; columns.len()].join(", ")), []);
            }
            let p = applied(&db, after, version);
            let mut out: Vec<String> = p.rebuilds.iter().map(|r| r.item.trim_start_matches("table:").to_string()).chain(p.excluded.iter().map(|(id, _)| format!("!{id}"))).collect();
            out.sort_by_key(|x| (x.starts_with('!'), x.clone()));
            assert_eq!(out.join(" "), expected, "{version:?}\n{before}\n{after}\n{:?}", p.excluded);
            assert!(p.excluded.iter().all(|(_, why)| !why.is_empty()));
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
    let found: Vec<(&str, i64)> = p.steps.iter().filter_map(|s| Some((s.sql.as_str(), number(&db, &s.impact.as_ref().filter(|_| s.destructive)?.sql)))).collect();
    assert_eq!(found, [("DROP TABLE gone;", 1), ("ALTER TABLE u DROP COLUMN b;", 1)]);
    assert_eq!(p.steps.iter().filter(|s| s.destructive).count(), 2);
    let stops: Vec<(&str, &str, i64)> = p.checks.iter().map(|c| (c.step.as_str(), c.message.as_str(), number(&db, &c.sql))).collect();
    assert_eq!(
        stops,
        [
            ("ALTER TABLE u ALTER COLUMN a SET NOT NULL;", "{n} rows of t with NULL in a", 0),
            ("ALTER TABLE u ALTER COLUMN d SET NOT NULL;", "{n} rows of t with NULL in c", 2),
            ("ALTER TABLE u ADD COLUMN e INT NOT NULL;", "{n} rows of t without a value for the new column e", 2),
        ]
    );
    assert!(p.checks.iter().all(|c| c.blocks) && p.backup);
    let text = script(&p, "x", &PlanOptions::default());
    assert!(text.contains("DESTRUCTIVE: Drops the table") && !text.contains("@prior"), "{text}");
    let p = planned(&project, &current(&db, &project), Some("3.52.9"));
    let lost: Vec<(&str, i64)> = p.steps.iter().filter(|s| s.destructive && s.sql.starts_with("INSERT")).map(|s| (s.note.as_deref().unwrap(), number(&db, &s.impact.as_ref().unwrap().sql))).collect();
    assert_eq!(lost, [("Without the columns b: their data is lost", 1)]);
    assert!(p.checks.len() == 3 && p.checks.iter().all(|c| c.step.starts_with("INSERT OR ABORT INTO u")), "{p:?}");
    assert_eq!((number(&db, &p.rebuilds[0].count), p.rebuilds[0].was.name.as_str()), (2, "t"));
    assert_eq!(p.rebuilds[0].items, ["column:main.u.a", "column:main.u.b", "column:main.u.d", "column:main.u.e"]);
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

#[test]
fn a_column_in_use_is_not_dropped() {
    let db = made("CREATE TABLE p (id INT UNIQUE, k INT UNIQUE); CREATE TABLE a (x INT UNIQUE, p INT CONSTRAINT f REFERENCES p (k)); CREATE INDEX i ON a (p);");
    let project = read("CREATE TABLE p (id INT UNIQUE); CREATE TABLE a (z INT);");
    let now = current(&db, &project);
    let (ds, cmp) = (datasource(), differences(&project, &now));
    let why = |ids: &[&str]| {
        let ids: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        let co = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() };
        let p = plan(&project, &now, &cmp, &ids, &PlanOptions::default(), &co, Some(rusqlite::version())).unwrap();
        assert_eq!(p.steps.is_empty(), p.excluded.len() == ids.len(), "{p:?}");
        p.excluded.into_iter().map(|(id, why)| format!("{id}: {why}")).collect::<Vec<_>>()
    };
    assert_eq!(why(&["column:main.a.x"]), ["column:main.a.x: a_x_key still uses it"]);
    assert_eq!(why(&["column:main.a.p"]), ["column:main.a.p: f still uses it"]);
    assert_eq!(why(&["column:main.a.p", "fk:main.a:f"]), ["column:main.a.p: i still uses it"]);
    assert_eq!(why(&["column:main.p.k", "constraint:main.p:p_k_key"]), ["column:main.p.k: f (main.a) still uses it"]);
    assert_eq!(why(&["column:main.a.p", "fk:main.a:f", "index:main.a:i", "column:main.p.k", "constraint:main.p:p_k_key"]), Vec::<String>::new());
}

/// The rows the plan counts, without the ones that are none: whether they block, and the message.
fn counted(db: &Connection, p: &Plan) -> Vec<(bool, String)> {
    p.checks.iter().filter_map(|c| Some((c.blocks, number(db, &c.sql))).filter(|(_, n)| *n > 0).map(|(b, n)| (b, c.message.replace("{n}", &n.to_string())))).collect()
}

/// Every kind of value, from every type to every other: the plan says what SQLite then does. Without `-0.0`: SQLite
/// refuses it in an integer column but shows it as `0.0`, so only the copy finds it.
#[test]
fn what_a_new_type_does_to_a_value_is_known_before() {
    use rusqlite::types::Value;
    let values = "7 -3 0 9007199254740993 9223372036854775807 5.0 5.5 1e300 9.3e18 0.1 '7' '007' ' 7' '7 ' '+7' '5.0' '5.5' '1.10' '1e2' '0x10' '' 'a' '7a' '9007199254740993' '99999999999999999999' x'37' x'' NULL";
    let same = |a: &Value, b: &Value, shown: &str| match (a, b) {
        (Value::Integer(i), Value::Real(r)) | (Value::Real(r), Value::Integer(i)) => *r as i128 == i128::from(*i) && r.fract() == 0.0,
        (Value::Integer(i), Value::Text(t)) | (Value::Text(t), Value::Integer(i)) => *t == i.to_string(),
        (Value::Real(r), Value::Text(t)) => t.parse() == Ok(*r),
        // As SQLite writes it.
        (Value::Text(t), Value::Real(r)) => t == shown || (r.fract() == 0.0 && *t == (*r as i128).to_string()),
        _ => a == b,
    };
    let kinds = ["INT", "TEXT", "REAL", "BLOB", "NUMERIC", "", "INTEGER PRIMARY KEY", "INT STRICT", "TEXT STRICT", "REAL STRICT", "BLOB STRICT", "ANY STRICT"];
    let table = |kind: &str| match kind.strip_suffix(" STRICT") {
        Some(kind) => format!("CREATE TABLE t (n INT, a {kind}) STRICT;"),
        None => format!("CREATE TABLE t (n INT, a {kind});"),
    };
    let mut seen = [0; 3];
    for (from, to) in kinds.iter().flat_map(|a| kinds.iter().map(move |b| (*a, *b))).filter(|(a, b)| a != b) {
        for value in values.replace("' 7'", "'_7'").replace("'7 '", "'7_'").split(' ').map(|v| v.replace('_', " ")) {
            let db = made(&table(from));
            if db.execute(&format!("INSERT INTO t VALUES (1, {value})"), []).is_err() {
                continue;
            }
            let read_value = || db.query_row("SELECT a FROM t", [], |r| r.get::<_, Value>(0)).unwrap();
            let (p, was, what) = (planned(&read(&table(to)), &current(&db, &read(&table(to))), None), read_value(), format!("{value} from {from} to {to}"));
            let found = counted(&db, &p);
            db.execute_batch("PRAGMA foreign_keys = OFF; BEGIN").unwrap();
            // Not the triggers and views, that need no rows: only the copy can refuse one.
            let done = run(&db, &p, Phase::Inside);
            let stops = done.is_err() || (was == Value::Null && read_value() != Value::Null);
            assert_eq!(found.iter().any(|f| f.0), stops, "{what}: {found:?} {done:?}");
            if stops {
                seen[0] += 1;
            } else {
                let now = read_value();
                let shown = db.query_row("SELECT CAST(a AS TEXT) FROM t", [], |r| r.get::<_, Option<String>>(0)).ok().flatten().unwrap_or_default();
                assert_eq!(!found.is_empty(), !same(&was, &now, &shown), "{what}: {found:?} {was:?} {now:?}");
                seen[if found.is_empty() { 1 } else { 2 }] += 1;
            }
        }
    }
    assert!(seen.iter().all(|n| *n > 50), "{seen:?}");
}

#[test]
fn rows_that_break_a_constraint_are_counted_before() {
    let rows = "INSERT INTO t VALUES (1, 'x', 1), (2, 'X', 1), (3, 'y', NULL), (3, NULL, 9), (NULL, NULL, 9);";
    let old = format!("CREATE TABLE p (id INTEGER PRIMARY KEY); INSERT INTO p VALUES (1); CREATE TABLE t (a INT, b TEXT, c INT); {rows}");
    let p = "CREATE TABLE p (id INTEGER PRIMARY KEY);";
    for (project, expected) in [
        ("CREATE TABLE t (a INT, b TEXT, c INT NOT NULL);", "1 rows of t with NULL in c"),
        ("CREATE TABLE t (a INT, b TEXT, c INT, d INT NOT NULL);", "5 rows of t without a value for the new column d"),
        ("CREATE TABLE t (a INT, b TEXT, c INT, d INT NOT NULL DEFAULT (1 + 1));", ""),
        ("CREATE TABLE t (a INT CONSTRAINT k UNIQUE, b TEXT, c INT);", "2 rows of t with repeated values in a"),
        ("CREATE TABLE t (a INT, b TEXT, c INT, CONSTRAINT k UNIQUE (a, c));", ""),
        ("CREATE TABLE t (a INT, b TEXT CONSTRAINT k UNIQUE, c INT);", ""),
        ("CREATE TABLE t (a INT, b TEXT COLLATE NOCASE CONSTRAINT k UNIQUE, c INT);", "2 rows of t with repeated values in b"),
        ("CREATE TABLE t (a INT, b TEXT, c INT, CONSTRAINT k CHECK (c < 9));", "2 rows of t against the constraint k"),
        ("CREATE TABLE t (a INT, b TEXT, c INT CONSTRAINT k REFERENCES p (id));", "2 rows of t without a matching row in p"),
        ("CREATE TABLE t (a INT, b TEXT, c INT CONSTRAINT k REFERENCES p);", "2 rows of t without a matching row in p"),
        ("CREATE TABLE t (a INT, b TEXT, c INT CONSTRAINT k REFERENCES q (id)); CREATE TABLE q (id INTEGER PRIMARY KEY);", "4 rows of t without a matching row in q"),
        ("CREATE TABLE t (a INT, b TEXT, c INT, CONSTRAINT k PRIMARY KEY (a)) WITHOUT ROWID;", "1 rows of t with NULL in a|2 rows of t with repeated values in a"),
        ("CREATE TABLE t (a INT, b TEXT, c INT); CREATE UNIQUE INDEX i ON t (a);", "2 rows of t with repeated values in the index i"),
        ("CREATE TABLE t (a INT, b TEXT, c INT); CREATE UNIQUE INDEX i ON t (lower(b) DESC, c);", "2 rows of t with repeated values in the index i"),
        ("CREATE TABLE t (a INT, b TEXT, c INT); CREATE UNIQUE INDEX i ON t (a, coalesce(b, 'y')) WHERE a > 3;", ""),
        ("CREATE TABLE t (a INT, b TEXT, c INT); CREATE UNIQUE INDEX i ON t (a, coalesce(b, 'y')) WHERE a > 2;", "2 rows of t with repeated values in the index i"),
        // A column that is calculated from now on: its values of today go.
        ("CREATE TABLE t (a INT, b TEXT, c INT AS (a + 1)); CREATE UNIQUE INDEX i ON t (b);", ""),
        ("CREATE TABLE t (a INT, b TEXT, c INT AS (length(b) + a) CONSTRAINT k UNIQUE);", ""),
        // The new name of a column, with the rows of the old one.
        ("-- @prior t\nCREATE TABLE z (a INT, b TEXT,\n-- @prior c\ne INT CONSTRAINT k CHECK (e < 9));", "2 rows of t against the constraint k"),
    ] {
        for version in [None, Some(rusqlite::version())] {
            let db = made(&old);
            let project = read(&format!("{p}{project}"));
            let plan = planned(&project, &current(&db, &project), version);
            let found = counted(&db, &plan);
            assert_eq!(found.iter().map(|f| f.1.as_str()).collect::<Vec<_>>().join("|"), expected, "{version:?} {project:?}");
            assert!(found.iter().all(|f| f.0) && plan.checks.iter().all(|c| plan.steps.iter().any(|s| s.sql == c.step)), "{plan:?}");
            db.execute_batch("PRAGMA foreign_keys = OFF; BEGIN").unwrap();
            let done = run(&db, &plan, Phase::Inside).is_ok() && failing(&db, &plan).is_empty();
            assert_eq!(done, expected.is_empty(), "{version:?} {plan:?}");
        }
    }
}

/// The plan for some of the changes only: what is left out, with why.
fn left_out(db: &str, project: &str, chosen: &[&str]) -> Vec<(String, String)> {
    let (db, project) = (made(db), read(project));
    let now = current(&db, &project);
    let (ds, cmp) = (datasource(), differences(&project, &now));
    let ids: Vec<String> = chosen.iter().map(|s| s.to_string()).collect();
    assert!(ids.iter().all(|id| cmp.changes.iter().any(|c| &c.id == id)), "{:?}", cmp.changes);
    let p = plan(&project, &now, &cmp, &ids, &PlanOptions::default(), &CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() }, None).unwrap();
    run(&db, &p, Phase::Before).and_then(|()| run(&db, &p, Phase::Inside)).unwrap();
    assert_eq!(failing(&db, &p), Vec::<String>::new());
    p.excluded
}

#[test]
fn what_is_not_chosen_holds_what_it_needs() {
    let is = |found: Vec<(String, String)>, expected: &[(&str, &str)]| assert_eq!(found.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), expected);
    let old = "CREATE TABLE t (a INT, b INT); CREATE VIEW v AS SELECT b FROM t;";
    is(left_out(old, "CREATE TABLE t (a INT);", &["column:main.t.b"]), &[("column:main.t.b", "main.v still uses it")]);
    is(left_out(old, "CREATE TABLE other (a INT);", &["table:main.t", "table:main.other"]), &[("table:main.t", "main.v still uses it")]);
    // With the view the column can go.
    is(left_out(old, "CREATE TABLE t (a INT);", &["column:main.t.b", "view:main.v"]), &[]);

    let new = "CREATE TABLE t (a INT, b INT, x INT, y INT AS (x + 1)); CREATE INDEX i ON t (y); CREATE VIEW v AS SELECT b FROM t; CREATE VIEW w AS SELECT x FROM t;";
    let needs = |c: &str| format!("It needs the column {c}, which is left out");
    is(left_out(old, new, &["column:main.t.y", "index:main.t:i"]), &[("column:main.t.y", &needs("x")), ("index:main.t:i", &needs("y"))]);
    is(left_out(old, new, &["view:main.w"]), &[("view:main.w", &needs("x"))]);
}

/// Each is woken before the commit, whatever it waits for.
#[test]
fn every_trigger_of_a_rebuilt_table_is_verified() {
    let around = "CREATE TABLE log (a); CREATE VIEW v AS SELECT a FROM t;
        CREATE TRIGGER g1 AFTER INSERT ON t BEGIN INSERT INTO log VALUES (new.a); END;
        CREATE TRIGGER g2 AFTER DELETE ON t BEGIN INSERT INTO log VALUES (old.a); END;
        CREATE TRIGGER g3 AFTER UPDATE ON t BEGIN INSERT INTO log VALUES (new.a); END;
        CREATE TRIGGER g4 AFTER UPDATE OF b ON t BEGIN INSERT INTO log VALUES (new.b); END;
        CREATE TRIGGER g5 INSTEAD OF DELETE ON v BEGIN DELETE FROM t WHERE a = old.a; END;";
    let db = made(&format!("CREATE TABLE t (a INT, b INT); {around} INSERT INTO t VALUES (1, 2);"));
    let p = applied(&db, &format!("CREATE TABLE t (a TEXT, b INT); {around}"), None);
    let of = |name: &str| p.verifications.iter().find(|v| v.what == format!("Trigger that works: {name}")).unwrap().sql.as_str();
    assert_eq!([of("g1"), of("g2"), of("g3"), of("g4"), of("g5")], ["EXPLAIN INSERT INTO t DEFAULT VALUES;", "EXPLAIN DELETE FROM t;", "EXPLAIN UPDATE t SET a = a;", "EXPLAIN UPDATE t SET b = b;", "EXPLAIN DELETE FROM v;"]);
    assert_eq!(number(&db, "SELECT count(*) FROM log"), 1, "only the insert before the plan");
}
