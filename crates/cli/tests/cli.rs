//! The `open-schema` command: arguments, output and exit codes.

use open_schema_cli::{find_project, is_cli, run};
use std::fs;
use std::path::Path;

fn project(sql: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("open-schema.yaml"), "name: t\n").unwrap();
    fs::create_dir_all(dir.path().join("schema/public")).unwrap();
    fs::write(dir.path().join("schema/public/a.sql"), sql).unwrap();
    dir
}

fn cli(args: &[&str], cwd: &Path) -> (i32, String, String) {
    let (mut out, mut err) = (vec![], vec![]);
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let code = run(&args, cwd, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn version_and_help() {
    let here = Path::new(".");
    assert_eq!(cli(&["version"], here), (0, format!("open-schema {}\n", open_schema_cli::VERSION), String::new()));
    assert_eq!(cli(&["--version", "--json"], here).1, format!("{{\"version\":\"{}\"}}\n", open_schema_cli::VERSION));
    let (code, out, _) = cli(&["help"], here);
    assert!(code == 0 && out.contains("agent-setup"));
    assert_eq!(cli(&["-h"], here).0, 0);
}

#[test]
fn wrong_usage_is_exit_2() {
    let here = Path::new(".");
    assert_eq!(cli(&[], here).0, 2);
    let (code, _, err) = cli(&["frobnicate"], here);
    assert!(code == 2 && err.contains("unknown command"), "{err}");
    assert_eq!(cli(&["lint", "--bogus"], here).0, 2);
    assert_eq!(cli(&["--project"], here).0, 2);
    assert_eq!(cli(&["ddl", "--dialect"], here).0, 2);
    assert_eq!(cli(&["lint", "extra"], here).0, 2);
}

#[test]
fn lint_exit_codes() {
    let clean = project("CREATE TABLE public.a (id bigint PRIMARY KEY);\nCOMMENT ON TABLE public.a IS 'A';\n");
    let (code, out, _) = cli(&["lint"], &clean.path().join("schema/public"));
    assert_eq!(code, 0, "found from a subfolder: {out}");
    let warn = project("CREATE TABLE public.a (id bigint);\n");
    let p = warn.path().to_str().unwrap();
    let (code, out, _) = cli(&["--project", p, "lint"], Path::new("/"));
    assert_eq!(code, 0, "warnings only: {out}");
    assert!(out.contains("warning") && out.contains("[no-primary-key]"), "{out}");
    assert_eq!(cli(&["--project", p, "lint", "--strict"], Path::new("/")).0, 1);
    let (_, json, _) = cli(&["--project", p, "--json", "lint"], Path::new("/"));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(v.as_array().unwrap().iter().any(|i| i["code"] == "no-primary-key"));
    let broken = project("CREATE TABLE (");
    let (code, out, _) = cli(&["--project", broken.path().to_str().unwrap(), "lint"], Path::new("/"));
    assert_eq!(code, 1);
    assert!(out.contains("error schema/public/a.sql") && out.contains("[invalid-file]"), "{out}");
}

#[test]
fn missing_project_is_exit_3() {
    let empty = tempfile::tempdir().unwrap();
    let (code, _, err) = cli(&["lint"], empty.path());
    assert!(code == 3 && err.contains("No open-schema Project"), "{err}");
    assert_eq!(cli(&["--project", empty.path().to_str().unwrap(), "ddl"], Path::new("/")).0, 3);
    assert!(find_project(Some(empty.path()), Path::new("/")).is_err());
}

#[test]
fn ddl_script() {
    let dir = project("CREATE TABLE public.a (id bigint PRIMARY KEY);\n");
    let p = dir.path().to_str().unwrap();
    let (code, out, _) = cli(&["--project", p, "ddl"], Path::new("/"));
    assert!(code == 0 && out.contains("CREATE TABLE public.a"), "{out}");
    assert_eq!(cli(&["--project", p, "ddl", "--dialect", "postgres"], Path::new("/")).0, 0);
    let (code, _, err) = cli(&["--project", p, "ddl", "--dialect", "mysql"], Path::new("/"));
    assert!(code == 2 && err.contains("mysql"));
    let (_, json, _) = cli(&["--project", p, "--json", "ddl"], Path::new("/"));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&json).unwrap()["dialect"], "postgres");
}

#[test]
fn agent_setup_prints_markdown() {
    let (code, out, _) = cli(&["agent-setup"], Path::new("/"));
    assert_eq!(code, 0);
    assert!(out.starts_with("# Connect a coding agent") && out.contains("open-schema mcp") && out.contains("claude mcp add"));
    let (code, json, _) = cli(&["agent-setup", "--json"], Path::new("/"));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!((code, v["command"].as_str(), v["transport"].as_str()), (0, Some("open-schema mcp"), Some("stdio")));
    assert_eq!(v["markdown"].as_str(), Some(out.as_str()));
}

#[test]
fn only_arguments_start_the_command_line() {
    assert!(!is_cli(&[]));
    assert!(!is_cli(&["-psn_0_12345".into()]));
    assert!(is_cli(&["mcp".into()]));
    assert!(is_cli(&["--project".into(), "x".into(), "lint".into()]));
}

#[test]
fn lint_shows_lines_when_known() {
    let dir = project("CREATE TABLE public.a (id bigint PRIMARY KEY);\n-- @@nope\n");
    let (_, out, _) = cli(&["--project", dir.path().to_str().unwrap(), "lint"], Path::new("/"));
    assert!(out.contains("schema/public/a.sql:2 [bad-annotation]"), "{out}");
}

#[test]
fn docs_needs_an_output_file_and_the_built_template() {
    let dir = project("CREATE TABLE public.a (id bigint PRIMARY KEY);\n");
    let p = dir.path().to_str().unwrap();
    assert_eq!(cli(&["--project", p, "docs"], Path::new("/")).0, 2);
    assert_eq!(cli(&["docs", "--out"], Path::new("/")).0, 2);
    let to = dir.path().join("out.html");
    let (code, out, err) = cli(&["--project", p, "docs", "--out", to.to_str().unwrap()], Path::new("/"));
    if open_schema_cli::docs::TEMPLATE_BUILT {
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("1 tables") && fs::read_to_string(&to).unwrap().contains("os-data"), "{out}");
        let (_, json, _) = cli(&["--project", p, "--json", "docs", "--out", to.to_str().unwrap()], Path::new("/"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&json).unwrap()["tables"], 1);
        assert_eq!(cli(&["--project", p, "docs", "--out", "/nonexistent/dir/x.html"], Path::new("/")).0, 3);
    } else {
        assert!(code == 3 && err.contains("template") && !to.exists(), "{err}");
    }
    assert_eq!(cli(&["docs", "--out", to.to_str().unwrap()], Path::new("/")).0, 3, "no Project here");
}

#[test]
fn the_template_has_one_data_slot() {
    assert_eq!(open_schema_cli::docs::TEMPLATE.matches(open_schema_core::export::DATA_SLOT).count(), 1);
}
