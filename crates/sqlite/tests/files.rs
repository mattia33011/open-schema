//! The driver on real files: what it opens, what it says, and that it leaves them as they were.

use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::model::QName;
use open_schema_db::driver::{Driver, Reader};
use open_schema_sqlite::Sqlite;
use rusqlite::Connection;
use std::path::Path;

fn datasource(path: &Path, more: &str) -> Datasource {
    // In single quotes a backslash is only itself.
    let yaml = format!("datasources:\n- id: x\n  dialect: sqlite\n  path: '{}'\n{more}", path.display());
    Datasources::parse(&yaml).unwrap().datasources.remove(0)
}

async fn reader(path: &Path) -> Result<Box<dyn Reader>, String> {
    Sqlite.read(&datasource(path, ""), None).await
}

/// Runs `sql` on a file, which it creates.
fn write(path: &Path, sql: &str) -> Connection {
    let c = Connection::open(path).unwrap();
    c.execute_batch(sql).unwrap();
    c
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}

const T: &str = "CREATE TABLE t (a); INSERT INTO t VALUES (1);";

#[tokio::test]
async fn each_wrong_file_has_its_message_and_none_is_created() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("folder.db")).unwrap();
    std::fs::write(dir.path().join("text.db"), "This is not a database. ".repeat(50)).unwrap();
    for (name, why) in [("missing.db", "does not exist"), ("no/such.db", "does not exist"), ("folder.db", "is a folder, not a file"), ("text.db", "is not a SQLite database, or it is encrypted")] {
        let path = dir.path().join(name);
        let e = reader(&path).await.err().unwrap();
        assert!(e.contains(why) && e.contains(&*path.to_string_lossy()), "{name}: {e}");
        assert_eq!(Sqlite.test(&datasource(&path, ""), None).await.unwrap_err(), e);
    }
    assert_eq!(names(dir.path()), ["folder.db", "text.db"]);

    // A file that is empty is a database: the one a new file is.
    let empty = dir.path().join("empty.db");
    std::fs::write(&empty, "").unwrap();
    let r = Sqlite.test(&datasource(&empty, ""), None).await.unwrap();
    assert_eq!(r.warnings, ["The file is empty: it is a database without tables"]);
    let read = reader(&empty).await.unwrap().schema(&datasource(&empty, ""), &[], true).await.unwrap();
    assert!(read.schema.tables.is_empty() && read.warnings.is_empty(), "{read:?}");
    assert_eq!(std::fs::metadata(&empty).unwrap().len(), 0);
}

#[tokio::test]
async fn a_test_says_the_file_and_the_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Shop v1.db");
    drop(write(&path, T));
    // `read_only` is about Apply: it does not change what the file allows.
    let r = Sqlite.test(&datasource(&path, "  read_only: true\n"), None).await.unwrap();
    assert_eq!((&*r.database, &*r.version, r.can_create, r.read_only), ("Shop v1.db", rusqlite::version(), true, false));
    assert!(r.warnings.is_empty() && r.user.is_empty() && !r.superuser && !r.ssl, "{r:?}");
    let e = Sqlite.write(&datasource(&path, ""), None).await.err().unwrap();
    assert_eq!(e, "This version does not write to SQLite databases yet");
}

