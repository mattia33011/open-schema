//! "Collega coding agent" / "Scollega": only the open-schema entries change, malformed files are
//! left alone, unlinking leaves the files as they were.

use open_schema_cli::setup::{agent, apply, detect, launch_with_prompt, linked, outdated, plan_link, plan_unlink, search_dirs, section, AGENTS};
use open_schema_core::dialect::Dialect;
#[cfg(unix)]
use open_schema_cli::setup::{command_target, install_command, started_in};
#[cfg(unix)]
use std::ffi::OsString;
use std::fs;
use std::path::Path;

fn tree(dir: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    fn walk(root: &Path, d: &Path, out: &mut Vec<(String, String)>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.push((p.strip_prefix(root).unwrap().to_string_lossy().into_owned(), fs::read_to_string(&p).unwrap()));
            }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn all() -> Vec<&'static str> {
    AGENTS.iter().map(|a| a.id).collect()
}

#[test]
fn link_creates_every_config_and_unlink_removes_them() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(r.join("open-schema.yaml"), "name: x\n").unwrap();
    let before = tree(r);
    let plan = plan_link(r, &all()).unwrap();
    let paths: Vec<&str> = plan.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, [".mcp.json", ".codex/config.toml", ".gemini/settings.json", ".cursor/mcp.json", "opencode.json", "AGENTS.md"]);
    assert!(plan.iter().all(|c| c.before.is_none() && c.error.is_none()));
    assert_eq!(fs::read_dir(r).unwrap().count(), 1, "the preview writes nothing");
    apply(r, &plan).unwrap();

    let mcp: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(mcp["mcpServers"]["open-schema"], serde_json::json!({ "command": "open-schema", "args": ["mcp"], "type": "stdio" }));
    assert_eq!(fs::read_to_string(r.join(".codex/config.toml")).unwrap(), "[mcp_servers.open-schema]\ncommand = \"open-schema\"\nargs = [\"mcp\"]\n");
    let gemini: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".gemini/settings.json")).unwrap()).unwrap();
    assert_eq!(gemini["context"]["fileName"], serde_json::json!(["AGENTS.md", "GEMINI.md"]));
    let oc: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join("opencode.json")).unwrap()).unwrap();
    assert_eq!(oc["mcp"]["servers"]["open-schema"]["command"], serde_json::json!(["open-schema", "mcp"]));
    assert_eq!(oc["$schema"], "https://opencode.ai/config.json");
    let agents = fs::read_to_string(r.join("AGENTS.md")).unwrap();
    assert!(agents.starts_with("# AGENTS.md\n\n<!-- open-schema:begin v") && agents.ends_with("<!-- open-schema:end -->\n"));
    let mut l = linked(r);
    l.sort();
    let mut expected = all();
    expected.sort();
    assert_eq!(l, expected);
    assert!(plan_link(r, &all()).unwrap().is_empty(), "linking again changes nothing");
    assert!(!outdated(r));

    apply(r, &plan_unlink(r)).unwrap();
    assert_eq!(tree(r), before);
    assert!(!r.join(".codex").exists() && !r.join(".gemini").exists());
    assert!(linked(r).is_empty());
}

