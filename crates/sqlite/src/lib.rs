//! SQLite behind the driver interface: a file, opened by the library inside the program.
//!
//! The library blocks: every call runs on the threads tokio keeps for that. Nothing here creates a
//! file, and only the connection that Apply asks for writes to one.

use open_schema_core::datasource::{included, Datasource};
use open_schema_core::dialect::Dialect;
use open_schema_core::lang::pick;
use open_schema_core::model::{QName, Severity};
use open_schema_core::sql::read::Item;
use open_schema_core::tr;
use open_schema_db::driver::{Answer, Driver, Ran, ReadSchema, Reader, Server, TableRows, TestReport, Writer};
use open_schema_db::secret::Password;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::limits::Limit;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub struct Sqlite;

impl Driver for Sqlite {
    fn read<'a>(&'a self, ds: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Reader>> {
        Box::pin(async move { Ok(Box::new(File::open(ds, false).await?) as Box<dyn Reader>) })
    }

    fn write<'a>(&'a self, ds: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Writer>> {
        Box::pin(async move { Ok(Box::new(Writing { file: File::open(ds, true).await?, path: ds.file()?, seen: None }) as Box<dyn Writer>) })
    }

    fn test<'a>(&'a self, ds: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, TestReport> {
        Box::pin(test(ds))
    }
}

/// How long the rows of a table may take: a condition can be a query that never ends.
const ROWS_LIMIT: Duration = Duration::from_secs(15);

/// How long to wait for another program to leave the file.
const BUSY_LIMIT: Duration = Duration::from_secs(3);

/// A connection to a file: on its own, the one that reads.
struct File {
    db: Arc<Mutex<Connection>>,
    server: Server,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

impl File {
    async fn open(ds: &Datasource, write: bool) -> Result<File, String> {
        let path = ds.file()?;
        // What the confirmation of a protected environment must match.
        let database = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let db = blocking(move || open(&path, write)).await?;
        Ok(File { db: Arc::new(Mutex::new(db)), server: Server { version: rusqlite::version().into(), database } })
    }

    async fn with<T: Send + 'static>(&self, f: impl FnOnce(&Connection) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let db = self.db.clone();
        blocking(move || f(&db.lock().unwrap_or_else(PoisonError::into_inner))).await
    }

    async fn rows_within(&self, table: &QName, filter: &str, limit: u32, time: Duration) -> Result<TableRows, String> {
        let stop = self.db.lock().unwrap_or_else(PoisonError::into_inner).get_interrupt_handle();
        let (table, filter) = (table.clone(), filter.trim().to_string());
        let answer = tokio::time::timeout(time, self.with(move |c| rows(c, &table, &filter, limit))).await;
        answer.unwrap_or_else(|_| {
            stop.interrupt();
            Err(tr!("La lettura è stata interrotta dopo {} secondi", "Reading was stopped after {} seconds", time.as_secs()))
        })
    }
}

impl Reader for File {
    fn server(&self) -> &Server {
        &self.server
    }

    /// SQLite has no privileges.
    fn schema<'a>(&'a mut self, ds: &'a Datasource, scope: &'a [String], _grants: bool) -> Answer<'a, ReadSchema> {
        let ds = Datasource { scope: scope.to_vec(), ..ds.clone() };
        Box::pin(self.with(move |c| read_schema(c, &ds)))
    }

    fn rows<'a>(&'a mut self, table: &'a QName, filter: &'a str, limit: u32) -> Answer<'a, TableRows> {
        Box::pin(self.rows_within(table, filter, limit, ROWS_LIMIT))
    }

    fn counts<'a>(&'a mut self, queries: &'a [String]) -> Answer<'a, Vec<Result<i64, String>>> {
        let queries = queries.to_vec();
        let count = |c: &Connection, sql: &str| c.prepare(sql)?.query_row([], |r| r.get(0));
        Box::pin(self.with(move |c| Ok(queries.iter().map(|sql| count(c, sql).map_err(|e| text(&e))).collect())))
    }
}

/// The connection that writes.
struct Writing {
    file: File,
    path: PathBuf,
    /// What the database had when its schema was last read.
    seen: Option<Vec<Made>>,
}

impl Writer for Writing {
    fn server(&self) -> &Server {
        &self.file.server
    }

