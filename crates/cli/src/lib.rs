//! The `open-schema` command (SPEC §8.2): `mcp`, `agent-setup`, `lint`, `ddl`, `docs`, `sync`,
//! `diff`, `plan`, `apply`, `migrate`, `version`.
//!
//! Exit codes: 0 ok · 1 something found · 2 wrong usage · 3 runtime error. `--json` prints machine
//! readable output; `--project <dir>` picks the Project (default: the nearest folder upwards with
//! `open-schema.yaml`).

pub mod db;
pub mod docs;
pub mod guide;
pub mod mcp;
pub mod migrate;
pub mod setup;

use open_schema_core::dialect::Dialect;
use open_schema_core::model::Severity;
use open_schema_core::project::{Project, CONFIG_FILE};
use open_schema_core::session::Session;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "\
Usage: open-schema [--project <dir>] [--json] <command>

Commands:
  mcp                      MCP server on stdio, for coding agents
  agent-setup              how to connect a coding agent (Markdown)
  lint [--strict]          problems of the Project (exit 1 if errors, or warnings with --strict)
  ddl                      the whole schema as a SQL script, in the SQL of the Project
  diff --env <env>         differences with the environment's database (exit 1 if any)
  sync --env <env>         import the database's changes into the Project (exit 1 if conflicts remain)
  plan --env <env>         the migration script Applica would run [--concurrently] [--not-valid]
  apply --env <env>        run it [--confirm <database>] [--allow-destructive] [--no-backup] [--concurrently] [--not-valid]
  migrate                  Flyway migrations, for PostgreSQL [--baseline] [--force] [--from <ref>] [--from-env <env>] [--allow-destructive] [--desc <text>]
  docs --out <file.html>   the documentation as one offline HTML file
  version                  the version
";

/// True when the arguments ask for the command line instead of the app window (macOS may pass a
/// `-psn_…` process serial number to an app started from Finder).
pub fn is_cli(args: &[String]) -> bool {
    args.first().is_some_and(|a| !a.starts_with("-psn_"))
}

struct Args {
    project: Option<PathBuf>,
    json: bool,
    strict: bool,
    dialect: Option<String>,
    out: Option<PathBuf>,
    command: Option<String>,
    env: Option<String>,
    confirm: Option<String>,
    allow_destructive: bool,
    no_backup: bool,
    concurrently: bool,
    not_valid: bool,
    baseline: bool,
    force: bool,
    from: Option<String>,
    from_env: Option<String>,
    desc: Option<String>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args { project: None, json: false, strict: false, dialect: None, out: None, command: None, env: None, confirm: None, allow_destructive: false, no_backup: false, concurrently: false, not_valid: false, baseline: false, force: false, from: None, from_env: None, desc: None };
    let mut it = args.iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--json" => a.json = true,
            "--strict" => a.strict = true,
            "--project" => a.project = Some(it.next().ok_or(open_schema_core::lang::pick("--project vuole una cartella", "--project needs a folder"))?.into()),
            "--dialect" => a.dialect = Some(it.next().ok_or(open_schema_core::lang::pick("--dialect vuole un dialetto", "--dialect needs a dialect"))?.clone()),
            "--env" => a.env = Some(it.next().ok_or(open_schema_core::lang::pick("--env vuole un ambiente", "--env needs an environment"))?.clone()),
            "--confirm" => a.confirm = Some(it.next().ok_or(open_schema_core::lang::pick("--confirm vuole il nome del database", "--confirm needs the database name"))?.clone()),
            "--allow-destructive" => a.allow_destructive = true,
            "--no-backup" => a.no_backup = true,
            "--concurrently" => a.concurrently = true,
            "--not-valid" => a.not_valid = true,
            "--baseline" => a.baseline = true,
            "--force" => a.force = true,
            "--from" => a.from = Some(it.next().ok_or(open_schema_core::lang::pick("--from vuole un riferimento Git", "--from needs a Git reference"))?.clone()),
            "--from-env" => a.from_env = Some(it.next().ok_or(open_schema_core::lang::pick("--from-env vuole un ambiente", "--from-env needs an environment"))?.clone()),
            "--desc" => a.desc = Some(it.next().ok_or(open_schema_core::lang::pick("--desc vuole un testo", "--desc needs a text"))?.clone()),
            "--out" => a.out = Some(it.next().ok_or(open_schema_core::lang::pick("--out vuole un file", "--out needs a file"))?.into()),
            "--help" | "-h" => a.command = Some("help".into()),
            "--version" => a.command = Some("version".into()),
            c if !c.starts_with('-') && a.command.is_none() => a.command = Some(c.to_string()),
            other => return Err(open_schema_core::tr!("argomento sconosciuto: {other}", "unknown argument: {other}")),
        }
    }
    Ok(a)
}

