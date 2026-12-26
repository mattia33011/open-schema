//! open-schema PostgreSQL datasources (SPEC §5): connection, introspection, apply and
//! statistics. Everything reading the database runs in a `READ ONLY` transaction.

pub mod apply;
pub mod connect;
pub mod flow;
pub mod introspect;
pub mod stats;
