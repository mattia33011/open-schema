//! Which dialects a build opens. Run in debug (a development build) and, in CI, also with
//! `--release` (a distributed one): the assertions follow the profile.

use open_schema_core::datasource::Datasources;
use open_schema_core::dialect::Dialect;
use open_schema_core::project::Project;
use std::fs;
use std::path::Path;

const DEVELOPMENT: bool = cfg!(debug_assertions);
const SQL: &str = "CREATE TABLE public.a (\n  id integer\n);\n";

fn project(config: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("schema/public")).unwrap();
    fs::write(dir.path().join("open-schema.yaml"), config).unwrap();
    fs::write(dir.path().join("schema/public/a.sql"), SQL).unwrap();
    dir
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

#[test]
fn postgres_projects_open_as_before_and_nothing_is_written() {
    for extra in ["", "dialects: [postgres]\n", "dialects: [mysql]\n", "dialect: postgres\n"] {
        let config = format!("name: shop\n{extra}");
        let dir = project(&config);
        let mut p = Project::open(dir.path()).unwrap();
        assert_eq!((p.config.dialect, p.schema.tables.len()), (Dialect::Postgres, 1), "{extra}");
        assert_eq!(read(dir.path(), "open-schema.yaml"), config);
        assert_eq!(p.save().unwrap(), Default::default(), "{extra}: nothing to rewrite");
        assert_eq!(read(dir.path(), "open-schema.yaml"), config);
    }
}

#[test]
fn a_new_project_says_its_dialect() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "shop").unwrap();
    assert!(read(dir.path(), "open-schema.yaml").contains("dialect: postgres\n"));
}

#[test]
fn unknown_dialects_are_refused_with_the_supported_ones() {
    for name in ["oracle", "Postgres", "''", "~", "[postgres]"] {
        let dir = project(&format!("name: shop\ndialect: {name}\n"));
        assert!(Project::open(dir.path()).is_err(), "{name}");
    }
    let dir = project("name: shop\ndialect: oracle\n");
    let e = Project::open(dir.path()).unwrap_err();
    assert!(e.starts_with("open-schema.yaml: ") && e.contains("oracle") && e.contains("supported ones are postgres"), "{e}");
    assert!(e.contains("sqlite"), "{e}");
    assert_eq!(e.contains("mysql"), DEVELOPMENT, "{e}");
}

#[test]
fn unreleased_dialects_open_only_in_development_builds() {
    assert_eq!(Dialect::ALL.into_iter().filter(|d| d.released()).collect::<Vec<_>>(), [Dialect::Postgres, Dialect::Sqlite]);
    for d in &Dialect::ALL[1..] {
        let opens = DEVELOPMENT || d.released();
        let config = format!("name: shop\ndialect: {d}\n");
        let dir = project(&config);
        assert_eq!(d.supported(), opens);
        assert_eq!(d.as_str().parse::<Dialect>().is_ok(), opens);
        let opened = Project::open(dir.path());
        if !opens {
            assert!(opened.unwrap_err().contains("supported ones are postgres"));
            continue;
        }
        let mut p = opened.unwrap();
        assert_eq!(p.config.dialect, *d);
        assert!(p.schema.tables.is_empty());
        if d.language().is_ok() {
            // For SQLite `public` is another database: the table stays as written.
            assert!(p.invalid_files.is_empty() && p.schema.opaque.len() == 1, "{:?}", p.issues);
        } else {
            // No reader yet: the files are reported and left alone, never read as PostgreSQL.
            assert!(p.invalid_files.contains("schema/public/a.sql"));
            assert!(p.issues.iter().any(|i| i.code == "invalid-file" && i.message.contains(d.as_str())), "{:?}", p.issues);
        }
        p.save().unwrap();
        assert_eq!(read(dir.path(), "schema/public/a.sql"), SQL);
        assert_eq!(read(dir.path(), "open-schema.yaml"), config);
    }
}

#[test]
fn datasources_connect_to_postgres_only() {
    let file = |d: &str| format!("datasources: [{{id: a, host: h, database: d, user: u, dialect: {d}}}]");
    let ok = Datasources::parse(&file("postgres")).unwrap();
    assert!(ok.to_yaml().contains("dialect: postgres"));
    for d in ["mysql", "oracle"] {
        let e = Datasources::parse(&file(d)).unwrap_err();
        assert!(e.contains(d), "{e}");
    }
}

#[test]
fn a_dialect_declares_what_its_database_can_do() {
    use open_schema_core::dialect::Source;
    let c = Dialect::Postgres.capabilities().unwrap();
    assert!(c.source == Source::Server && c.schemas && c.roles && c.comments && c.transactional_ddl);
    assert!(c.apply.single_transaction && c.apply.concurrently && c.apply.not_valid);
    let c = Dialect::Sqlite.capabilities().unwrap();
    assert!(c.source == Source::File && !c.schemas && !c.roles && !c.comments && c.transactional_ddl);
    assert!(!c.apply.single_transaction && !c.apply.concurrently && !c.apply.not_valid);
    assert_eq!(c.objects, ["view", "trigger"]);
    // The end-to-end tests of the app are told the same (`UPDATE=1` writes the file again).
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src/e2e/dialects.json");
    let declared = serde_json::to_string_pretty(&Dialect::offered_in(true)).unwrap() + "\n";
    if std::env::var_os("UPDATE").is_some() {
        std::fs::write(path, &declared).unwrap();
    }
    assert_eq!(std::fs::read_to_string(path).unwrap().replace("\r\n", "\n"), declared);
    // Every dialect that is released declares them.
    for d in Dialect::ALL {
        assert!(d.capabilities().is_ok() || !d.released(), "{d}");
    }
    assert!(Dialect::Mysql.capabilities().unwrap_err().contains("not read yet"));
}

#[test]
fn a_new_project_is_offered_the_released_databases() {
    let ids = |development| Dialect::offered_in(development).into_iter().map(|d| d.id).collect::<Vec<_>>();
    assert_eq!(ids(false), [Dialect::Postgres, Dialect::Sqlite]);
    // Those whose capabilities are not declared yet cannot be opened at all.
    assert_eq!(ids(true), [Dialect::Postgres, Dialect::Sqlite]);
    assert_eq!(Dialect::offered_in(true).iter().map(|d| d.label).collect::<Vec<_>>(), ["PostgreSQL", "SQLite"]);
}

#[test]
fn a_project_is_created_for_a_database() {
    let dir = tempfile::tempdir().unwrap();
    let p = Project::create_for(Dialect::Sqlite, dir.path(), "shop").unwrap();
    assert_eq!((p.config.dialect, p.schema.dialect), (Dialect::Sqlite, Dialect::Sqlite));
    assert_eq!(read(dir.path(), "open-schema.yaml"), "name: shop\ndialect: sqlite\n");
    assert_eq!(open_schema_core::session::Session::new(p).view().dialect, Dialect::Sqlite);
}
