//! Tables made again on real files: the rows and what depends on them stay, and a verification that fails leaves
//! the file as it was.

use open_schema_core::compare::{compare, follow_names, CompareOptions};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_core::model::Schema;
use open_schema_core::plan::{plan, Plan, PlanOptions};
use open_schema_db::apply::{execute, Outcome, Status};
use open_schema_db::driver::Driver;
use open_schema_sqlite::Sqlite;
use rusqlite::types::Value;
use rusqlite::Connection;
use std::path::PathBuf;

struct Case {
    _dir: tempfile::TempDir,
    path: PathBuf,
    ds: Datasource,
}

fn read(sql: &str) -> Schema {
    Dialect::Sqlite.language().unwrap().read("schema/main/f.sql", sql).unwrap().0
}

impl Case {
    fn new(sql: &str) -> Case {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shop.db");
        Connection::open(&path).unwrap().execute_batch(&format!("PRAGMA foreign_keys = OFF; {sql}")).unwrap();
        let ds = Datasources::parse(&format!("datasources:\n- id: x\n  dialect: sqlite\n  path: '{}'\n", path.display())).unwrap().datasources.remove(0);
        Case { _dir: dir, path, ds }
    }

    /// The plan to `project`, changed by `change`, applied.
    async fn apply(&self, project: &str, change: impl Fn(&mut Plan)) -> (Plan, Outcome) {
        let project = read(project);
        let mut w = Sqlite.write(&self.ds, None).await.unwrap();
        let mut now = w.schema(&self.ds, &[], true).await.unwrap().schema;
        follow_names(&project, &mut now);
        let co = || CompareOptions { ds: &self.ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() };
        let cmp = compare(&project, &now, None, &co()).unwrap();
        let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
        let mut p = plan(&project, &now, &cmp, &ids, &PlanOptions::default(), &co(), Some(rusqlite::version())).unwrap();
        assert!(p.excluded.is_empty() && !p.rebuilds.is_empty(), "{p:?}");
        change(&mut p);
        let o = execute(&mut *w, &self.ds, false, None, &p, &PlanOptions::default()).await.unwrap();
        (p, o)
    }

    async fn works(&self, project: &str) -> Plan {
        let (p, o) = self.apply(project, |_| ()).await;
        assert!(o.ok, "{o:#?}");
        p
    }

    /// Everything that is in the file.
    fn all(&self, sql: &str) -> Vec<Vec<Value>> {
        let db = Connection::open(&self.path).unwrap();
        let mut st = db.prepare(sql).unwrap();
        let n = st.column_count();
        st.query_map([], |r| (0..n).map(|i| r.get(i)).collect()).unwrap().collect::<Result<_, _>>().unwrap()
    }

