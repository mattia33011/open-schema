//! Reading and writing the Schema SQL (SPEC §2).

pub mod assemble;
pub mod pg;
pub mod read;
pub mod rewrite;
pub mod write;

pub use assemble::assemble;
pub use read::parse_file;
pub use write::{write_opaque, write_table};