    fn schema<'a>(&'a mut self, ds: &'a Datasource, scope: &'a [String], grants: bool) -> Answer<'a, ReadSchema> {
        Box::pin(async move {
            // First: a change between the two is seen as one after the reading.
            self.seen = Some(self.file.with(|c| made(c).map_err(|e| text(&e))).await?);
            self.file.schema(ds, scope, grants).await
        })
    }

    /// Takes the whole file, so that nobody else writes to it from here on, and looks at the schema again: another
    /// program may have changed it before.
    fn begin(&mut self) -> Answer<'_, ()> {
        let (seen, path) = (self.seen.clone(), self.path.clone());
        Box::pin(self.file.with(move |c| {
            c.execute_batch("BEGIN EXCLUSIVE").map_err(|e| in_use(&path, &e))?;
            match made(c) {
                Ok(now) if seen.is_none_or(|s| s == now) => Ok(()),
                other => {
                    let undone = c.execute_batch("ROLLBACK").map_err(|e| text(&e));
                    other.map_err(|e| text(&e)).and(undone)?;
                    Err(pick("Il database è cambiato dopo il confronto: ricalcola il piano", "The database changed after the comparison: build the plan again").into())
                }
            }
        }))
    }

    fn run<'a>(&'a mut self, sql: &'a str) -> Answer<'a, Ran> {
        let (sql, path) = (sql.to_string(), self.path.clone());
        Box::pin(self.file.with(move |c| {
            let start = Instant::now();
            let result = run(c, &sql).map_err(|e| in_use(&path, &e));
            Ok(Ran { result, ms: start.elapsed().as_millis().min(u32::MAX as u128) as u32, notices: vec![] })
        }))
    }

    fn count<'a>(&'a mut self, sql: &'a str) -> Answer<'a, i64> {
        let sql = sql.to_string();
        Box::pin(self.file.with(move |c| c.query_row(&sql, [], |r| r.get(0)).map_err(|e| text(&e))))
    }

    /// A commit that fails leaves the transaction open.
    fn commit(&mut self) -> Answer<'_, ()> {
        let path = self.path.clone();
        Box::pin(self.file.with(move |c| {
            c.execute_batch("COMMIT").map_err(|e| {
                let _ = c.execute_batch("ROLLBACK");
                in_use(&path, &e)
            })
        }))
    }

    fn rollback(&mut self) -> Answer<'_, ()> {
        Box::pin(self.file.with(|c| c.execute_batch("ROLLBACK").map_err(|e| text(&e))))
    }

    fn backup(&mut self) -> Answer<'_, String> {
        let path = self.path.clone();
        Box::pin(self.file.with(move |c| copy(c, &path).map(|p| p.display().to_string())))
    }
}

/// Copies the database beside itself, page by page: every `rowid` stays. The name has the date.
fn copy(c: &Connection, path: &Path) -> Result<PathBuf, String> {
    // Beside the file itself, not a link to it.
    let path = if path.is_symlink() { path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))? } else { path.to_path_buf() };
    let now: String = c.query_row("SELECT strftime('%Y-%m-%d-%H%M%S', 'now', 'localtime')", [], |r| r.get(0)).map_err(|e| text(&e))?;
    let part = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (stem, extension) = (part(path.file_stem()), path.extension().map(|_| format!(".{}", part(path.extension()))).unwrap_or_default());
    let mut names = (1..).map(|n| path.with_file_name(if n == 1 { format!("{stem}.backup-{now}{extension}") } else { format!("{stem}.backup-{now}-{n}{extension}") }));
    // A new file, never one that is there.
    let (to, file) = loop {
        let to = names.next().unwrap_or_default();
        match OpenOptions::new().write(true).create_new(true).open(&to) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            other => break (to.clone(), other.map_err(|e| format!("{}: {e}", to.display()))?),
        }
    };
    // Who cannot read the database cannot read its copy.
    let made = std::fs::metadata(&path).and_then(|m| file.set_permissions(m.permissions())).map_err(|e| e.to_string());
    drop(file);
    made.and_then(|()| fill(c, &path, &to)).inspect_err(|_| drop(std::fs::remove_file(&to)))?;
    Ok(to)
}

