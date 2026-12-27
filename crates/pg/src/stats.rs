//! Usage statistics for the MCP tool `stats` (SPEC §7.1), read-only: table activity, indexes never
//! scanned, and the heaviest statements when `pg_stat_statements` is installed.

use crate::connect::Reader;
use open_schema_core::datasource::{included, Datasource};
use open_schema_core::model::QName;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TableStats {
    pub table: String,
    pub live_rows: i64,
    pub dead_rows: i64,
    pub seq_scans: i64,
    pub seq_rows_read: i64,
    pub index_scans: i64,
    pub size_bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UnusedIndex {
    pub table: String,
    pub index: String,
    pub size_bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StatementStats {
    /// Normalized by pg_stat_statements (constants replaced by `$n`).
    pub query: String,
    pub calls: i64,
    pub total_ms: f64,
    pub mean_ms: f64,
    pub rows: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stats {
    pub tables: Vec<TableStats>,
    pub unused_indexes: Vec<UnusedIndex>,
    /// `None` when the extension is not installed.
    pub statements: Option<Vec<StatementStats>>,
}

const TABLES: &str = "SELECT schemaname::text, relname::text, n_live_tup, n_dead_tup, seq_scan, seq_tup_read, coalesce(idx_scan, 0), pg_total_relation_size(relid) \
FROM pg_stat_user_tables ORDER BY seq_tup_read DESC, relname LIMIT 500";

const UNUSED: &str = "SELECT s.schemaname::text, s.relname::text, s.indexrelname::text, pg_relation_size(s.indexrelid) \
FROM pg_stat_user_indexes s JOIN pg_index i ON i.indexrelid = s.indexrelid \
WHERE s.idx_scan = 0 AND NOT i.indisunique AND NOT i.indisprimary ORDER BY 4 DESC LIMIT 200";

const STATEMENTS: &str = "SELECT query, calls, total_exec_time, mean_exec_time, rows FROM pg_stat_statements \
WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
AND query ~* '^\\s*(select|insert|update|delete|with|merge|values|table)\\M' ORDER BY total_exec_time DESC LIMIT 20";

pub async fn stats(c: &mut Reader, ds: &Datasource) -> Result<Stats, String> {
    let keep = |s: &str, t: &str| included(ds, &QName::new(s, t));
    let tx = c.read_only().await?;
    let err = |e: tokio_postgres::Error| crate::connect::error_text(&e);
    let tables = tx
        .query(TABLES, &[])
        .await
        .map_err(err)?
        .iter()
        .filter(|r| keep(r.get(0), r.get(1)))
        .map(|r| TableStats {
            table: format!("{}.{}", r.get::<_, String>(0), r.get::<_, String>(1)),
            live_rows: r.get(2),
            dead_rows: r.get(3),
            seq_scans: r.get(4),
            seq_rows_read: r.get(5),
            index_scans: r.get(6),
            size_bytes: r.get(7),
        })
        .collect();
    let unused_indexes = tx
        .query(UNUSED, &[])
        .await
        .map_err(err)?
        .iter()
        .filter(|r| keep(r.get(0), r.get(1)))
        .map(|r| UnusedIndex { table: format!("{}.{}", r.get::<_, String>(0), r.get::<_, String>(1)), index: r.get(2), size_bytes: r.get(3) })
        .collect();
    let has_ext = tx.query_one("SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_stat_statements')", &[]).await.map_err(err)?.get::<_, bool>(0);
    // The extension can be installed but not preloaded: then reading it fails, which is not an error here.
    let statements = if has_ext {
        tx.query(STATEMENTS, &[]).await.ok().map(|rows| {
            rows.iter().map(|r| StatementStats { query: r.get(0), calls: r.get(1), total_ms: r.get(2), mean_ms: r.get(3), rows: r.get(4) }).collect()
        })
    } else {
        None
    };
    let _ = tx.rollback().await;
    Ok(Stats { tables, unused_indexes, statements })
}