/// The Project folder: `dir` if given, else the nearest one upwards from `from`.
pub fn find_project(dir: Option<&Path>, from: &Path) -> Result<PathBuf, String> {
    if let Some(d) = dir {
        return if d.join(CONFIG_FILE).is_file() { Ok(d.to_path_buf()) } else { Err(open_schema_core::tr!("{}: {CONFIG_FILE} non trovato", "{}: {CONFIG_FILE} not found", d.display())) };
    }
    from.ancestors().find(|p| p.join(CONFIG_FILE).is_file()).map(Path::to_path_buf).ok_or_else(|| open_schema_core::tr!("Nessun Progetto open-schema in {} o nelle cartelle sopra", "No open-schema Project in {} or in the folders above", from.display()))
}

/// Runs a command with explicit output streams; returns the exit code.
pub fn run(args: &[String], cwd: &Path, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    run_with(args, cwd, &|k| std::env::var(k).ok(), out, err)
}

/// [`run`] with the environment variables given (`HOME`, `PGPASSFILE`, `OPEN_SCHEMA_PASSWORD_<ID>`…).
pub fn run_with(args: &[String], cwd: &Path, env: &(dyn Fn(&str) -> Option<String> + Sync), out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(err, "{e}\n\n{USAGE}");
            return 2;
        }
    };
    let project = || find_project(a.project.as_deref(), cwd);
    let result: Result<i32, (i32, String)> = match a.command.as_deref() {
        None => {
            let _ = write!(err, "{USAGE}");
            return 2;
        }
        Some("help") => {
            let _ = write!(out, "{USAGE}");
            Ok(0)
        }
        Some("version") => {
            let _ = if a.json { writeln!(out, "{}", serde_json::json!({ "version": VERSION })) } else { writeln!(out, "open-schema {VERSION}") };
            Ok(0)
        }
        Some("agent-setup") => {
            let dialect = project().map(|root| guide::dialect_at(&root)).unwrap_or_default();
            let md = setup::agent_setup_markdown(dialect);
            let _ = if a.json { writeln!(out, "{}", serde_json::json!({ "markdown": md, "command": "open-schema mcp", "transport": "stdio" })) } else { write!(out, "{md}") };
            Ok(0)
        }
        Some("lint") => project().map_err(|e| (3, e)).and_then(|root| lint(&root, a.json, a.strict, out).map_err(|e| (3, e))),
        Some("ddl") => a.dialect.as_deref().map(str::parse).transpose().map_err(|e| (2, e)).and_then(|dialect| {
            let p = project().and_then(|root| Project::open(&root)).map_err(|e| (3, e))?;
            own_dialect(&p, dialect).map_err(|e| (2, e))?;
            ddl(&p, a.json, out).map_err(|e| (3, e))
        }),
        Some("docs") => match a.out.as_deref() {
            None => Err((2, open_schema_core::lang::pick("docs vuole --out <file.html>", "docs needs --out <file.html>").into())),
            Some(o) => project().map_err(|e| (3, e)).and_then(|root| docs(&root, o, a.json, out).map_err(|e| (3, e))),
        },
        Some("mcp") => project().map_err(|e| (3, e)).and_then(|root| mcp::serve_stdio(root).map(|_| 0).map_err(|e| (3, e))),
        Some("migrate") => project().map_err(|e| (3, e)).and_then(|root| {
            let m = migrate::MigrateArgs { baseline: a.baseline, force: a.force, from: a.from.as_deref(), from_env: a.from_env.as_deref(), allow_destructive: a.allow_destructive, desc: a.desc.as_deref(), json: a.json };
            migrate::run(&root, &m, env, out)
        }),
        Some(cmd @ ("sync" | "diff" | "plan" | "apply")) => project().map_err(|e| (3, e)).and_then(|root| {
            let options = open_schema_core::plan::PlanOptions { concurrently: a.concurrently, not_valid: a.not_valid, single_transaction: true, whole_objects: false, backup: !a.no_backup };
            let d = db::DbArgs { env: a.env.as_deref(), json: a.json, confirm: a.confirm.as_deref(), allow_destructive: a.allow_destructive, options };
            db::run(cmd, &root, &d, env, out)
        }),
        Some(other) => Err((2, open_schema_core::tr!("comando sconosciuto: {other}\n\n{USAGE}", "unknown command: {other}\n\n{USAGE}"))),
    };
    match result {
        Ok(code) => code,
        Err((code, e)) => {
            let _ = writeln!(err, "{e}");
            code
        }
    }
}

