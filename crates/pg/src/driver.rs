//! PostgreSQL behind the driver interface.

use crate::connect::{connect_reader, connect_writer, error_text, test, Link, Reader, Writer};
use crate::introspect::{read_schema, schema_names};
use open_schema_core::datasource::Datasource;
use open_schema_core::model::QName;
use open_schema_db::driver::{self, Answer, Driver, Ran, ReadSchema, Server, Stats, TableRows, TestReport};
use open_schema_db::secret::Password;
use std::time::Instant;
use tokio_postgres::SimpleQueryMessage;

pub struct Postgres;

impl Driver for Postgres {
    fn read<'a>(&'a self, ds: &'a Datasource, password: Option<&'a Password>) -> Answer<'a, Box<dyn driver::Reader>> {
        Box::pin(async move { Ok(Box::new(connect_reader(ds, password).await?) as Box<dyn driver::Reader>) })
    }

    fn write<'a>(&'a self, ds: &'a Datasource, password: Option<&'a Password>) -> Answer<'a, Box<dyn driver::Writer>> {
        Box::pin(async move { Ok(Box::new(connect_writer(ds, password).await?) as Box<dyn driver::Writer>) })
    }

    fn test<'a>(&'a self, ds: &'a Datasource, password: Option<&'a Password>) -> Answer<'a, TestReport> {
        Box::pin(test(ds, password))
    }
}

async fn schema(link: &mut Link, ds: &Datasource, scope: &[String], grants: bool) -> Result<ReadSchema, String> {
    let ds = Datasource { scope: scope.to_vec(), ..ds.clone() };
    read_schema(link, &ds, grants).await
}

impl driver::Reader for Reader {
    fn server(&self) -> &Server {
        &self.server
    }

    fn schema<'a>(&'a mut self, ds: &'a Datasource, scope: &'a [String], grants: bool) -> Answer<'a, ReadSchema> {
        Box::pin(schema(self.link(), ds, scope, grants))
    }

    fn schemas(&mut self) -> Answer<'_, Option<Vec<(String, u32)>>> {
        Box::pin(async { schema_names(self).await.map(Some) })
    }

    fn rows<'a>(&'a mut self, table: &'a QName, filter: &'a str, limit: u32) -> Answer<'a, TableRows> {
        Box::pin(rows(self, table, filter, limit))
    }

    fn counts<'a>(&'a mut self, queries: &'a [String]) -> Answer<'a, Vec<Result<i64, String>>> {
        Box::pin(counts(self, queries))
    }

    fn stats<'a>(&'a mut self, ds: &'a Datasource, scope: &'a [String]) -> Answer<'a, Option<Stats>> {
        Box::pin(async move { crate::stats::stats(self, &Datasource { scope: scope.to_vec(), ..ds.clone() }).await.map(Some) })
    }
}

impl driver::Writer for Writer {
    fn server(&self) -> &Server {
        &self.server
    }

    fn schema<'a>(&'a mut self, ds: &'a Datasource, scope: &'a [String], grants: bool) -> Answer<'a, ReadSchema> {
        Box::pin(schema(&mut self.link, ds, scope, grants))
    }

    fn begin(&mut self) -> Answer<'_, ()> {
        Box::pin(control(self, "BEGIN"))
    }

    fn run<'a>(&'a mut self, sql: &'a str) -> Answer<'a, Ran> {
        Box::pin(async move { Ok(run(self, sql).await) })
    }

    fn count<'a>(&'a mut self, sql: &'a str) -> Answer<'a, i64> {
        Box::pin(count(self, sql))
    }

    fn commit(&mut self) -> Answer<'_, ()> {
        Box::pin(control(self, "COMMIT"))
    }

    fn rollback(&mut self) -> Answer<'_, ()> {
        Box::pin(control(self, "ROLLBACK"))
    }
}