fn fill(c: &Connection, path: &Path, to: &Path) -> Result<(), String> {
    let mut copy = Connection::open_with_flags(to, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| text(&e))?;
    let start = Instant::now();
    let backup = Backup::new(c, &mut copy).map_err(|e| text(&e))?;
    // All the pages at once: nobody writes in the middle.
    while backup.step(-1).map_err(|e| in_use(path, &e))? != StepResult::Done {
        if start.elapsed() > BUSY_LIMIT {
            return Err(used(path));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(backup);
    copy.close().map_err(|(_, e)| text(&e))
}

/// Runs one statement to its end. The rows it changed are known only for the ones that change rows.
fn run(c: &Connection, sql: &str) -> rusqlite::Result<Option<u64>> {
    let mut stmt = c.prepare(sql)?;
    let changes_rows = !stmt.readonly() && ["INSERT", "UPDATE", "DELETE", "REPLACE"].iter().any(|w| sql.trim_start().get(..w.len()).is_some_and(|s| s.eq_ignore_ascii_case(w)));
    let mut rows = stmt.raw_query();
    while rows.next()?.is_some() {}
    Ok(changes_rows.then(|| c.changes()))
}

fn in_use(path: &Path, e: &rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => used(path),
        _ => text(e),
    }
}

fn used(path: &Path) -> String {
    let shown = path.display();
    tr!("Il file {shown} è in uso da un altro programma: non è stato modificato niente", "The file {shown} is in use by another program: nothing was changed")
}

/// Opens a file that is there. Without `write` SQLite refuses every write, whatever the datasource says.
fn open(path: &Path, write: bool) -> Result<Connection, String> {
    let shown = path.display();
    match std::fs::metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(tr!("Il file {shown} non esiste", "The file {shown} does not exist")),
        Err(e) => return Err(format!("{shown}: {e}")),
        Ok(m) if m.is_dir() => return Err(tr!("{shown} è una cartella, non un file", "{shown} is a folder, not a file")),
        Ok(_) => {}
    }
    // The flags, not `mode=ro` in an address: with that one `ATTACH` still creates files.
    let access = if write { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
    let db = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("{shown}: {}", text(&e)))?;
    db.busy_timeout(BUSY_LIMIT).map_err(|e| text(&e))?;
    // No other file, not even to read it.
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0).map_err(|e| text(&e))?;
    // Opening reads nothing: the first query says what the file is.
    match db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(())) {
        Ok(()) => Ok(db),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::NotADatabase) => Err(tr!("Il file {shown} non è un database SQLite, o è cifrato", "The file {shown} is not a SQLite database, or it is encrypted")),
        Err(e) if matches!(e.sqlite_error_code(), Some(ErrorCode::CannotOpen | ErrorCode::ReadOnly)) && in_wal_mode(path) => Err(tr!(
            "Il database {shown} è in modalità WAL: per leggerlo SQLite deve poter scrivere nella sua cartella",
            "The database {shown} is in WAL mode: to read it SQLite must be able to write in its folder"
        )),
        Err(e) => Err(format!("{shown}: {}", text(&e))),
    }
}

/// Bytes 18 and 19 of the file say how it is written and read: 2 is WAL.
fn in_wal_mode(path: &Path) -> bool {
    let mut head = [0; 20];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head[18..] == [2, 2]
}

/// What SQLite says, without the statement.
fn text(e: &rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(_, Some(m)) | rusqlite::Error::SqlInputError { msg: m, .. } => m.clone(),
        _ => e.to_string(),
    }
}

async fn test(ds: &Datasource) -> Result<TestReport, String> {
    let start = Instant::now();
    let server = File::open(ds, false).await?.server;
    let latency_ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let path = ds.file()?;
    let (empty, writable) = blocking(move || Ok((std::fs::metadata(&path).is_ok_and(|m| m.len() == 0), writable(&path)))).await?;
    let mut warnings = vec![];
    if empty {
        warnings.push(pick("Il file è vuoto: è un database senza tabelle", "The file is empty: it is a database without tables").into());
    }
    if !writable {
        warnings.push(pick("Il file o la sua cartella non sono scrivibili: Applica non sarà possibile", "The file or its folder cannot be written: Apply will not be possible").into());
    }
    Ok(TestReport { version: server.version, latency_ms, database: server.database, user: String::new(), superuser: false, can_create: writable, read_only: !writable, ssl: false, warnings })
}

