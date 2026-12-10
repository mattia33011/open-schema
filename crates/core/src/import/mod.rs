//! Importers: other tools' models and other dialects' DDL into a Project (SPEC §3.5).

pub mod clone;
pub mod dbs;
pub mod foreign;
pub mod plan;

use serde::{Deserialize, Serialize};

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Converted as is, or left out on purpose (system objects).
    Info,
    /// Converted with an approximation.
    Warning,
    /// Not converted.
    Lost,
}

/// One line of an import report.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportItem {
    pub level: Level,
    /// The object concerned (`schema.table`, a diagram…), empty for the whole model.
    pub object: String,
    pub message: String,
}
