//! What a database driver provides. The driver connects, reads and runs statements: it knows nothing
//! of Projects, baselines or Sync, and does not decide which SQL to generate.
//!
//! What goes in and out is plain data that can be serialised, with no type of a database library: a
//! driver may one day run in a process of its own. Errors never contain the password.

use crate::secret::Password;
use open_schema_core::compare::{follow_names, follow_project, follow_serials, Baseline, PlainTable};
use open_schema_core::datasource::Datasource;
use open_schema_core::model::{QName, Schema};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;

/// The answer of a driver, which arrives later.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

pub trait Driver: Send + Sync {
    /// Opens the connection that reads. The database itself has to refuse every write on it.
    fn read<'a>(&'a self, ds: &'a Datasource, password: Option<&'a Password>) -> Answer<'a, Box<dyn Reader>>;

    /// Opens the connection that writes: only Apply asks for it.
    fn write<'a>(&'a self, ds: &'a Datasource, password: Option<&'a Password>) -> Answer<'a, Box<dyn Writer>>;

    /// "Test connection": version, latency, what the user may do.
    fn test<'a>(&'a self, ds: &'a Datasource, password: Option<&'a Password>) -> Answer<'a, TestReport>;
}

/// The connection that reads.
pub trait Reader: Send + Sync {
    fn server(&self) -> &Server;

    /// The schema, limited to the schemas in `scope` (empty = all) and to what `ds` includes.
    /// `grants`: privileges too.
    fn schema<'a>(&'a mut self, ds: &'a Datasource, scope: &'a [String], grants: bool) -> Answer<'a, ReadSchema>;

    /// The schemas with their number of tables; `None` for a database that has no schemas.
    fn schemas(&mut self) -> Answer<'_, Option<Vec<(String, u32)>>> {
        Box::pin(async { Ok(None) })
    }

    /// Up to `limit` rows of `table`, those matching the SQL condition `filter` (may be empty).
    fn rows<'a>(&'a mut self, table: &'a QName, filter: &'a str, limit: u32) -> Answer<'a, TableRows>;

    /// Runs queries that return one number each. One that fails does not stop the others.
    fn counts<'a>(&'a mut self, queries: &'a [String]) -> Answer<'a, Vec<Result<i64, String>>>;

    /// Usage statistics; `None` for a database that does not give them.
    fn stats<'a>(&'a mut self, _ds: &'a Datasource, _scope: &'a [String]) -> Answer<'a, Option<Stats>> {
        Box::pin(async { Ok(None) })
    }
}

/// The connection that writes.
pub trait Writer: Send + Sync {
    fn server(&self) -> &Server;

    /// As [`Reader::schema`]: Apply reads the schema again before and after.
    fn schema<'a>(&'a mut self, ds: &'a Datasource, scope: &'a [String], grants: bool) -> Answer<'a, ReadSchema>;

    fn begin(&mut self) -> Answer<'_, ()>;

    /// Runs one statement. What the database refuses is in [`Ran::result`].
    fn run<'a>(&'a mut self, sql: &'a str) -> Answer<'a, Ran>;

    /// Runs a query that returns one number, inside the transaction if one is open.
    fn count<'a>(&'a mut self, sql: &'a str) -> Answer<'a, i64>;

    fn commit(&mut self) -> Answer<'_, ()>;

    fn rollback(&mut self) -> Answer<'_, ()>;

    /// Copies the whole database and says where the copy is. Only for the plans that ask for it.
    fn backup(&mut self) -> Answer<'_, String> {
        Box::pin(async { Err(open_schema_core::lang::pick("Questo database non si può copiare", "This database cannot be copied").into()) })
    }
}

/// The database a connection reached.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Server {
    /// e.g. `18.1`.
    pub version: String,
    /// What the confirmation of a protected environment must match.
    pub database: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadSchema {
    #[serde(with = "schema_lists")]
    pub schema: Schema,
    /// The tables of `schema` kept as text only for their options, without them.
    pub plain: Vec<PlainTable>,
    /// Objects that could not be read.
    pub warnings: Vec<String>,
    /// The tables whose text in the database has comments, with how many: they are not in `schema`.
    #[serde(default)]
    pub commented: Vec<(QName, u32)>,
}

impl ReadSchema {
    /// The database as `project` is compared with it, and the warnings.
    pub fn following(mut self, project: &Schema, base: Option<&Baseline>) -> (Schema, Vec<String>) {
        self.warnings.extend(follow_serials(project, base, &mut self.schema));
        self.warnings.extend(follow_project(project, base, &mut self.schema, &self.plain));
        follow_names(project, &mut self.schema);
        (self.schema, self.warnings)
    }
}

/// A [`Schema`] has names as keys, which JSON does not: it is written as lists.
mod schema_lists {
    use super::*;
    use open_schema_core::dialect::Dialect;
    use open_schema_core::model::{FunctionRights, Opaque, Table};
    use std::collections::BTreeMap;

