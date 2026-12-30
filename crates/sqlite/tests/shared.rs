//! The tests every driver has to pass (`open_schema_db::testing`), on SQLite files. Here are the ones
//! that need no Apply, which SQLite does not have yet: the others follow with it.

use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_db::driver::Driver;
use open_schema_db::testing::Database;
use open_schema_sqlite::Sqlite;

/// A folder of databases.
struct Files(tempfile::TempDir);

fn start() -> Option<Files> {
    Some(Files(tempfile::tempdir().unwrap()))
}

open_schema_db::driver_tests! { start:
    importing_and_comparing_again_gives_no_differences
    the_reading_connection_refuses_every_write
    credentials_never_appear_in_messages
}

impl Database for Files {
    fn driver(&self) -> &'static dyn Driver {
        &Sqlite
    }

    fn create(&self, name: &str) -> Datasource {
        let path = self.0.path().join(format!("{name}.db"));
        std::fs::write(&path, "").unwrap();
        // In single quotes a backslash is only itself.
        let yaml = format!("datasources:\n- id: {name}\n  dialect: sqlite\n  path: '{}'\n", path.display());
        Datasources::parse(&yaml).unwrap().datasources.remove(0)
    }

    /// A file has none.
    fn password(&self) -> Option<&str> {
        None
    }

    fn run(&self, ds: &Datasource, sql: &str) {
        rusqlite::Connection::open(ds.file().unwrap()).unwrap().execute_batch(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    fn namespace(&self) -> &str {
        "main"
    }

    fn quote(&self, name: &str) -> String {
        Dialect::Sqlite.language().unwrap().quote(name)
    }

    fn files(&self) -> &[(&str, &str)] {
        &[
            ("schema/main/parent.sql", "CREATE TABLE parent (\n    id INTEGER PRIMARY KEY,\n    note TEXT DEFAULT 'it''s'\n);\n"),
            (
                "schema/main/s_child.sql",
                "CREATE TABLE child (\n    id INTEGER PRIMARY KEY,\n    parent_id INTEGER NOT NULL,\n    price NUMERIC DEFAULT 0 NOT NULL,\n    CONSTRAINT child_id_check CHECK (id >= 0),\n    CONSTRAINT child_parent_fk FOREIGN KEY (parent_id) REFERENCES parent (id) ON DELETE CASCADE\n);\nCREATE INDEX child_parent_idx ON child (parent_id);\n",
            ),
            ("schema/main/views/v_child.sql", "CREATE VIEW v_child AS\nSELECT id, price\nFROM child\nWHERE id > 1;\n"),
        ]
    }

    /// A query cannot call anything that writes.
    fn writing_condition(&self, _: &Datasource) -> Option<String> {
        None
    }

    fn text(&self) -> &str {
        "TEXT"
    }

    fn comments(&self) -> bool {
        false
    }

    fn ddl_rolls_back(&self) -> bool {
        true
    }
}
