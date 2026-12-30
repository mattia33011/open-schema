//! SQLite behind the driver interface: a file, opened by the library inside the program.
//!
//! The library blocks: every call runs on the threads tokio keeps for that. Nothing here creates a
//! file, or writes to one.

use open_schema_core::datasource::{included, Datasource};
use open_schema_core::dialect::Dialect;
use open_schema_core::lang::pick;
use open_schema_core::model::{QName, Severity};
use open_schema_core::sql::read::Item;
use open_schema_core::tr;
use open_schema_db::driver::{Answer, Driver, ReadSchema, Reader, Server, TableRows, TestReport, Writer};
use open_schema_db::secret::Password;
use rusqlite::limits::Limit;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub struct Sqlite;

impl Driver for Sqlite {
    fn read<'a>(&'a self, ds: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Reader>> {
        Box::pin(async move { Ok(Box::new(File::open(ds).await?) as Box<dyn Reader>) })
    }

    fn write<'a>(&'a self, _: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Writer>> {
        Box::pin(async { Err(pick("Questa versione non scrive ancora nei database SQLite", "This version does not write to SQLite databases yet").into()) })
    }

    fn test<'a>(&'a self, ds: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, TestReport> {
        Box::pin(test(ds))
    }
}

/// How long the rows of a table may take: a condition can be a query that never ends.
const ROWS_LIMIT: Duration = Duration::from_secs(15);

/// The connection that reads.
struct File {
    db: Arc<Mutex<Connection>>,
    server: Server,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

impl File {
    async fn open(ds: &Datasource) -> Result<File, String> {
        let path = ds.file()?;
        // What the confirmation of a protected environment must match.
        let database = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let db = blocking(move || open(&path)).await?;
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

/// Opens a file that is there, read-only whatever the datasource says: SQLite refuses every write.
fn open(path: &Path) -> Result<Connection, String> {
    let shown = path.display();
    match std::fs::metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(tr!("Il file {shown} non esiste", "The file {shown} does not exist")),
        Err(e) => return Err(format!("{shown}: {e}")),
        Ok(m) if m.is_dir() => return Err(tr!("{shown} è una cartella, non un file", "{shown} is a folder, not a file")),
        Ok(_) => {}
    }
    // The flags, not `mode=ro` in an address: with that one `ATTACH` still creates files.
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("{shown}: {}", text(&e)))?;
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
    let server = File::open(ds).await?.server;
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

/// SQLite keeps the text of what was created: the dialect reads it as it reads a file.
fn read_schema(c: &Connection, ds: &Datasource) -> Result<ReadSchema, String> {
    let language = Dialect::Sqlite.compare_language()?;
    // Indexes and triggers go with their table. The tables a virtual table keeps for itself are not the user's.
    let sql = "SELECT tbl_name, name, sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
               AND tbl_name NOT IN (SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'shadow') ORDER BY rowid";
    let read = || -> rusqlite::Result<Vec<(String, String, String)>> { c.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect() };
    let objects = read().map_err(|e| text(&e))?;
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
                if s.iter().any(|s| matches!(s.item, Item::Table(_))) && language.leaves_out_comments(sql) {
                    commented.push(owner);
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
        let columns: Vec<String> = stmt.column_names().into_iter().map(String::from).collect();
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