#[test]
fn existing_files_keep_everything_else() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let mcp = "{\n  \"mcpServers\": {\n    \"other\": {\n      \"command\": \"x\"\n    }\n  },\n  \"zeta\": 1,\n  \"alpha\": 2\n}\n";
    fs::write(r.join(".mcp.json"), mcp).unwrap();
    fs::create_dir_all(r.join(".codex")).unwrap();
    let toml = "# my settings\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"y\"\n";
    fs::write(r.join(".codex/config.toml"), toml).unwrap();
    fs::create_dir_all(r.join(".gemini")).unwrap();
    fs::write(r.join(".gemini/settings.json"), "{\"context\":{\"fileName\":\"CONTEXT.md\"},\"theme\":\"dark\"}").unwrap();
    let agents = "# Rules\n\nBe nice.\n";
    fs::write(r.join("AGENTS.md"), agents).unwrap();
    let claude = "# Claude\nUse tabs.";
    fs::write(r.join("CLAUDE.md"), claude).unwrap();

    apply(r, &plan_link(r, &["claude", "codex", "gemini"]).unwrap()).unwrap();
    let m = fs::read_to_string(r.join(".mcp.json")).unwrap();
    assert!(m.find("zeta").unwrap() < m.find("alpha").unwrap(), "key order kept: {m}");
    assert!(m.contains("\"other\""));
    let t = fs::read_to_string(r.join(".codex/config.toml")).unwrap();
    assert!(t.starts_with(toml) && t.contains("[mcp_servers.open-schema]"), "{t}");
    let g: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".gemini/settings.json")).unwrap()).unwrap();
    assert_eq!(g["context"]["fileName"], serde_json::json!(["CONTEXT.md", "AGENTS.md"]));
    assert!(fs::read_to_string(r.join("AGENTS.md")).unwrap().starts_with("# Rules\n\nBe nice.\n\n<!-- open-schema:begin"));
    assert_eq!(fs::read_to_string(r.join("CLAUDE.md")).unwrap(), "# Claude\nUse tabs.\n\n<!-- open-schema -->\n@AGENTS.md\n");

    apply(r, &plan_unlink(r)).unwrap();
    assert_eq!(fs::read_to_string(r.join(".mcp.json")).unwrap(), mcp);
    assert_eq!(fs::read_to_string(r.join(".codex/config.toml")).unwrap(), toml);
    let g: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".gemini/settings.json")).unwrap()).unwrap();
    assert_eq!(g, serde_json::json!({ "context": { "fileName": ["CONTEXT.md"] }, "theme": "dark" }));
    assert_eq!(fs::read_to_string(r.join("AGENTS.md")).unwrap(), agents);
    assert_eq!(fs::read_to_string(r.join("CLAUDE.md")).unwrap(), "# Claude\nUse tabs.\n");
}

#[test]
fn malformed_files_are_never_touched() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(r.join(".mcp.json"), "{ // comment\n \"mcpServers\": {} }").unwrap();
    fs::write(r.join("opencode.json"), "[1, 2]").unwrap();
    fs::create_dir_all(r.join(".codex")).unwrap();
    fs::write(r.join(".codex/config.toml"), "mcp_servers = 3\n").unwrap();
    fs::create_dir_all(r.join(".cursor")).unwrap();
    fs::write(r.join(".cursor/mcp.json"), "{\"mcpServers\": []}").unwrap();
    fs::create_dir_all(r.join(".gemini")).unwrap();
    fs::write(r.join(".gemini/settings.json"), "{\"context\": {\"fileName\": 5}}").unwrap();
    let plan = plan_link(r, &all()).unwrap();
    let errors: Vec<&str> = plan.iter().filter(|c| c.error.is_some()).map(|c| c.path.as_str()).collect();
    assert_eq!(errors, [".mcp.json", ".codex/config.toml", ".gemini/settings.json", ".cursor/mcp.json", "opencode.json"]);
    let snapshot = tree(r);
    let done = apply(r, &plan).unwrap();
    assert_eq!(done, ["AGENTS.md"]);
    let mut now = tree(r);
    now.retain(|(p, _)| p != "AGENTS.md");
    assert_eq!(now, snapshot);
    let unlink = plan_unlink(r);
    assert!(unlink.iter().filter(|c| c.path != "AGENTS.md").all(|c| c.error.is_some()), "{unlink:?}");
    fs::write(r.join(".codex/config.toml"), "[x\n").unwrap();
    assert!(plan_unlink(r).iter().any(|c| c.path == ".codex/config.toml" && c.error.as_deref().unwrap().contains("TOML")));
}

#[test]
fn apply_refuses_files_changed_since_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let plan = plan_link(r, &["claude"]).unwrap();
    fs::write(r.join(".mcp.json"), "{}").unwrap();
    assert!(apply(r, &plan).unwrap_err().contains(".mcp.json"));
    assert!(!r.join("AGENTS.md").exists(), "nothing written");
    assert!(plan_link(r, &["nope"]).is_err());
}

