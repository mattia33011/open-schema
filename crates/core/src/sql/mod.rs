//! Reading and writing the Schema SQL (SPEC §2).

mod alike;
mod calls;
pub mod assemble;
mod comments;
pub(crate) mod constants;
pub(crate) mod facts;
mod flyway;
mod grant;
pub mod language;
pub mod pg;
mod order;
mod partitions;
pub mod plan;
pub mod postgres;
pub mod read;
pub mod rewrite;
mod sqlite;
pub(crate) mod same;
mod script;
mod serial;
mod part_comments;
mod table_parts;
mod trigger_states;
mod text_table;
pub mod write;

pub use assemble::assemble;
pub use language::{CompareLanguage, Language, MigrationLanguage, ScriptLanguage};
pub use read::parse_file;
pub use write::{write_opaque, write_table};
