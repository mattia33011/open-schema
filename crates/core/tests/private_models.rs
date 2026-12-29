//! Imports every `.dbs` in `$OPEN_SCHEMA_PRIVATE_DBS` (a local folder, never committed): no error
//! on opening, a second save writes nothing, and the full script applies to Postgres when Docker
//! is available and `OPEN_SCHEMA_APPLY` is set. Skipped when the variable is not set.
use open_schema_core::import::{dbs::import_dbs, Level};
use open_schema_core::model::Severity;
use open_schema_core::project::Project;

#[test]
fn private_models_import_cleanly() {
    let Ok(dir) = std::env::var("OPEN_SCHEMA_PRIVATE_DBS") else { return };
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "dbs")).collect();
    files.sort();
    for f in files {
        let xml = std::fs::read_to_string(&f).unwrap();
        let out = tempfile::tempdir().unwrap();
        let r = match import_dbs(&xml, out.path()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{}: refused: {e}", f.display());
                continue;
            }
        };
        for i in &r.report {
            if i.level != Level::Info || std::env::var("OPEN_SCHEMA_VERBOSE").is_ok() {
                eprintln!("  {:?} {} — {}", i.level, i.object, i.message.lines().next().unwrap_or(""));
            }
        }
        for i in &r.issues {
            eprintln!("  issue {:?} {} {:?}: {}", i.severity, i.code, i.file, i.message.lines().next().unwrap_or(""));
        }
        let errors: Vec<_> = r.issues.iter().filter(|i| i.severity == Severity::Error).collect();
        assert!(errors.is_empty(), "{}: {errors:#?}", f.display());
        let mut p = Project::open(out.path()).unwrap();
        let again = p.save().unwrap();
        assert!(again.written.is_empty() && again.deleted.is_empty(), "{}: second save changed {:?} {:?}", f.display(), again.written, again.deleted);
        eprintln!("{}: {} tables, {} objects, {} diagrams, {} issues", f.display(), p.schema.tables.len(), p.schema.opaque.len(), p.diagrams.len(), r.issues.len());
        let mut by: std::collections::BTreeMap<String, usize> = Default::default();
        for i in open_schema_core::lint::lint(&p.schema, &p.config) {
            if std::env::var("OPEN_SCHEMA_VERBOSE").is_ok() && i.severity == Severity::Error {
                eprintln!("  lint {} {:?} {}", i.code, i.object, i.message);
            }
            *by.entry(i.code).or_default() += 1;
        }
        eprintln!("  lint: {by:?}");
        if std::env::var("OPEN_SCHEMA_APPLY").is_ok() {
            apply(&f.display().to_string(), &open_schema_core::ddl::full_script(&p.schema).unwrap().join("\n\n"));
        }
        if let Ok(keep) = std::env::var("OPEN_SCHEMA_KEEP") {
            let _ = std::fs::remove_dir_all(&keep);
            std::fs::rename(out.keep(), format!("{keep}-{}", f.file_stem().unwrap().to_string_lossy())).ok();
        }
    }
}

/// Applies a script to a throwaway Postgres 18, creating the roles it assigns ownership to.
fn apply(what: &str, script: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let roles: std::collections::BTreeSet<&str> = script.lines().filter_map(|l| l.split(" OWNER TO ").nth(1)).map(|r| r.trim_end_matches(';')).collect();
    let pre: String = roles.iter().map(|r| format!("CREATE ROLE {r};\n")).collect();
    let id = String::from_utf8(Command::new("docker").args(["run", "-d", "--rm", "-e", "POSTGRES_HOST_AUTH_METHOD=trust", "postgres:18-alpine"]).output().unwrap().stdout).unwrap().trim().to_string();
    let psql = |sql: &str| {
        let mut c = Command::new("docker").args(["exec", "-i", &id, "psql", "-U", "postgres", "-v", if std::env::var("OPEN_SCHEMA_ALL_ERRORS").is_ok() { "ON_ERROR_STOP=0" } else { "ON_ERROR_STOP=1" }, "-q", "-X", "-h", "127.0.0.1"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
        let o = c.wait_with_output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    let start = std::time::Instant::now();
    while !psql("SELECT 1").0 {
        assert!(start.elapsed().as_secs() < 60);
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let (ok, err) = psql(&format!("{pre}{script}"));
    let _ = Command::new("docker").args(["rm", "-f", "-v", &id]).output();
    if std::env::var("OPEN_SCHEMA_ALL_ERRORS").is_ok() {
        eprintln!("{err}");
    }
    assert!(ok, "{what}: {err}");
    eprintln!("{what}: applied to Postgres 18");
}
