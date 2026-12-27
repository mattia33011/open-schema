//! Reading and writing the Schema SQL (SPEC §2).

pub mod assemble;
pub mod language;
pub mod pg;
pub mod postgres;
pub mod read;
pub mod rewrite;
pub mod write;

pub use assemble::assemble;
pub use language::Language;
pub use read::parse_file;
pub use write::{write_opaque, write_table};
