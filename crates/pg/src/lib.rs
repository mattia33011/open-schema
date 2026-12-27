//! open-schema PostgreSQL datasources (SPEC §5): connection, introspection, apply and
//! statistics. Everything that reads uses a connection the server keeps read-only; the one that
//! writes opens only when Apply runs.

pub mod connect;
pub mod driver;
pub mod flow;
pub mod introspect;
pub mod stats;