#[test]
fn old_sections_are_replaced_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(r.join("AGENTS.md"), "top\n\n<!-- open-schema:begin v0.0.1 -->\nold\n<!-- open-schema:end -->\nbottom\n").unwrap();
    assert!(outdated(r));
    apply(r, &plan_link(r, &["codex"]).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(r.join("AGENTS.md")).unwrap(), format!("top\n\n{}bottom\n", section(Dialect::Postgres)));
    assert!(!outdated(r));
    fs::write(r.join("AGENTS.md"), "").unwrap();
    apply(r, &plan_link(r, &["codex"]).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(r.join("AGENTS.md")).unwrap(), section(Dialect::Postgres));
    fs::write(r.join("AGENTS.md"), "no newline").unwrap();
    apply(r, &plan_link(r, &["codex"]).unwrap()).unwrap();
    assert!(fs::read_to_string(r.join("AGENTS.md")).unwrap().starts_with("no newline\n\n<!--"));
}

#[test]
fn claude_md_import_is_added_once_and_only_if_present() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    apply(r, &plan_link(r, &["claude"]).unwrap()).unwrap();
    assert!(!r.join("CLAUDE.md").exists(), "never created");
    fs::write(r.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    assert!(plan_link(r, &["claude"]).unwrap().is_empty());
    apply(r, &plan_unlink(r)).unwrap();
    assert_eq!(fs::read_to_string(r.join("CLAUDE.md")).unwrap(), "@AGENTS.md\n", "the user's own import stays");
    fs::write(r.join("CLAUDE.md"), "").unwrap();
    apply(r, &plan_link(r, &["claude"]).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(r.join("CLAUDE.md")).unwrap(), "\n<!-- open-schema -->\n@AGENTS.md\n");
    apply(r, &plan_unlink(r)).unwrap();
    assert!(!r.join("CLAUDE.md").exists(), "deleted when only our lines were in it");
    fs::write(r.join("CLAUDE.md"), "# C\r\nrule\r\n").unwrap();
    apply(r, &plan_link(r, &["claude"]).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(r.join("CLAUDE.md")).unwrap(), "# C\r\nrule\r\n\r\n<!-- open-schema -->\r\n@AGENTS.md\r\n");
    apply(r, &plan_unlink(r)).unwrap();
    assert_eq!(fs::read_to_string(r.join("CLAUDE.md")).unwrap(), "# C\r\nrule\r\n", "line endings kept");
}

#[test]
fn detects_agents_on_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join(if cfg!(windows) { "claude.cmd" } else { "claude" }), "").unwrap();
    fs::write(bin.join(if cfg!(windows) { "codex.exe" } else { "codex" }), "").unwrap();
    fs::create_dir_all(bin.join("gemini")).unwrap(); // a folder is not a program
    assert_eq!(detect(std::slice::from_ref(&bin)), ["claude", "codex"]);
    let path = std::env::join_paths([bin.clone()]).unwrap();
    let dirs = search_dirs(Some(&path), Some(dir.path()));
    assert_eq!(dirs[0], bin);
    assert!(dirs.contains(&dir.path().join(".local/bin")));
    assert!(search_dirs(None, None).iter().any(|d| d.ends_with("bin")));
}

#[cfg(unix)]
#[test]
fn installs_the_command_as_a_link() {
    let home = tempfile::tempdir().unwrap();
    let exe = home.path().join("app");
    fs::write(&exe, "").unwrap();
    let link = install_command(&exe, home.path()).unwrap();
    assert_eq!(fs::read_link(&link).unwrap(), exe);
    install_command(&exe, home.path()).unwrap();
    // A link left broken (the folder of an AppImage that was closed) is repaired.
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(home.path().join("gone"), &link).unwrap();
    install_command(&exe, home.path()).unwrap();
    assert_eq!(fs::read_link(&link).unwrap(), exe);
    fs::remove_file(&link).unwrap();
    fs::write(&link, "mine").unwrap();
    assert!(install_command(&exe, home.path()).is_err());
    assert_eq!(fs::read_to_string(&link).unwrap(), "mine");
}