    pub fn serialize<S: serde::Serializer>(x: &Schema, s: S) -> Result<S::Ok, S::Error> {
        (x.dialect, x.tables.iter().collect::<Vec<_>>(), &x.opaque, x.table_sources.iter().collect::<Vec<_>>(), &x.function_rights, x.type_owners.iter().collect::<Vec<_>>()).serialize(s)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Schema, D::Error> {
        type Lists = (Dialect, Vec<(QName, Table)>, Vec<Opaque>, Vec<(QName, String)>, BTreeMap<String, FunctionRights>, Vec<(QName, String)>);
        let (dialect, tables, opaque, sources, function_rights, type_owners) = Lists::deserialize(d)?;
        Ok(Schema { dialect, tables: tables.into_iter().collect(), opaque, table_sources: sources.into_iter().collect(), function_rights, type_owners: type_owners.into_iter().collect() })
    }
}

/// How a statement went.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ran {
    /// The rows the command reported, when it reports any, or the error of the database.
    pub result: Result<Option<u64>, String>,
    pub ms: u32,
    pub notices: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TestReport {
    pub version: String,
    pub latency_ms: u32,
    pub database: String,
    pub user: String,
    pub superuser: bool,
    /// May create schemas in the database.
    pub can_create: bool,
    /// The server gives read-only sessions (`default_transaction_read_only` or a standby).
    pub read_only: bool,
    /// The connection is encrypted.
    pub ssl: bool,
    /// What works, but the user has to know: e.g. a file that cannot be written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Rows of one table, every value as text (`None` = NULL).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableRows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableStats {
    pub table: String,
    pub live_rows: i64,
    pub dead_rows: i64,
    pub seq_scans: i64,
    pub seq_rows_read: i64,
    pub index_scans: i64,
    pub size_bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnusedIndex {
    pub table: String,
    pub index: String,
    pub size_bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatementStats {
    /// Normalized by pg_stat_statements (constants replaced by `$n`).
    pub query: String,
    pub calls: i64,
    pub total_ms: f64,
    pub mean_ms: f64,
    pub rows: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub tables: Vec<TableStats>,
    pub unused_indexes: Vec<UnusedIndex>,
    /// `None` when the extension is not installed.
    pub statements: Option<Vec<StatementStats>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_schema_core::sql::{assemble, parse_file};
    use serde::de::DeserializeOwned;
    use std::fmt::Debug;

    fn same<T: Serialize + DeserializeOwned + PartialEq + Debug>(x: T) {
        assert_eq!(serde_json::from_str::<T>(&serde_json::to_string(&x).unwrap()).unwrap(), x);
    }

    #[test]
    fn what_crosses_the_interface_survives_json() {
        let sql = "CREATE SCHEMA a;\nCREATE TABLE a.\"T x\" (id int PRIMARY KEY, n text DEFAULT 'a\"b' NOT NULL);\nCREATE TABLE a.u (id int REFERENCES a.\"T x\" (id));\nCREATE VIEW a.v AS SELECT id FROM a.u;\nGRANT SELECT ON TABLE a.v TO r;";
        let (mut schema, issues) = assemble(vec![("schema/db.sql".into(), parse_file(sql).unwrap().0)]);
        schema.function_rights.insert("a.f(int4)".into(), open_schema_core::model::FunctionRights { owner: "o".into(), granted: vec![(None, false), (Some("r".into()), true)], revoked: vec![Some("s".into())] });
        schema.type_owners.insert(QName::new("a", "t"), "o".into());
        assert!(issues.is_empty() && schema.tables.len() == 2 && schema.table_sources.len() == 2 && schema.opaque.len() == 3, "{schema:?}");
        let plain = vec![PlainTable { table: schema.tables.values().next().unwrap().clone(), options: vec!["fillfactor=50".into()], attached: None }];
        same(ReadSchema { schema, plain, warnings: vec!["w".into()], commented: vec![] });
        #[cfg(debug_assertions)] // Other dialects are read only in development builds.
        same(ReadSchema { schema: Schema { dialect: open_schema_core::dialect::Dialect::Sqlite, ..Schema::default() }, plain: vec![], warnings: vec![], commented: vec![] });
        same(Server { version: "18.1".into(), database: "shop".into() });
        same(vec![Ran { result: Ok(Some(3)), ms: 2, notices: vec!["NOTICE: n".into()] }, Ran { result: Err("boom".into()), ms: 0, notices: vec![] }]);
        same(TestReport { version: "18.1".into(), latency_ms: 1, database: "d".into(), user: "u".into(), superuser: true, can_create: false, read_only: true, ssl: false, warnings: vec!["w".into()] });
        same(TableRows { columns: vec!["a".into()], rows: vec![vec![None], vec![Some("x".into())]] });
        same::<Vec<Result<i64, String>>>(vec![Ok(-1), Err("e".into())]);
        let t = TableStats { table: "a.t".into(), live_rows: 1, dead_rows: 2, seq_scans: 3, seq_rows_read: 4, index_scans: 5, size_bytes: 6 };
        let s = StatementStats { query: "SELECT $1".into(), calls: 1, total_ms: 0.5, mean_ms: 0.5, rows: 1 };
        same(Some(Stats { tables: vec![t], unused_indexes: vec![UnusedIndex { table: "a.t".into(), index: "i".into(), size_bytes: 1 }], statements: Some(vec![s]) }));
        // The chosen schemas are a separate argument because a datasource does not carry them.
        let mut ds = crate::secret::sample("d");
        same(ds.clone());
        ds.scope = vec!["a".into()];
        assert!(!serde_json::to_string(&ds).unwrap().contains("scope"));
    }
}
