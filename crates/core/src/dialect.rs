//! The native dialect of a Project and the dialect of a datasource. Reading one from text is the only
//! place that accepts or refuses it: whoever opens a Project or a datasource goes through here.

use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::str::FromStr;

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Dialect {
    #[default]
    Postgres,
    Mysql,
    Mariadb,
    Mssql,
    Sqlite,
}

impl Dialect {
    pub const ALL: [Dialect; 5] = [Self::Postgres, Self::Mysql, Self::Mariadb, Self::Mssql, Self::Sqlite];

    pub fn as_str(self) -> &'static str {
        ["postgres", "mysql", "mariadb", "mssql", "sqlite"][self as usize]
    }

    /// The name people know it by.
    pub fn label(self) -> &'static str {
        ["PostgreSQL", "MySQL", "MariaDB", "SQL Server", "SQLite"][self as usize]
    }

    /// Whether distributed builds open it.
    pub fn released(self) -> bool {
        matches!(self, Self::Postgres | Self::Sqlite)
    }

    /// Whether this build opens it: unreleased dialects open in tests and development builds
    /// (`cargo run`, `tauri dev`), never in distributed ones, which are built in release.
    pub fn supported(self) -> bool {
        self.supported_in(cfg!(debug_assertions))
    }

    /// [`Dialect::supported`] for a development build or a distributed one.
    pub fn supported_in(self, development: bool) -> bool {
        self.released() || development
    }
}

/// Where the database of a datasource is.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Server,
    File,
}

/// What the user can choose when applying a plan, named as in [`crate::plan::PlanOptions`].
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ApplyChoices {
    /// Whether everything runs in one transaction; without the choice it always does.
    pub single_transaction: bool,
    /// Indexes built while the table is in use.
    pub concurrently: bool,
    /// Checks and foreign keys verified after they are added.
    pub not_valid: bool,
}

/// What a database can do, where shared code or the interface depends on it: to show or hide
/// something, warn, or choose a path. How something is done stays inside the dialect and the driver.
/// It is the same for every version, and known without a connection.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    pub source: Source,
    pub schemas: bool,
    /// Owners, roles and grants.
    pub roles: bool,
    /// Whether the database keeps the comments; without it only the Project has them.
    pub comments: bool,
    /// Whether a transaction rolls back changes to the schema too.
    pub transactional_ddl: bool,
    pub apply: ApplyChoices,
    /// Kinds of object, as [`crate::model::Opaque::kind`] names them; every database has tables.
    #[cfg_attr(feature = "ts", ts(type = "Array<string>"))]
    pub objects: &'static [&'static str],
    /// The types offered for a column; the first is for the key of a new table. An empty one says that
    /// a column may have none.
    #[cfg_attr(feature = "ts", ts(type = "Array<string>"))]
    pub types: &'static [&'static str],
    /// Bytes a name can have, when there is a limit.
    pub max_name: Option<u32>,
    /// Whether a column can number itself, with a sequence behind it.
    pub identity: bool,
    /// Options of its own on tables, columns and constraints: shown, not edited.
    pub native_options: bool,
    /// Whether SQL of other databases is converted into it.
    pub import: bool,
}

/// A dialect as the interface sees it: what to call it and what to show for it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DialectInfo {
    pub id: Dialect,
    pub label: &'static str,
    pub capabilities: Capabilities,
}

impl Dialect {
    /// The dialects a new Project can have, the default one first: those this build opens and knows.
    pub fn offered() -> Vec<DialectInfo> {
        Self::offered_in(cfg!(debug_assertions))
    }

    /// [`Dialect::offered`] for a development build or a distributed one.
    pub fn offered_in(development: bool) -> Vec<DialectInfo> {
        let known = |id: Self| Some(DialectInfo { id, label: id.label(), capabilities: id.capabilities().ok()? });
        Self::ALL.into_iter().filter(|d| d.supported_in(development)).filter_map(known).collect()
    }

    /// The error says that this version does not know the dialect yet.
    pub fn capabilities(self) -> Result<Capabilities, String> {
        match self {
            Self::Postgres => Ok(Capabilities {
                source: Source::Server,
                schemas: true,
                roles: true,
                comments: true,
                transactional_ddl: true,
                apply: ApplyChoices { single_transaction: true, concurrently: true, not_valid: true },
                objects: &["extension", "schema", "type", "sequence", "function", "view", "trigger"],
                types: &[
                    "bigint", "integer", "smallint", "numeric", "real", "double precision", "varchar(255)", "char(1)", "text", "boolean", "date", "time", "timestamp",
                    "timestamptz", "interval", "uuid", "jsonb", "bytea", "text[]",
                ],
                max_name: Some(63),
                identity: true,
                native_options: false,
                import: true,
            }),
            Self::Sqlite => Ok(Capabilities {
                source: Source::File,
                schemas: false,
                roles: false,
                comments: false,
                transactional_ddl: true,
                apply: ApplyChoices { single_transaction: false, concurrently: false, not_valid: false },
                objects: &["view", "trigger"],
                types: &["INTEGER", "TEXT", "REAL", "BLOB", "NUMERIC", ""],
                max_name: None,
                identity: false,
                native_options: true,
                import: false,
            }),
            Self::Mysql | Self::Mariadb | Self::Mssql => Err(self.not_read()),
        }
    }

    pub(crate) fn not_read(self) -> String {
        crate::tr!("il dialetto {self} non è ancora letto", "dialect {self} is not read yet")
    }
}

impl fmt::Display for Dialect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Dialect {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        let supported = || Self::ALL.into_iter().filter(|d| d.supported());
        supported().find(|d| d.as_str() == name).ok_or_else(|| {
            let list = supported().map(Self::as_str).collect::<Vec<_>>().join(", ");
            crate::tr!("dialetto {name} non supportato: quelli supportati sono {list}", "dialect {name} is not supported: the supported ones are {list}")
        })
    }
}

impl<'de> Deserialize<'de> for Dialect {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}