/// The variables of an AppImage, as its runtime sets them.
#[cfg(unix)]
fn appimage(appdir: &Path) -> impl Fn(&str) -> Option<OsString> {
    let appdir = appdir.as_os_str().to_owned();
    move |k| match k {
        "APPIMAGE" => Some("/opt/OpenSchema.AppImage".into()),
        "APPDIR" => Some(appdir.clone()),
        "OWD" => Some("/home/me/project".into()),
        _ => None,
    }
}

#[cfg(unix)]
#[test]
fn inside_an_appimage_the_command_is_the_appimage_and_runs_where_it_was_typed() {
    let mount = tempfile::tempdir().unwrap();
    let exe = mount.path().join("usr/bin/OpenSchema");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "").unwrap();
    let exe = exe.canonicalize().unwrap();
    let env = appimage(mount.path());
    // The mounted folder is gone once the app is closed: the file of the AppImage stays.
    assert_eq!(command_target(&exe, &env), Path::new("/opt/OpenSchema.AppImage"));
    assert_eq!(started_in(&exe, &env), Some("/home/me/project".into()));
    // Outside an AppImage.
    assert_eq!(command_target(&exe, &|_| None), exe);
    assert_eq!(started_in(&exe, &|_| None), None);
    // Variables inherited from another AppImage (an editor that started the app) are not ours.
    let other = appimage(Path::new("/tmp/.mount_other"));
    assert_eq!(command_target(&exe, &other), exe);
    assert_eq!(started_in(&exe, &other), None);
}

#[test]
fn gemini_lists_and_claude_md_blank_lines() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir_all(r.join(".gemini")).unwrap();
    fs::write(r.join(".gemini/settings.json"), "{\"context\":{\"fileName\":[\"X.md\"]}}").unwrap();
    fs::write(r.join("CLAUDE.md"), "# C\n\n").unwrap();
    apply(r, &plan_link(r, &["gemini", "claude"]).unwrap()).unwrap();
    let g: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".gemini/settings.json")).unwrap()).unwrap();
    assert_eq!(g["context"]["fileName"], serde_json::json!(["X.md", "AGENTS.md"]));
    apply(r, &plan_unlink(r)).unwrap();
    assert_eq!(fs::read_to_string(r.join("CLAUDE.md")).unwrap(), "# C\n\n", "back to the bytes it had");
    assert_eq!(fs::read_to_string(r.join(".gemini/settings.json")).unwrap().replace([' ', '\n'], ""), "{\"context\":{\"fileName\":[\"X.md\"]}}");
}

#[test]
fn the_users_own_gemini_context_stays() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir_all(r.join(".gemini")).unwrap();
    for own in ["\"AGENTS.md\"", "[\"AGENTS.md\"]", "[\"AGENTS.md\", \"X.md\"]"] {
        let text = format!("{{\"context\":{{\"fileName\":{own}}}}}");
        fs::write(r.join(".gemini/settings.json"), &text).unwrap();
        apply(r, &plan_link(r, &["gemini"]).unwrap()).unwrap();
        let g: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".gemini/settings.json")).unwrap()).unwrap();
        assert_eq!(g["context"]["fileName"], serde_json::from_str::<serde_json::Value>(own).unwrap(), "no duplicate");
        apply(r, &plan_unlink(r)).unwrap();
        let g: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".gemini/settings.json")).unwrap()).unwrap();
        assert_eq!(g["context"]["fileName"], serde_json::from_str::<serde_json::Value>(own).unwrap(), "kept on unlink");
    }
}

