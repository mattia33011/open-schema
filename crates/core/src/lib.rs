//! open-schema core: the Schema SQL model, its canonical reading/writing, and Project folders.

// `tr!` names this crate by its path, inside it too.
extern crate self as open_schema_core;
pub use open_schema_tr::tr;

pub mod compare;
pub mod datasource;
pub mod ddl;
pub mod dialect;
pub mod export;
pub mod flyway;
pub mod git;
pub mod import;
pub mod lang;
pub mod lint;
pub mod model;
pub mod ops;
pub mod plan;
pub mod project;
pub mod reading;
pub mod review;
pub mod session;
pub mod sql;