/// A Project is written only in its own dialect: `asked` is another one, or none.
fn own_dialect(p: &Project, asked: Option<Dialect>) -> Result<Dialect, String> {
    let ours = p.config.dialect;
    match asked {
        Some(d) if d != ours => Err(open_schema_core::tr!("dialetto {d} non ancora supportato: il Progetto è per {}", "dialect {d} not supported yet: the Project is for {}", ours.label())),
        _ => Ok(ours),
    }
}

/// The compatibility check exists for PostgreSQL only.
fn only_postgres(d: Dialect) -> Result<Dialect, String> {
    match d {
        Dialect::Postgres => Ok(d),
        d => Err(open_schema_core::tr!("dialetto {d} non ancora supportato: per ora solo postgres", "dialect {d} not supported yet: only postgres for now")),
    }
}

/// `main` of the binary: real streams and current folder.
pub fn main_with(args: Vec<String>) -> i32 {
    open_schema_core::lang::set(open_schema_core::lang::load(&|k| std::env::var(k).ok()));
    // An AppImage runs in its mounted folder: relative paths are of the folder the command was typed in.
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| setup::started_in(&exe, &|k| std::env::var_os(k))) {
        let _ = std::env::set_current_dir(dir);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    run(&args, &cwd, &mut std::io::stdout(), &mut std::io::stderr())
}

fn lint(root: &Path, json: bool, strict: bool, out: &mut dyn Write) -> Result<i32, String> {
    let issues = Session::new(Project::open(root)?).issues();
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&issues).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    } else {
        for i in &issues {
            let sev = match i.severity {
                Severity::Error => open_schema_core::lang::pick("errore", "error"),
                Severity::Warning => open_schema_core::lang::pick("avviso", "warning"),
                Severity::Info => "info",
            };
            let place = match (&i.file, i.line, &i.object) {
                (Some(f), Some(l), _) => format!("{f}:{l}"),
                (Some(f), None, _) => f.clone(),
                (None, _, Some(o)) => o.clone(),
                _ => "-".into(),
            };
            writeln!(out, "{sev} {place} [{}] {}", i.code, i.message).map_err(|e| e.to_string())?;
        }
    }
    let found = issues.iter().any(|i| i.severity == Severity::Error || (strict && i.severity == Severity::Warning));
    Ok(i32::from(found))
}

fn ddl(p: &Project, json: bool, out: &mut dyn Write) -> Result<i32, String> {
    p.check_sql_files()?;
    let script = open_schema_core::ddl::full_script(&p.schema)?.join("\n\n") + "\n";
    let r = if json { writeln!(out, "{}", serde_json::json!({ "dialect": p.config.dialect, "sql": script })) } else { write!(out, "{script}") };
    r.map_err(|e| e.to_string())?;
    Ok(0)
}

fn docs(root: &Path, to: &Path, json: bool, out: &mut dyn Write) -> Result<i32, String> {
    let p = Project::open(root)?;
    let bytes = docs::write(&p, to)?;
    let r = if json {
        writeln!(out, "{}", serde_json::json!({ "out": to, "bytes": bytes, "tables": p.schema.tables.len() }))
    } else {
        writeln!(out, "{}", open_schema_core::tr!("{}: {} tabelle, {} KB", "{}: {} tables, {} KB", to.display(), p.schema.tables.len(), bytes.div_ceil(1024)))
    };
    r.map_err(|e| e.to_string())?;
    Ok(0)
}