/// Whether SQLite could write: beside the file it needs its journal. Nothing is written to know it.
fn writable(path: &Path) -> bool {
    // The journal is where the file really is.
    let Ok(path) = path.canonicalize() else { return false };
    #[cfg(unix)]
    if let Some(folder) = path.parent()
        && rustix::fs::access(folder, rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK).is_err()
    {
        return false;
    }
    OpenOptions::new().write(true).open(path).is_ok()
}

/// The table, the name and the text of an object.
type Made = (String, String, String);

/// What was created in the database, in that order.
fn made(c: &Connection) -> rusqlite::Result<Vec<Made>> {
    // Indexes and triggers go with their table. The tables a virtual table keeps for itself are not the user's.
    let sql = "SELECT tbl_name, name, sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
               AND tbl_name NOT IN (SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'shadow') ORDER BY rowid";
    c.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()
}

/// SQLite keeps the text of what was created: the dialect reads it as it reads a file.
fn read_schema(c: &Connection, ds: &Datasource) -> Result<ReadSchema, String> {
    let language = Dialect::Sqlite.compare_language()?;
    let objects = made(c).map_err(|e| text(&e))?;
    // An index or a trigger may write the name of its table in another case.
    let names: BTreeMap<String, &str> = objects.iter().filter(|(table, name, _)| table == name).map(|(_, name, _)| (name.to_ascii_lowercase(), name.as_str())).collect();
    let (mut stmts, mut warnings, mut commented) = (vec![], vec![], vec![]);
    for (table, label, sql) in &objects {
        let table = names.get(&table.to_ascii_lowercase()).copied().unwrap_or(table);
        let owner = QName::new("main", table);
        if !included(ds, &owner) {
            continue;
        }
        match language.parse(sql) {
            Ok((s, _)) => {
                let comments = language.left_out_comments(sql);
                if comments > 0 && s.iter().any(|s| matches!(s.item, Item::Table(_))) {
                    commented.push((owner, comments));
                }
                stmts.extend(s);
            }
            Err(e) => warnings.push(tr!("{label}: istruzione non leggibile, saltata ({e})", "{label}: statement not readable, skipped ({e})")),
        }
    }
    let (schema, issues) = language.assemble(vec![("schema/db.sql".into(), stmts)]);
    warnings.extend(issues.into_iter().filter(|i| i.severity == Severity::Error).map(|i| i.message));
    Ok(ReadSchema { schema, plain: vec![], warnings, commented })
}

fn rows(c: &Connection, table: &QName, filter: &str, limit: u32) -> Result<TableRows, String> {
    // The newline keeps a trailing `--` comment in the condition from swallowing the parenthesis.
    let condition = if filter.is_empty() { String::new() } else { format!(" WHERE ({filter}\n)") };
    let sql = format!("SELECT * FROM {}{condition} LIMIT {limit}", Dialect::Sqlite.language()?.quote(&table.name));
    let read = || {
        let mut stmt = c.prepare(&sql)?;
        let columns: Vec<String> = stmt.column_names().map(String::from).collect();
        let rows = stmt.query_map([], |r| (0..columns.len()).map(|i| r.get_ref(i).map(shown)).collect())?.collect::<Result<_, _>>()?;
        Ok(TableRows { columns, rows })
    };
    read().map_err(|e| text(&e))
}

/// A value as text. Bytes are written as SQL writes them.
fn shown(v: ValueRef<'_>) -> Option<String> {
    Some(match v {
        ValueRef::Null => return None,
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => format!("{n:?}"),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Blob(b) => format!("X'{}'", b.iter().map(|b| format!("{b:02X}")).collect::<String>()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_condition_that_never_ends_is_stopped() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE t (id int); INSERT INTO t VALUES (1);").unwrap();
        let mut file = File { db: Arc::new(Mutex::new(db)), server: Server { version: String::new(), database: String::new() } };
        let endless = "(WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n) > 0";
        let t = QName::new("main", "t");
        let e = file.rows_within(&t, endless, 10, Duration::from_millis(50)).await.unwrap_err();
        assert_eq!(e, "Reading was stopped after 0 seconds");
        // The connection is free again.
        assert_eq!(file.rows(&t, "", 10).await.unwrap().rows, [[Some("1".to_string())]]);
    }
}
