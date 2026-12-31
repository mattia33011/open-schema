//! In-memory model of the Schema SQL (SPEC §2, §3.1).
//!
//! Expressions (defaults, checks) and index definitions are kept as canonical SQL text produced by
//! the Postgres deparser, so two semantically equal sources compare equal.

use crate::dialect::Dialect;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Schema-qualified object name. Unqualified names in the source resolve to `public`.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct QName {
    pub schema: String,
    pub name: String,
}

impl QName {
    pub fn new(schema: impl Into<String>, name: impl Into<String>) -> Self {
        Self { schema: schema.into(), name: name.into() }
    }
}

impl fmt::Display for QName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.schema, self.name)
    }
}

/// One `-- @key value` line, kept verbatim (after the leading `--`, trimmed) so unknown or malformed
/// annotations survive a rewrite unchanged.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotation {
    pub raw: String,
}

impl Annotation {
    /// `raw` is the comment text without the leading `--`, e.g. `@prior old_name`.
    pub fn new(raw: impl Into<String>) -> Self {
        Self { raw: raw.into().trim().to_string() }
    }

    /// The key without `@`, if the line is well formed (`@` followed by `[a-z][a-z0-9-]*`).
    pub fn key(&self) -> Option<&str> {
        let rest = self.raw.strip_prefix('@')?;
        let key = rest.split_whitespace().next()?;
        let ok = key.starts_with(|c: char| c.is_ascii_lowercase())
            && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        ok.then_some(key)
    }

    pub fn value(&self) -> &str {
        match self.key() {
            Some(k) => self.raw[1 + k.len()..].trim(),
            None => "",
        }
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Identity {
    Always,
    ByDefault,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generated {
    pub expr: String,
    /// `STORED`; otherwise `VIRTUAL` (Postgres 18).
    pub stored: bool,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// Canonical short Postgres type, e.g. `bigint`, `varchar(35)`, `timestamptz`, `text[]`.
    pub data_type: String,
    pub not_null: bool,
    /// The name of its `NOT NULL`, where someone gave it one. PostgreSQL keeps it from 18.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub not_null_name: Option<String>,
    pub default: Option<String>,
    pub identity: Option<Identity>,
    /// `GENERATED ALWAYS AS (expr) STORED | VIRTUAL`.
    pub generated: Option<Generated>,
    pub collation: Option<String>,
    pub comment: Option<String>,
    /// What only the native dialect has, as written in it (e.g. `ON UPDATE CURRENT_TIMESTAMP`). For PostgreSQL only `NOT NULL NOT VALID`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub native_options: Vec<String>,
    pub annotations: Vec<Annotation>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConstraintKind {
    PrimaryKey { columns: Vec<String> },
    Unique { columns: Vec<String>, nulls_not_distinct: bool },
    Check { expr: String },
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constraint {
    pub name: String,
    pub kind: ConstraintKind,
    /// What only the native dialect has, as written in it (e.g. `ON CONFLICT REPLACE`). For PostgreSQL only `NOT VALID` of a check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub native_options: Vec<String>,
    /// `COMMENT ON` it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub comment: Option<String>,
    pub annotations: Vec<Annotation>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FkAction {
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_table: QName,
    pub ref_columns: Vec<String>,
    pub on_delete: FkAction,
    pub on_update: FkAction,
    pub match_full: bool,
    pub deferrable: bool,
    pub initially_deferred: bool,
    pub not_valid: bool,
    /// `COMMENT ON` it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub comment: Option<String>,
    pub annotations: Vec<Annotation>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    pub name: String,
    pub unique: bool,
    /// Plain column references among the index elements, in order (expressions are skipped).
    pub columns: Vec<String>,
    /// Canonical `CREATE INDEX …` statement (deparsed, without the trailing `;`).
    pub definition: String,
    /// `COMMENT ON` it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub comment: Option<String>,
    pub annotations: Vec<Annotation>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub name: QName,
    pub columns: Vec<Column>,
    pub constraints: Vec<Constraint>,
    pub foreign_keys: Vec<ForeignKey>,
    pub indexes: Vec<Index>,
    pub comment: Option<String>,
    pub owner: Option<String>,
    /// What only the native dialect has, as written in it (e.g. `STRICT`). Always empty for PostgreSQL.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub native_options: Vec<String>,
    pub annotations: Vec<Annotation>,
}

impl Table {
    pub fn new(name: QName) -> Self {
        Self {
            name,
            columns: vec![],
            constraints: vec![],
            foreign_keys: vec![],
            indexes: vec![],
            comment: None,
            owner: None,
            native_options: vec![],
            annotations: vec![],
        }
    }
}

/// A statement kept as verbatim SQL (views, functions, triggers, sequences, rare objects, and any
/// table statement the model does not cover). Never rewritten (SPEC §2.2).
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opaque {
    /// Short kind used for file placement, e.g. `view`, `function`, `type`, `table`, `other`.
    pub kind: String,
    pub name: Option<QName>,
    /// Statement text without the trailing `;`.
    pub sql: String,
    pub annotations: Vec<Annotation>,
    /// Project-relative file it was read from; objects without a canonical place go back there.
    pub source: Option<String>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    /// Stable rule id (SPEC §3.3), e.g. `invalid-file`, `bad-annotation`.
    pub code: String,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    /// What the issue is about: `schema.table`, `schema.table.column`, `schema.view`…
    #[serde(default)]
    pub object: Option<String>,
    /// A suggested replacement (e.g. a Postgres type for an unknown one).
    #[serde(default)]
    pub fix: Option<String>,
}

/// Everything read from a Project's `schema/` folder.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schema {
    /// The dialect it was read with: types and expressions are written in it.
    #[serde(default)]
    pub dialect: Dialect,
    pub tables: BTreeMap<QName, Table>,
    pub opaque: Vec<Opaque>,
    /// Project-relative file each table was read from (not part of the model's meaning).
    #[serde(skip)]
    pub table_sources: BTreeMap<QName, String>,
    /// Who owns each function of a database and who may run it, by signature. The Project does not manage it:
    /// it is never a difference, and a function that has to be created again gets it back.
    #[serde(skip)]
    pub function_rights: BTreeMap<String, FunctionRights>,
    /// Who owns each type of a database: as above.
    #[serde(skip)]
    pub type_owners: BTreeMap<QName, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionRights {
    pub owner: String,
    /// The roles that may run it, and whether they may let others. `None`: `PUBLIC`.
    pub granted: Vec<(Option<String>, bool)>,
    /// The roles that get it with every new function, and may not run this one.
    pub revoked: Vec<Option<String>>,
}

impl Schema {
    /// The tables and objects a text like `schema.name` or `schema.name.column` may be about. Schemas
    /// and names can have dots, so it cannot be split; it may even fit more than one.
    pub fn named<'a>(&'a self, text: &'a str) -> impl Iterator<Item = &'a QName> {
        let fits = move |q: &&QName| {
            let rest = text.strip_prefix(q.schema.as_str()).and_then(|t| t.strip_prefix('.')).and_then(|t| t.strip_prefix(q.name.as_str()));
            rest.is_some_and(|r| r.is_empty() || r.starts_with('.'))
        };
        self.tables.keys().chain(self.opaque.iter().filter_map(|o| o.name.as_ref())).filter(fits)
    }
}