#[cfg(unix)]
#[test]
fn links_out_of_the_project_are_never_followed() {
    let outside = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(outside.path().join("CLAUDE.md"), "global\n").unwrap();
    fs::write(outside.path().join("config.toml"), "model = \"x\"\n").unwrap();
    std::os::unix::fs::symlink(outside.path().join("CLAUDE.md"), r.join("CLAUDE.md")).unwrap();
    std::os::unix::fs::symlink(outside.path(), r.join(".codex")).unwrap();
    let plan = plan_link(r, &["claude", "codex"]).unwrap();
    let refused: Vec<&str> = plan.iter().filter(|c| c.error.as_deref() == Some("symbolic link: not changed")).map(|c| c.path.as_str()).collect();
    assert_eq!(refused, [".codex/config.toml", "CLAUDE.md"]);
    apply(r, &plan).unwrap();
    assert_eq!(fs::read_to_string(outside.path().join("CLAUDE.md")).unwrap(), "global\n");
    assert_eq!(fs::read_to_string(outside.path().join("config.toml")).unwrap(), "model = \"x\"\n");
    assert!(plan_unlink(r).iter().filter(|c| c.path != "AGENTS.md" && c.path != ".mcp.json").all(|c| c.error.is_some()));
}

#[test]
fn entry_shapes_and_empty_files() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(r.join(".mcp.json"), "  \n").unwrap();
    fs::write(r.join("opencode.json"), "{\"$schema\": \"https://opencode.ai/config.json\", \"theme\": \"x\"}").unwrap();
    apply(r, &plan_link(r, &["claude", "gemini", "opencode"]).unwrap()).unwrap();
    let g: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join(".gemini/settings.json")).unwrap()).unwrap();
    assert_eq!(g["mcpServers"]["open-schema"], serde_json::json!({ "command": "open-schema", "args": ["mcp"] }), "Gemini takes no type");
    assert!(fs::read_to_string(r.join(".mcp.json")).unwrap().contains("open-schema"), "an empty file is an empty object");
    apply(r, &plan_unlink(r)).unwrap();
    assert!(!r.join(".mcp.json").exists());
    let oc: serde_json::Value = serde_json::from_str(&fs::read_to_string(r.join("opencode.json")).unwrap()).unwrap();
    assert_eq!(oc["theme"], "x", "the user's keys keep the file");
}

#[test]
fn launch_with_prompt_reads_the_prompt_from_a_variable() {
    use open_schema_cli::setup::{prompt_value, PROMPT_VAR};
    assert_eq!(PROMPT_VAR, "OPEN_SCHEMA_ANALYZE");
    assert_eq!(launch_with_prompt(agent("claude").unwrap(), false).unwrap(), "claude \"$OPEN_SCHEMA_ANALYZE\"");
    assert_eq!(launch_with_prompt(agent("codex").unwrap(), true).unwrap(), "codex $env:OPEN_SCHEMA_ANALYZE");
    assert_eq!(launch_with_prompt(agent("gemini").unwrap(), false).unwrap(), "gemini -i \"$OPEN_SCHEMA_ANALYZE\"");
    assert_eq!(launch_with_prompt(agent("opencode").unwrap(), true).unwrap(), "opencode --prompt $env:OPEN_SCHEMA_ANALYZE");
    assert_eq!(launch_with_prompt(agent("copilot").unwrap(), false), None);
    assert_eq!(AGENTS.iter().filter(|a| a.prompt_arg.is_none()).map(|a| a.id).collect::<Vec<_>>(), ["copilot"]);
    // One line; no double quote on Windows.
    assert_eq!(prompt_value("a\nb\x1b\"c'\\", false), "a b \"c'\\");
    assert_eq!(prompt_value("a\r\"c", true), "a 'c");
}

#[cfg(unix)]
#[test]
fn the_prompt_variable_survives_a_real_shell() {
    let p = "it's \"q\" $(echo no) `no` $HOME \\ \\' ' '' ;|&<> * ? ~ !x";
    let line = launch_with_prompt(agent("claude").unwrap(), false).unwrap();
    let arg = line.strip_prefix("claude ").unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(format!("printf '%s' {arg}")).env("OPEN_SCHEMA_ANALYZE", p).output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), p);
}
