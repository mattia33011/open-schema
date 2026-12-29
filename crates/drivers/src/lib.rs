//! The one list of database drivers, for the app, the command line and the MCP server. A new
//! database is added here; [`Dialect::released`] says whether distributed builds open it.

use open_schema_core::dialect::Dialect;
use open_schema_db::driver::Driver;

type Entry = (Dialect, &'static dyn Driver);

const DRIVERS: &[Entry] = &[(Dialect::Postgres, &open_schema_pg::driver::Postgres), (Dialect::Sqlite, &open_schema_sqlite::Sqlite)];

/// The driver of a database, if this build opens it (see [`Dialect::supported`]).
pub fn driver(dialect: Dialect) -> Result<&'static dyn Driver, String> {
    find(DRIVERS, dialect, dialect.supported())
}

fn find(list: &[Entry], dialect: Dialect, supported: bool) -> Result<&'static dyn Driver, String> {
    let found = list.iter().find(|(d, _)| supported && *d == dialect);
    found.map(|(_, x)| *x).ok_or_else(|| open_schema_core::tr!("Questa versione non si collega a database {dialect}", "This version does not connect to {dialect} databases"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_released_database_has_one_driver() {
        for d in Dialect::ALL {
            let n = DRIVERS.iter().filter(|(x, _)| *x == d).count();
            assert!(if d.released() { n == 1 } else { n <= 1 }, "{d}: {n}");
            assert_eq!(driver(d).is_ok(), n == 1 && d.supported(), "{d}");
        }
    }

    #[test]
    fn a_distributed_build_refuses_an_unreleased_driver() {
        let list: &[Entry] = &[(Dialect::Postgres, &open_schema_pg::driver::Postgres), (Dialect::Sqlite, &open_schema_pg::driver::Postgres)];
        for development in [true, false] {
            for (d, _) in list {
                assert_eq!(find(list, *d, d.supported_in(development)).is_ok(), development || *d == Dialect::Postgres, "{d}");
            }
        }
        let e = find(list, Dialect::Sqlite, false).err().unwrap();
        assert_eq!(e, "This version does not connect to sqlite databases");
    }
}