    fn text(&self, sql: &str) -> String {
        let show = |v: &Value| match v {
            Value::Null => "NULL".into(),
            Value::Integer(i) => i.to_string(),
            Value::Text(t) => format!("'{t}'"),
            other => format!("{other:?}"),
        };
        self.all(sql).iter().map(|r| r.iter().map(show).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(", ")
    }
}

const SHOP: &str = "CREATE TABLE customer (id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT, phone TEXT);
CREATE TABLE \"order\" (id INTEGER PRIMARY KEY, customer_id INT CONSTRAINT buyer REFERENCES customer (id) ON DELETE CASCADE);
CREATE INDEX by_email ON customer (email);
CREATE VIEW mail AS SELECT email FROM customer;
CREATE VIEW mails AS SELECT count(*) AS n FROM mail;
CREATE TABLE log (what TEXT);
CREATE TRIGGER added AFTER INSERT ON customer BEGIN INSERT INTO log SELECT n FROM mails; END;
CREATE TRIGGER gone AFTER DELETE ON \"order\" BEGIN UPDATE customer SET email = email WHERE id = old.customer_id; END;";
const ROWS: &str = "INSERT INTO customer VALUES (1, 'a', '1'), (7, 'b', NULL), (9, 'c', NULL); DELETE FROM customer WHERE id = 9; DELETE FROM log; INSERT INTO \"order\" VALUES (1, 1), (2, 7), (3, 7);";

fn shop() -> (Case, String) {
    (Case::new(&format!("{SHOP}{ROWS}")), SHOP.replace("email TEXT, phone TEXT", "email TEXT UNIQUE, name TEXT DEFAULT ('n' || 1)"))
}

#[tokio::test]
async fn everything_around_a_rebuilt_table_stays() {
    let (c, project) = shop();
    let p = c.works(&project).await;
    assert_eq!(p.rebuilds.iter().map(|r| r.table.as_str()).collect::<Vec<_>>(), ["main.customer"]);
    // Dropping the old table with foreign keys on would delete every order.
    assert_eq!(c.text("SELECT * FROM \"order\""), "1 1, 2 7, 3 7");
    assert_eq!(c.text("SELECT * FROM customer"), "1 'a' 'n1', 7 'b' 'n1'");
    assert_eq!(c.text("SELECT name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY name"), "'added', 'by_email', 'customer', 'gone', 'log', 'mail', 'mails', 'order'");
    // The text is the one of the Project, and the other tables still name it.
    assert!(c.text("SELECT sql FROM sqlite_schema WHERE name = 'customer'").contains("CREATE TABLE customer ("));
    assert!(c.text("SELECT sql FROM sqlite_schema WHERE name = 'order'").contains("REFERENCES customer (id)"));
    // The trigger and the views work, and the number of a deleted row is not given again.
    Connection::open(&c.path).unwrap().execute("INSERT INTO customer (email) VALUES ('d')", []).unwrap();
    assert_eq!(c.text("SELECT id FROM customer ORDER BY id DESC LIMIT 1"), "10");
    assert_eq!(c.text("SELECT * FROM log"), "'3'");
}

#[tokio::test]
async fn each_verification_that_fails_leaves_the_file_as_it_was() {
    let everything = "SELECT 't', group_concat(sql, ';'), NULL FROM sqlite_schema UNION ALL SELECT 'c', id, email || coalesce(phone, '') FROM customer UNION ALL SELECT 'o', id, customer_id FROM \"order\" UNION ALL SELECT 's', name, seq FROM sqlite_sequence";
    // What happens after the copy, and the verification that sees it.
    let harms: [(&[&str], &str); 8] = [
        (&["DELETE FROM customer WHERE id = 7;"], "Same number of rows in customer"),
        (&["UPDATE sqlite_sequence SET seq = 3 WHERE name = 'customer';"], "Same AUTOINCREMENT counter of customer"),
        (&["UPDATE \"order\" SET customer_id = 5 WHERE id = 1;"], "No new violation of the foreign keys"),
        (&["DROP INDEX by_email;"], "Indexes, triggers and views are there"),
        (&["DROP VIEW mails;"], "Indexes, triggers and views are there"),
        (&["DROP VIEW mail;", "CREATE VIEW mail AS SELECT phone FROM customer;"], "Views that work: mail, mails"),
        (&["DROP TRIGGER added;", "CREATE TRIGGER added AFTER INSERT ON customer BEGIN INSERT INTO log SELECT phone FROM customer; END;"], "Trigger that works: added"),
        (&["DROP TRIGGER gone;", "CREATE TRIGGER gone AFTER DELETE ON \"order\" BEGIN UPDATE customer SET phone = 1; END;"], "Trigger that works: gone"),
    ];
    for (harm, seen) in harms {
        let (c, project) = shop();
        let before = c.all(everything);
        let (_, o) = c.apply(&project, |p| {
            let last = p.steps.iter().rposition(|s| s.phase == open_schema_core::plan::Phase::Inside).unwrap();
            let step = p.steps[last].clone();
            for (i, sql) in harm.iter().enumerate() {
                p.steps.insert(last + 1 + i, open_schema_core::plan::Step { sql: sql.to_string(), ..step.clone() });
            }
        }).await;
        let failed: Vec<&str> = o.verifications.iter().filter(|v| v.status == Status::Failed).map(|v| v.what.as_str()).collect();
        assert_eq!((o.ok, failed), (false, vec![seen]), "{o:#?}");
        assert_eq!(c.all(everything), before, "{harm:?}");
        // The file is not left locked, and the same change goes well without the harm.
        c.works(&project).await;
    }
}

#[tokio::test]
async fn the_rowid_stays_when_it_is_not_a_column() {
    for (table, name) in [("(a TEXT, b INT)", "rowid"), ("(a TEXT, rowid INT)", "_rowid_")] {
        let c = Case::new(&format!("CREATE TABLE t {table}; INSERT INTO t VALUES ('x', 1), ('y', 2), ('z', 3); DELETE FROM t WHERE a = 'y';"));
        let project = format!("CREATE TABLE t {};", table.replace("a TEXT", "a TEXT UNIQUE"));
        c.works(&project).await;
        assert_eq!(c.text(&format!("SELECT {name}, a FROM t")), "1 'x', 3 'z'");
        // Made to fail: the copy loses it.
        let (_, o) = c.apply("CREATE TABLE t (a TEXT);", |p| {
            let copy = p.steps.iter_mut().find(|s| s.sql.starts_with("INSERT OR ABORT")).unwrap();
            copy.sql = "INSERT INTO t (a) SELECT a FROM t_old;".into();
        }).await;
        assert_eq!(o.verifications.iter().find(|v| v.status == Status::Failed).unwrap().error.as_deref(), Some("Rows of t with another rowid: 1"));
        assert_eq!(c.text(&format!("SELECT {name}, a FROM t")), "1 'x', 3 'z'");
    }
}

#[tokio::test]
async fn a_row_is_never_changed_to_fit() {
    // The constraint says to skip the row, or to put the default: Apply stops instead.
    for column in ["a INT NOT NULL ON CONFLICT IGNORE", "a INT DEFAULT 3 NOT NULL ON CONFLICT REPLACE", "a INT UNIQUE ON CONFLICT REPLACE", "a INT CHECK (a > 5)"] {
        let c = Case::new("CREATE TABLE t (a TEXT); INSERT INTO t VALUES (NULL), (2), (2);");
        let (_, o) = c.apply(&format!("CREATE TABLE t ({column});"), |_| ()).await;
        assert!(!o.ok && o.steps.iter().any(|s| s.error.as_ref().is_some_and(|e| e.contains("constraint failed"))), "{column}: {o:#?}");
        assert_eq!(c.text("SELECT * FROM t"), "NULL, '2', '2'", "{column}");
    }
}

#[tokio::test]
async fn rows_that_already_refer_to_nothing_do_not_stop_it() {
    let sql = "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (a INT CONSTRAINT k REFERENCES p (id), b INT, n INT); INSERT INTO p VALUES (1); INSERT INTO c VALUES (1, 1, 1), (2, 1, 2), (3, 9, 3);";
    let c = Case::new(sql);
    c.works("CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (a INT CONSTRAINT k REFERENCES p (id), b INT, n TEXT);").await;
    // A new foreign key that a row breaks, also one that already breaks another.
    let (_, o) = c.apply("CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (a INT CONSTRAINT k REFERENCES p (id), b INT CONSTRAINT l REFERENCES p (id), n TEXT);", |_| ()).await;
    assert_eq!(o.verifications.iter().find(|v| v.status == Status::Failed).unwrap().error.as_deref(), Some("Rows that refer to a row that does not exist: 1"));
    assert_eq!(c.text("SELECT * FROM c"), "1 1 '1', 2 1 '2', 3 9 '3'");
}

#[tokio::test]
async fn strange_tables_are_rebuilt_too() {
    for (before, after, select, rows) in [
        // The name for the old table is taken, in other letters too.
        ("CREATE TABLE t (a TEXT); CREATE TABLE T_OLD (a); CREATE INDEX t_old2 ON t (a); INSERT INTO t VALUES (1);", "CREATE TABLE t (a INT); CREATE TABLE T_OLD (a); CREATE INDEX t_old2 ON t (a);", "SELECT a FROM t", "1"),
        ("CREATE TABLE \"it's \"\"q\"\"\" (\"a b\" TEXT); INSERT INTO \"it's \"\"q\"\"\" VALUES (1);", "CREATE TABLE \"it's \"\"q\"\"\" (\"a b\" INT);", "SELECT * FROM \"it's \"\"q\"\"\"", "1"),
        ("CREATE TABLE t (a INT PRIMARY KEY, b) WITHOUT ROWID; INSERT INTO t VALUES (2, 3), (1, 4);", "CREATE TABLE t (a INT PRIMARY KEY, b);", "SELECT * FROM t ORDER BY a", "1 4, 2 3"),
        ("CREATE TABLE t (a INT PRIMARY KEY, b); INSERT INTO t VALUES (2, 3), (1, 4);", "CREATE TABLE t (a INT PRIMARY KEY, b) WITHOUT ROWID;", "SELECT * FROM t", "1 4, 2 3"),
        // The key becomes the rowid.
        ("CREATE TABLE t (a INT PRIMARY KEY); INSERT INTO t VALUES (8), (5);", "CREATE TABLE t (a INTEGER PRIMARY KEY);", "SELECT rowid FROM t", "5, 8"),
        // A calculated column that becomes a normal one keeps its values, and the other way it is calculated.
        ("CREATE TABLE t (a INT, b AS (a + 1)); INSERT INTO t VALUES (1);", "CREATE TABLE t (a INT, b);", "SELECT b FROM t", "2"),
        ("CREATE TABLE t (a INT, b); INSERT INTO t VALUES (1, 9);", "CREATE TABLE t (a INT, b AS (a + 1) STORED);", "SELECT b FROM t", "2"),
        // It refers to itself.
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, up INT CONSTRAINT k REFERENCES t (id) ON DELETE CASCADE); INSERT INTO t VALUES (1, 2), (2, NULL);", "CREATE TABLE t (id INTEGER PRIMARY KEY, up INT CONSTRAINT k REFERENCES t (id) ON DELETE CASCADE, n DEFAULT (1 + 1));", "SELECT * FROM t", "1 2 2, 2 NULL 2"),
        // Parent and child together, and a parent that does not have the key yet.
        ("CREATE TABLE p (id INT, n INT); CREATE TABLE c (p INT); INSERT INTO p VALUES (1, 1); INSERT INTO c VALUES (1);", "CREATE TABLE p (id INT UNIQUE, n TEXT); CREATE TABLE c (p INT CONSTRAINT k REFERENCES p (id));", "SELECT n, c.p FROM p, c", "'1' 1"),
        // What referred to it goes, together with its other change.
        ("CREATE TABLE t (a TEXT); CREATE TABLE gone (t INT CONSTRAINT k REFERENCES t (a)); INSERT INTO t VALUES (1);", "CREATE TABLE t (a INT);", "SELECT * FROM t", "1"),
        // A view with a trigger over it.
        ("CREATE TABLE t (a INT); CREATE VIEW v AS SELECT a FROM t; CREATE TRIGGER r INSTEAD OF UPDATE OF a ON v BEGIN UPDATE t SET a = new.a; END; INSERT INTO t VALUES (1);", "CREATE TABLE t (a TEXT); CREATE VIEW v AS SELECT a FROM t; CREATE TRIGGER r INSTEAD OF UPDATE OF a ON v BEGIN UPDATE t SET a = new.a; END;", "SELECT * FROM v", "'1'"),
    ] {
        let c = Case::new(before);
        c.works(after).await;
        assert_eq!(c.text(select), rows, "{after}");
    }
}