/// READ ONLY transaction, one statement, 15 s limit: a condition cannot change anything.
async fn rows(c: &mut Reader, table: &QName, filter: &str, limit: u32) -> Result<TableRows, String> {
    let tx = c.read_only().await?;
    tx.batch_execute("SET LOCAL statement_timeout = '15s'").await.map_err(|e| e.to_string())?;
    let name = open_schema_core::sql::pg::quote_qname(table);
    let cols = tx
        .query("SELECT attname::text FROM pg_attribute WHERE attrelid = $1::text::regclass AND attnum > 0 AND NOT attisdropped ORDER BY attnum", &[&name])
        .await
        .map_err(|e| e.as_db_error().map_or_else(|| e.to_string(), |d| d.message().to_string()))?;
    let columns: Vec<String> = cols.iter().map(|r| r.get(0)).collect();
    if columns.is_empty() {
        return Err(open_schema_core::tr!("{table} non ha colonne leggibili", "{table} has no readable columns"));
    }
    let list = columns.iter().map(|c| format!("{}::text", open_schema_core::sql::pg::quote_ident(c))).collect::<Vec<_>>().join(", ");
    let filter = filter.trim();
    // The newline keeps a trailing `--` comment in the condition from swallowing the parenthesis.
    let wher = if filter.is_empty() { String::new() } else { format!(" WHERE ({filter}\n)") };
    let sql = format!("SELECT {list} FROM {name}{wher} LIMIT {}", limit);
    let rows = tx.query(&sql, &[]).await.map_err(|e| e.as_db_error().map_or_else(|| e.to_string(), |d| d.message().to_string()))?;
    let rows = rows.iter().map(|r| (0..columns.len()).map(|i| r.get::<_, Option<String>>(i)).collect()).collect();
    Ok(TableRows { columns, rows })
}

async fn counts(c: &mut Reader, queries: &[String]) -> Result<Vec<Result<i64, String>>, String> {
    let mut results = vec![];
    let tx = c.read_only().await?;
    for sql in queries {
        // A failed check (e.g. on a name a rename in the plan introduces) must not abort the others.
        let _ = tx.batch_execute("SAVEPOINT impact").await;
        let r = tx.query_one(sql.as_str(), &[]).await.map(|row| row.get::<_, i64>(0)).map_err(|e| error_text(&e));
        let _ = tx.batch_execute(if r.is_ok() { "RELEASE SAVEPOINT impact" } else { "ROLLBACK TO SAVEPOINT impact" }).await;
        results.push(r);
    }
    // A read-only transaction has nothing to keep.
    let _ = tx.rollback().await;
    Ok(results.into_iter().map(|r| r.map_err(|e| c.redact(&e))).collect())
}

async fn count(c: &mut Writer, sql: &str) -> Result<i64, String> {
    let answer = c.link.simple_query(sql).await.map_err(|e| c.link.err(&e))?;
    let number = answer.iter().find_map(|m| match m {
        SimpleQueryMessage::Row(r) => r.get(0).and_then(|v| v.parse().ok()),
        _ => None,
    });
    number.ok_or_else(|| open_schema_core::lang::pick("la risposta non è un numero", "the answer is not a number").into())
}

async fn control(c: &mut Writer, sql: &str) -> Result<(), String> {
    run(c, sql).await.result.map(|_| ())
}

async fn run(c: &mut Writer, sql: &str) -> Ran {
    let t = Instant::now();
    let r = c.link.simple_query(sql).await;
    let ms = t.elapsed().as_millis().min(u32::MAX as u128) as u32;
    // Notices travel on the connection task: give it a moment to deliver them.
    tokio::task::yield_now().await;
    let notices = c.link.notices();
    let result = match r {
        Ok(msgs) => Ok(msgs.iter().rev().find_map(|m| match m {
            SimpleQueryMessage::CommandComplete(n) => Some(*n).filter(|n| *n > 0),
            _ => None,
        })),
        Err(e) => Err(c.link.err(&e)),
    };
    Ran { result, ms, notices }
}
