//! The full script of each fixture applies cleanly to an empty Postgres 18 (SPEC §12, milestone 1).
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

use open_schema_core::ddl::full_script;
use open_schema_core::project::Project;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Pg(String);

impl Pg {
    fn start() -> Option<Self> {
        // Empty counts as unset: CI passes an empty value on Linux.
        if std::env::var("OPEN_SCHEMA_SKIP_DOCKER").is_ok_and(|v| !v.is_empty()) {
            return None;
        }
        let out = Command::new("docker")
            .args(["run", "-d", "--rm", "-e", "POSTGRES_PASSWORD=x", "-e", "POSTGRES_HOST_AUTH_METHOD=trust", "postgres:18-alpine"])
            .output()
            .expect("docker is required for this test (set OPEN_SCHEMA_SKIP_DOCKER=1 to skip)");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let pg = Pg(String::from_utf8(out.stdout).unwrap().trim().to_string());
        let start = Instant::now();
        // The image restarts the server once after init; wait until a real query works.
        while pg.psql("SELECT 1").is_err() {
            assert!(start.elapsed() < Duration::from_secs(60), "postgres did not start");
            std::thread::sleep(Duration::from_millis(500));
        }
        Some(pg)
    }

    fn psql(&self, script: &str) -> Result<String, String> {
        let mut child = Command::new("docker")
            .args(["exec", "-i", &self.0, "psql", "-U", "postgres", "-v", "ON_ERROR_STOP=1", "-q", "-X", "-At", "-h", "127.0.0.1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into()) } else { Err(String::from_utf8_lossy(&out.stderr).into()) }
    }
}

impl Drop for Pg {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", "-v", &self.0]).output();
    }
}

fn apply_fixture(name: &str) -> Option<(Pg, Project)> {
    let dir = format!("{}/../../fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let project = Project::open(&dir).unwrap();
    let errors: Vec<_> = project.issues.iter().filter(|i| i.severity == open_schema_core::model::Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let pg = Pg::start()?;
    let script = full_script(&project.schema).unwrap().join("\n\n");
    if let Err(e) = pg.psql(&script) {
        panic!("{name}: {e}\n--- script ---\n{script}");
    }
    Some((pg, project))
}

#[test]
fn shop_applies_to_an_empty_database() {
    let Some((pg, project)) = apply_fixture("shop") else { return };
    let tables = pg.psql("SELECT count(*) FROM pg_tables WHERE schemaname IN ('public','store')").unwrap();
    assert_eq!(tables.trim(), project.schema.tables.len().to_string());
    let fks = pg.psql("SELECT count(*) FROM pg_constraint WHERE contype = 'f'").unwrap();
    let expected: usize = project.schema.tables.values().map(|t| t.foreign_keys.len()).sum();
    assert_eq!(fks.trim(), expected.to_string());
}

#[test]
fn pagila_applies_to_an_empty_database() {
    let Some((pg, project)) = apply_fixture("pagila") else { return };
    let tables = pg.psql("SELECT count(*) FROM pg_class WHERE relkind IN ('r','p') AND relnamespace = 'public'::regnamespace").unwrap();
    let opaque_tables = project.schema.opaque.iter().filter(|o| o.kind == "table").count();
    assert_eq!(tables.trim(), (project.schema.tables.len() + opaque_tables).to_string());
    let views = pg.psql("SELECT count(*) FROM pg_views WHERE schemaname = 'public'").unwrap();
    assert_eq!(views.trim(), project.schema.opaque.iter().filter(|o| o.kind == "view" && o.sql.to_uppercase().starts_with("CREATE VIEW")).count().to_string());
}

#[test]
fn adventureworks_applies_to_an_empty_database() {
    let Some((pg, project)) = apply_fixture("adventureworks") else { return };
    let tables = pg.psql("SELECT count(*) FROM pg_tables WHERE schemaname NOT IN ('pg_catalog','information_schema')").unwrap();
    assert_eq!(tables.trim(), project.schema.tables.len().to_string());
    let fks = pg.psql("SELECT count(*) FROM pg_constraint WHERE contype = 'f'").unwrap();
    let expected: usize = project.schema.tables.values().map(|t| t.foreign_keys.len()).sum();
    assert_eq!(fks.trim(), expected.to_string());
    assert!(project.schema.tables.len() >= 68, "AdventureWorks has 68 tables");
}

/// Security checklist: identifiers and comments cannot inject SQL into the generated script.
#[test]
fn hostile_names_and_comments_cannot_inject_sql() {
    use open_schema_core::model::*;
    let mut schema = Schema::default();
    let evil = r#"x"; DROP TABLE victim; --"#;
    let mut t = Table::new(QName::new("we\"ird", evil));
    t.columns.push(Column {
        native_options: vec![],
        name: "a'b\"c".into(),
        data_type: "text".into(),
        not_null: false,
        default: Some("'''); DROP TABLE victim; --'::text".into()),
        identity: None,
        generated: None,
        collation: None,
        comment: Some("'); DROP TABLE victim; --".into()),
        annotations: vec![Annotation::new("@note \n DROP TABLE victim;")],
    });
    t.comment = Some("it's $$ fine $$ \\ ok".into());
    schema.tables.insert(t.name.clone(), t);
    let mut victim = Table::new(QName::new("public", "victim"));
    victim.columns.push(Column { native_options: vec![], name: "id".into(), data_type: "integer".into(), not_null: false, default: None, identity: None, generated: None, collation: None, comment: None, annotations: vec![] });
    schema.tables.insert(victim.name.clone(), victim);

    let Some(pg) = Pg::start() else { return };
    pg.psql(&full_script(&schema).unwrap().join("\n")).unwrap();
    let names = pg.psql("SELECT schemaname || '|' || tablename FROM pg_tables WHERE schemaname NOT IN ('pg_catalog','information_schema') ORDER BY 1").unwrap();
    assert_eq!(names.lines().collect::<Vec<_>>(), ["public|victim", &format!("we\"ird|{evil}")]);
    let comment = pg.psql(r#"SELECT obj_description('"we""ird"."x""; DROP TABLE victim; --"'::regclass)"#).unwrap();
    assert_eq!(comment.trim_end_matches('\n'), "it's $$ fine $$ \\ ok");
    let col_comment = pg.psql(r#"SELECT col_description('"we""ird"."x""; DROP TABLE victim; --"'::regclass, 1)"#).unwrap();
    assert_eq!(col_comment.trim_end_matches('\n'), "'); DROP TABLE victim; --");
}

#[test]
fn opaque_tables_follow_what_they_reference() {
    // Partitioned and inherited tables are kept verbatim; their names sort before their targets.
    let src = "CREATE TABLE a_log (id int, p int REFERENCES z_parent (id)) PARTITION BY RANGE (id);
               CREATE TABLE a_log_1 PARTITION OF a_log FOR VALUES FROM (0) TO (10);
               CREATE TABLE b_kid (extra int) INHERITS (z_base);
               CREATE TABLE z_base (id int);
               CREATE TABLE z_parent (id int PRIMARY KEY);";
    let (stmts, _) = open_schema_core::sql::parse_file(src).unwrap();
    let (schema, issues) = open_schema_core::sql::assemble(vec![("t.sql".into(), stmts)]);
    assert!(issues.is_empty(), "{issues:?}");
    let Some(pg) = Pg::start() else { return };
    let script = full_script(&schema).unwrap().join("\n");
    pg.psql(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
}

#[test]
fn character_types_keep_their_length() {
    let (stmts, _) = open_schema_core::sql::parse_file("CREATE TABLE t (a bpchar, b pg_catalog.bpchar, c char, d character(3), e bpchar[]);").unwrap();
    let (schema, _) = open_schema_core::sql::assemble(vec![("t.sql".into(), stmts)]);
    let Some(pg) = Pg::start() else { return };
    pg.psql(&full_script(&schema).unwrap().join("\n")).unwrap();
    let types = pg.psql("SELECT string_agg(format_type(atttypid, atttypmod), ',' ORDER BY attnum) FROM pg_attribute WHERE attrelid = 't'::regclass AND attnum > 0").unwrap();
    assert_eq!(types.trim(), "bpchar,bpchar,character(1),character(3),bpchar[]");
}

#[test]
fn imported_dbs_fixture_applies() {
    let dir = tempfile::tempdir().unwrap();
    let xml = std::fs::read_to_string(format!("{}/../../fixtures/dbs/shop.dbs", env!("CARGO_MANIFEST_DIR"))).unwrap();
    open_schema_core::import::dbs::import_dbs(&xml, dir.path()).unwrap();
    let project = Project::open(dir.path()).unwrap();
    let Some(pg) = Pg::start() else { return };
    let script = full_script(&project.schema).unwrap().join("\n");
    pg.psql(&format!("CREATE ROLE shop_owner;\n{script}")).unwrap_or_else(|e| panic!("{e}\n{script}"));
    let n = pg.psql("SELECT count(*) FROM pg_indexes WHERE schemaname = 'store'").unwrap();
    assert_eq!(n.trim(), "7"); // 2 PK, 1 UNIQUE, 3 indexes, 1 EXCLUDE
}

#[test]
fn converted_foreign_fixtures_apply() {
    use open_schema_core::import::foreign::{convert, detect};
    let Some(pg) = Pg::start() else { return };
    for name in ["mysql", "mssql", "sqlite"] {
        let src = std::fs::read_to_string(format!("{}/../../fixtures/foreign/{name}.sql", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let c = convert(&src, detect(&src), "public", Default::default());
        let mut script = String::from("CREATE SCHEMA IF NOT EXISTS sales;\n");
        for s in &c.statements {
            script.push_str(&s.postgres);
            script.push('\n');
        }
        for a in c.statements.iter().flat_map(|s| &s.alternatives) {
            script.push_str(&a.sql);
            script.push('\n');
        }
        pg.psql(&script).unwrap_or_else(|e| panic!("{name}: {e}\n{script}"));
        pg.psql("DROP SCHEMA public CASCADE; DROP SCHEMA sales CASCADE; CREATE SCHEMA public;").unwrap();
    }
}

#[test]
fn converted_review_cases_apply() {
    use open_schema_core::import::foreign::convert;
    let Some(pg) = Pg::start() else { return };
    for (sql, d) in [
        ("CREATE TABLE a (d datetime(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6), e datetime DEFAULT NOW(3), z datetime NOT NULL DEFAULT '0000-00-00 00:00:00', s set('x','y') DEFAULT 'x,y')", open_schema_core::import::foreign::SourceDialect::Mysql),
        ("CREATE TABLE b (TimeZone varchar(10), DayOfWeek int, CHECK (TimeZone <> ''), CHECK (DayOfWeek BETWEEN 1 AND 7))", open_schema_core::import::foreign::SourceDialect::Mssql),
    ] {
        let c = convert(sql, d, "public", Default::default());
        let script: String = c.statements.iter().map(|s| format!("{}\n", s.postgres)).collect();
        pg.psql(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
    }
    pg.psql("INSERT INTO a (z) VALUES (now()); INSERT INTO b VALUES ('UTC', 3);").unwrap();
}

#[test]
fn import_into_a_project_with_the_same_names_applies() {
    use open_schema_core::import::foreign::{convert, SourceDialect};
    use open_schema_core::import::plan::plan;
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    std::fs::write(dir.path().join("schema/a.sql"), "CREATE TABLE public.users (id bigint PRIMARY KEY, name text);\nCREATE INDEX users_email ON public.users (name);\nCREATE TABLE public.invoice (id int);\n").unwrap();
    let mut s = open_schema_core::session::Session::new(Project::open(dir.path()).unwrap());
    let src = "CREATE TABLE users (id bigint, email varchar(100), updated_at timestamp DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP, CONSTRAINT users_pkey PRIMARY KEY (id), KEY users_email (email), KEY invoice (email));
CREATE VIEW active_users AS SELECT users.id FROM users;";
    let c = convert(src, SourceDialect::Mysql, "public", Default::default());
    let mut sql: Vec<String> = c.statements.iter().map(|s| s.postgres.clone()).collect();
    sql.push(c.statements[0].alternatives[0].sql.clone());
    let p = plan(&s.project.schema, &sql.join("\n"), &Default::default(), None).unwrap();
    s.apply(p.ops, None).unwrap();
    let Some(pg) = Pg::start() else { return };
    let script = full_script(&s.project.schema).unwrap().join("\n");
    pg.psql(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
    pg.psql("INSERT INTO users (id) VALUES (1); UPDATE users SET name = 'x'; INSERT INTO users_imported (id) VALUES (1); UPDATE users_imported SET email = 'e';").unwrap();
}

#[test]
fn user_types_and_char_zero_apply() {
    use open_schema_core::import::foreign::{convert, SourceDialect};
    let Some(pg) = Pg::start() else { return };
    let a = convert("CREATE TABLE [Contact] ([Id] INT, [Phone] [dbo].[PhoneNumber], [Kind] [My Type])", SourceDialect::Mssql, "public", Default::default());
    let b = convert("CREATE TABLE flags (f char(0))", SourceDialect::Mysql, "public", Default::default());
    let script = format!("CREATE DOMAIN public.phone_number AS varchar(20);\nCREATE DOMAIN my_type AS text;\n{}\n{}", a.statements[0].postgres, b.statements[0].postgres);
    pg.psql(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
}