#[tokio::test]
async fn no_statement_writes_to_the_file_or_makes_another() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    drop(write(&path, T));
    let before = std::fs::read(&path).unwrap();
    let mut r = reader(&path).await.unwrap();
    let other = |name: &str| dir.path().join(name).display().to_string();
    let queries = [
        format!("ATTACH '{}' AS b", other("b.db")),
        format!("VACUUM INTO '{}'", other("c.db")),
        "PRAGMA user_version = 7".into(),
        "PRAGMA journal_mode = WAL".into(),
        "SELECT 1; DELETE FROM t".into(),
        "not sql".into(),
        "SELECT count(*) FROM t".into(),
    ];
    let answers = r.counts(&queries).await.unwrap();
    for (sql, a) in queries.iter().zip(&answers[..6]) {
        assert!(a.is_err(), "{sql}: {a:?}");
    }
    assert_eq!(answers[6], Ok(1));
    drop(r);
    assert_eq!(names(dir.path()), ["a.db"]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn a_wal_database_is_read_while_another_program_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wal.db");
    let c = write(&path, "PRAGMA journal_mode = WAL; CREATE TABLE t (a); INSERT INTO t VALUES (1);");
    // What is still in the log is read too, and an open transaction does not stop reading.
    c.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (2);").unwrap();
    let count = ["SELECT count(*) FROM t".to_string()];
    assert_eq!(reader(&path).await.unwrap().counts(&count).await.unwrap(), [Ok(1)]);
    c.execute_batch("COMMIT").unwrap();
    assert_eq!(reader(&path).await.unwrap().counts(&count).await.unwrap(), [Ok(2)]);
    drop(c);
    let before = std::fs::read(&path).unwrap();
    assert_eq!(reader(&path).await.unwrap().counts(&count).await.unwrap(), [Ok(2)]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cannot_be_written() {
    use std::fs::{set_permissions, Permissions};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (plain, wal) = (dir.path().join("plain.db"), dir.path().join("wal.db"));
    drop(write(&plain, T));
    drop(write(&wal, "PRAGMA journal_mode = WAL; CREATE TABLE t (a);"));
    assert_eq!(names(dir.path()), ["plain.db", "wal.db"]);
    set_permissions(dir.path(), Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(dir.path().join("probe"), "").is_ok() {
        return; // The superuser writes everywhere.
    }
    let read = reader(&plain).await.unwrap().rows(&QName::new("main", "t"), "", 10).await;
    let tested = Sqlite.test(&datasource(&plain, ""), None).await;
    let refused = reader(&wal).await.err();
    set_permissions(dir.path(), Permissions::from_mode(0o755)).unwrap();
    set_permissions(&plain, Permissions::from_mode(0o444)).unwrap();
    let file_only = Sqlite.test(&datasource(&plain, ""), None).await;

    assert_eq!(read.unwrap().rows, [[Some("1".to_string())]]);
    for r in [tested.unwrap(), file_only.unwrap()] {
        assert!(r.read_only && !r.can_create, "{r:?}");
        assert_eq!(r.warnings, ["The file or its folder cannot be written: Apply will not be possible"]);
    }
    assert!(refused.as_ref().is_some_and(|e| e.contains("is in WAL mode")), "{refused:?}");
}

#[tokio::test]
async fn the_stored_text_becomes_the_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.db");
    drop(write(
        &path,
        "CREATE TABLE author (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE -- a comment\n);
         CREATE TABLE Book (id INTEGER PRIMARY KEY, author_id INT REFERENCES AUTHOR (ID), pages INT, half INT AS (pages / 2)) STRICT;
         CREATE INDEX book_author ON book (author_id) WHERE pages > 0;
         ALTER TABLE book ADD COLUMN isbn TEXT;
         CREATE VIEW long AS SELECT * FROM book WHERE pages > 500;
         CREATE TRIGGER book_new AFTER INSERT ON book BEGIN UPDATE author SET name = name; END;
         CREATE VIRTUAL TABLE words USING fts5(body);
         INSERT INTO author (name) VALUES ('a'); ANALYZE;",
    ));
    let read = async |more: &str| reader(&path).await.unwrap().schema(&datasource(&path, more), &[], true).await.unwrap();
    let r = read("").await;
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let names: Vec<String> = r.schema.tables.keys().map(|q| q.to_string()).collect();
    assert_eq!(names, ["main.Book", "main.author"]);
    let book = &r.schema.tables[&QName::new("main", "Book")];
    assert_eq!(book.columns.iter().map(|c| &*c.name).collect::<Vec<_>>(), ["id", "author_id", "pages", "half", "isbn"]);
    assert_eq!((book.indexes.len(), &*book.foreign_keys[0].ref_table.name), (1, "author"));
    // Neither what SQLite keeps for itself nor the tables behind the virtual one.
    let mut kinds: Vec<(&str, String)> = r.schema.opaque.iter().map(|o| (&*o.kind, o.name.as_ref().unwrap().name.clone())).collect();
    kinds.sort();
    assert_eq!(kinds, [("table", "words".to_string()), ("trigger", "Book".into()), ("view", "long".into())]);

    // Indexes and triggers go with their table.
    let r = read("  exclude: ['main.Book', 'main.w*']\n").await;
    assert_eq!((r.schema.tables.len(), r.schema.opaque.len(), r.warnings.len()), (1, 1, 0), "{r:?}");
}

#[tokio::test]
async fn rows_are_text_and_names_stay_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.db");
    let evil = "x\"`]; DROP TABLE t; --";
    let quoted = format!("\"{}\"", evil.replace('"', "\"\""));
    drop(write(&path, &format!("{T} CREATE TABLE {quoted} (n, i, r, s, b, {quoted}); INSERT INTO {quoted} VALUES (NULL, -5, 1.0, 'è', x'00ff', CAST(x'61ff' AS TEXT)), (1, 2, 3, 4, 5, 6);")));
    let mut r = reader(&path).await.unwrap();
    let t = QName::new("main", evil);
    let all = r.rows(&t, "", 10).await.unwrap();
    assert_eq!(all.columns, ["n", "i", "r", "s", "b", evil]);
    let text = |v: &[&str]| v.iter().map(|x| Some(x.to_string())).collect::<Vec<_>>();
    assert_eq!(all.rows[0][1..], text(&["-5", "1.0", "è", "X'00FF'", "a\u{fffd}"]));
    assert_eq!((all.rows[0][0].as_ref(), all.rows.len()), (None, 2));
    assert_eq!(r.rows(&t, "", 1).await.unwrap().rows.len(), 1);
    assert_eq!(r.rows(&t, " n = 1 -- a comment ", 10).await.unwrap().rows, [text(&["1", "2", "3", "4", "5", "6"])]);
    assert_eq!(r.rows(&t, "nope = 1", 10).await.unwrap_err(), "no such column: nope");
    assert!(r.rows(&QName::new("main", "gone"), "", 10).await.unwrap_err().contains("no such table"));
    assert_eq!(r.rows(&QName::new("main", "t"), "", 10).await.unwrap().rows.len(), 1);
    // No schemas to choose from, and no statistics.
    assert_eq!(r.schemas().await.unwrap(), None);
    assert_eq!(r.stats(&datasource(&path, ""), &[]).await.unwrap(), None);
}
