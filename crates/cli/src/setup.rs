//! "Collega coding agent" (SPEC §7.3): adds or removes only the `open-schema` entry in each agent's
//! project config, plus a versioned section in `AGENTS.md`. Malformed files are never touched, user
//! configs outside the Project never read or written.

use crate::guide::{dialect_at, guide};
use open_schema_core::dialect::Dialect;
use serde_json::{json, Map, Value};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

pub const SERVER: &str = "open-schema";
const AGENTS_MD: &str = "AGENTS.md";
const CLAUDE_MD: &str = "CLAUDE.md";
const IMPORT_LINE: &str = "@AGENTS.md";
/// Marks the import line open-schema added, so "Scollega" never removes one the user wrote.
const IMPORT_MARK: &str = "<!-- open-schema -->";
const END: &str = "<!-- open-schema:end -->";

fn begin() -> String {
    format!("<!-- open-schema:begin v{} -->", crate::VERSION)
}

/// A coding agent the app knows how to connect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    /// Executable looked up on the PATH.
    pub bin: &'static str,
    /// Command that starts it in a terminal.
    pub launch: &'static str,
    /// Its project config file.
    pub file: &'static str,
    /// What the user still has to do after the files are written.
    pub steps: &'static str,
    #[serde(skip)]
    pub steps_en: &'static str,
    /// How `launch` takes an initial prompt: `Some("")` as the first argument, `Some(flag)` after a
    /// flag, `None` when it cannot (SPEC §7.2, "Analizza").
    pub prompt_arg: Option<&'static str>,
}

pub const AGENTS: &[Agent] = &[
    Agent { id: "claude", name: "Claude Code", bin: "claude", launch: "claude", file: ".mcp.json", steps: "Avvia `claude` nella cartella del Progetto e approva il server open-schema quando lo chiede (oppure da /mcp).", steps_en: "Start `claude` in the Project folder and approve the open-schema server when it asks (or from /mcp).", prompt_arg: Some("") },
    Agent { id: "codex", name: "Codex", bin: "codex", launch: "codex", file: ".codex/config.toml", steps: "Codex legge .codex/config.toml solo nei progetti fidati: avvia `codex` nella cartella e confermala come fidata.", steps_en: "Codex reads .codex/config.toml only in trusted projects: start `codex` in the folder and confirm it as trusted.", prompt_arg: Some("") },
    Agent { id: "gemini", name: "Gemini CLI", bin: "gemini", launch: "gemini", file: ".gemini/settings.json", steps: "Avvia `gemini` nella cartella e rendila fidata quando lo chiede (oppure con /trust).", steps_en: "Start `gemini` in the folder and trust it when it asks (or with /trust).", prompt_arg: Some("-i") },
    Agent { id: "cursor", name: "Cursor", bin: "cursor-agent", launch: "cursor-agent", file: ".cursor/mcp.json", steps: "In Cursor apri Impostazioni → MCP e abilita open-schema.", steps_en: "In Cursor open Settings → MCP and enable open-schema.", prompt_arg: Some("") },
    Agent { id: "opencode", name: "opencode", bin: "opencode", launch: "opencode", file: "opencode.json", steps: "Nessuna approvazione: opencode avvia il server da solo.", steps_en: "No approval needed: opencode starts the server by itself.", prompt_arg: Some("--prompt") },
    Agent { id: "copilot", name: "GitHub Copilot (VS Code)", bin: "code", launch: "code .", file: ".mcp.json", steps: "In VS Code apri .mcp.json, premi Avvia sul server open-schema e conferma la fiducia.", steps_en: "In VS Code open .mcp.json, press Start on the open-schema server and confirm that you trust it.", prompt_arg: None },
];

/// Environment variable of the terminal that holds the "Analizza" prompt.
pub const PROMPT_VAR: &str = "OPEN_SCHEMA_ANALYZE";

/// Shell line that starts `agent` with the prompt held in [`PROMPT_VAR`] as its first message.
/// The prompt never appears in the line: nothing of the model reaches the shell parser, and the
/// line stays short (a tty in canonical mode cuts long input). `None` when the agent takes no prompt.
pub fn launch_with_prompt(agent: &Agent, powershell: bool) -> Option<String> {
    let arg = agent.prompt_arg?;
    let var = if powershell { format!("$env:{PROMPT_VAR}") } else { format!("\"${PROMPT_VAR}\"") };
    Some([agent.launch, arg, &var].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" "))
}

/// The prompt as stored in [`PROMPT_VAR`]: one line; on Windows without `"`, which PowerShell
/// before 7.3 and the `.cmd` shims of npm agents would split arguments on.
pub fn prompt_value(prompt: &str, windows: bool) -> String {
    prompt.chars().map(|c| if c.is_control() { ' ' } else if windows && c == '"' { '\'' } else { c }).collect()
}

pub fn agent(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id == id)
}

/// Agents whose executable is in one of `dirs` (the PATH, plus the usual install folders).
pub fn detect(dirs: &[PathBuf]) -> Vec<&'static str> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ""] } else { &[""] };
    AGENTS.iter().filter(|a| dirs.iter().any(|d| exts.iter().any(|e| d.join(format!("{}{e}", a.bin)).is_file()))).map(|a| a.id).collect()
}

/// The PATH folders and, since apps started from the desktop often get a short PATH, the usual
/// places where agents are installed.
pub fn search_dirs(path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = path.map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
    if let Some(h) = home {
        v.extend([".local/bin", ".npm-global/bin", ".bun/bin", ".cargo/bin", ".volta/bin"].iter().map(|d| h.join(d)));
    }
    v.extend(["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].iter().map(PathBuf::from));
    v
}

/// One file the operation would write. `after: None` deletes it; `error` = left untouched.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileChange {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub error: Option<String>,
}

fn read(root: &Path, rel: &str) -> Option<String> {
    fs::read_to_string(root.join(rel)).ok()
}

fn entry_json(stdio_type: bool) -> Value {
    let mut e = json!({ "command": SERVER, "args": ["mcp"] });
    if stdio_type {
        e.as_object_mut().unwrap().insert("type".into(), "stdio".into());
    }
    e
}

/// Keys leading to the object that holds the server entries, and the entry itself.
fn json_spec(file: &str) -> (&'static [&'static str], Value) {
    match file {
        "opencode.json" => (&["mcp", "servers"], json!({ "type": "local", "command": [SERVER, "mcp"] })),
        ".gemini/settings.json" => (&["mcpServers"], entry_json(false)),
        _ => (&["mcpServers"], entry_json(true)),
    }
}

fn parse_obj(text: Option<&str>) -> Result<Map<String, Value>, String> {
    match text {
        None => Ok(Map::new()),
        Some(t) if t.trim().is_empty() => Ok(Map::new()),
        Some(t) => match serde_json::from_str::<Value>(t) {
            Ok(Value::Object(m)) => Ok(m),
            Ok(_) => Err(open_schema_core::lang::pick("non è un oggetto JSON", "not a JSON object").into()),
            Err(e) => Err(open_schema_core::tr!("JSON non valido ({e}): non modificato", "Invalid JSON ({e}): not changed")),
        },
    }
}

fn pretty(m: &Map<String, Value>) -> String {
    serde_json::to_string_pretty(m).expect("JSON values serialize") + "\n"
}

fn link_json(file: &str, text: Option<&str>) -> Result<String, String> {
    let mut root = parse_obj(text)?;
    if file == "opencode.json" && text.is_none() {
        root.insert("$schema".into(), "https://opencode.ai/config.json".into());
    }
    let (keys, entry) = json_spec(file);
    let mut obj = &mut root;
    for k in keys {
        let v = obj.entry(k.to_string()).or_insert_with(|| Value::Object(Map::new()));
        obj = v.as_object_mut().ok_or_else(|| open_schema_core::tr!("{k} non è un oggetto: non modificato", "{k} is not an object: not changed"))?;
    }
    obj.insert(SERVER.into(), entry);
    if file == ".gemini/settings.json" {
        let ctx = root.entry("context").or_insert_with(|| Value::Object(Map::new())).as_object_mut().ok_or(open_schema_core::lang::pick("context non è un oggetto: non modificato", "context is not an object: not changed"))?;
        let names = match ctx.get("fileName") {
            None => Some(vec![json!(AGENTS_MD), json!("GEMINI.md")]),
            Some(Value::String(s)) if s == AGENTS_MD => None,
            Some(Value::String(s)) => Some(vec![json!(s), json!(AGENTS_MD)]),
            Some(Value::Array(a)) if a.iter().any(|n| n == AGENTS_MD) => None,
            Some(Value::Array(a)) => Some(a.iter().cloned().chain([json!(AGENTS_MD)]).collect()),
            Some(_) => return Err(open_schema_core::lang::pick("context.fileName non valido: non modificato", "invalid context.fileName: not changed").into()),
        };
        if let Some(names) = names {
            ctx.insert("fileName".into(), Value::Array(names));
        }
    }
    Ok(pretty(&root))
}

/// `None` = delete the file (nothing of the user's left in it).
fn unlink_json(file: &str, text: &str) -> Result<Option<String>, String> {
    let mut root = parse_obj(Some(text))?;
    let original = root.clone();
    let (keys, _) = json_spec(file);
    fn remove(obj: &mut Map<String, Value>, keys: &[&str]) {
        match keys {
            [] => {
                obj.remove(SERVER);
            }
            [k, rest @ ..] => {
                if let Some(Value::Object(inner)) = obj.get_mut(*k) {
                    remove(inner, rest);
                    if inner.is_empty() {
                        obj.remove(*k);
                    }
                }
            }
        }
    }
    remove(&mut root, keys);
    if file == ".gemini/settings.json"
        && let Some(Value::Object(ctx)) = root.get_mut("context")
    {
        // Only what "Collega" adds goes: the whole default list, or AGENTS.md appended to the
        // user's own names. A list the user wrote with AGENTS.md in it stays.
        if let Some(Value::Array(names)) = ctx.get_mut("fileName") {
            if *names == [json!(AGENTS_MD), json!("GEMINI.md")] {
                ctx.remove("fileName");
            } else if names.len() > 1 && names.last() == Some(&json!(AGENTS_MD)) {
                names.pop();
            }
        }
        if ctx.is_empty() {
            root.remove("context");
        }
    }
    if file == "opencode.json" && root.len() == 1 && root.contains_key("$schema") {
        root.clear();
    }
    if root == original {
        return Ok(Some(text.to_string())); // nothing of ours: the file stays byte for byte
    }
    Ok((!root.is_empty()).then(|| pretty(&root)))
}

fn link_toml(text: Option<&str>) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.unwrap_or("").parse().map_err(|e| open_schema_core::tr!("TOML non valido ({e}): non modificato", "Invalid TOML ({e}): not changed"))?;
    let servers = doc.entry("mcp_servers").or_insert_with(|| {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        toml_edit::Item::Table(t)
    });
    let servers = servers.as_table_mut().ok_or(open_schema_core::lang::pick("mcp_servers non è una tabella: non modificato", "mcp_servers is not a table: not changed"))?;
    let mut t = toml_edit::Table::new();
    t["command"] = toml_edit::value(SERVER);
    let mut args = toml_edit::Array::new();
    args.push("mcp");
    t["args"] = toml_edit::value(args);
    servers.insert(SERVER, toml_edit::Item::Table(t));
    Ok(doc.to_string())
}

fn unlink_toml(text: &str) -> Result<Option<String>, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| open_schema_core::tr!("TOML non valido ({e}): non modificato", "Invalid TOML ({e}): not changed"))?;
    if let Some(servers) = doc.get_mut("mcp_servers").and_then(|s| s.as_table_mut()) {
        servers.remove(SERVER);
        if servers.is_empty() {
            doc.remove("mcp_servers");
        }
    }
    let out = doc.to_string();
    Ok((!out.trim().is_empty()).then_some(out))
}

/// The open-schema section between its markers.
pub fn section(dialect: Dialect) -> String {
    format!("{}\n{}{END}\n", begin(), guide(dialect))
}

/// Byte range of the section (with its trailing newline), whatever version wrote it.
fn section_range(text: &str) -> Option<std::ops::Range<usize>> {
    let start = text.find("<!-- open-schema:begin v")?;
    let end = text[start..].find(END)? + start + END.len();
    let end = if text[end..].starts_with('\n') { end + 1 } else { end };
    Some(start..end)
}

fn link_agents_md(text: Option<&str>, dialect: Dialect) -> String {
    let section = section(dialect);
    match text {
        None => format!("# AGENTS.md\n\n{}", section),
        Some(t) => match section_range(t) {
            Some(r) => format!("{}{}{}", &t[..r.start], section, &t[r.end..]),
            None if t.is_empty() => section,
            None => format!("{}{}\n{}", t, if t.ends_with('\n') { "" } else { "\n" }, section),
        },
    }
}

fn unlink_agents_md(text: &str) -> Option<String> {
    let Some(r) = section_range(text) else { return Some(text.to_string()) };
    let (head, tail) = (&text[..r.start], &text[r.end..]);
    // The blank line added before the section goes with it.
    let head = head.strip_suffix("\n\n").map(|h| format!("{h}\n")).unwrap_or_else(|| head.to_string());
    let out = format!("{head}{tail}");
    let rest = out.trim();
    (!(rest.is_empty() || rest == "# AGENTS.md")).then_some(out)
}

fn has_import(text: &str) -> bool {
    text.lines().any(|l| l.trim() == IMPORT_LINE)
}

/// Whether the section in `AGENTS.md` was written by another version (the app then links again).
pub fn outdated(root: &Path) -> bool {
    read(root, AGENTS_MD).is_some_and(|t| section_range(&t).is_some() && !t.contains(&begin()))
}

/// Agents whose config holds the open-schema entry.
pub fn linked(root: &Path) -> Vec<&'static str> {
    AGENTS
        .iter()
        .filter(|a| {
            let Some(t) = read(root, a.file) else { return false };
            if a.file.ends_with(".toml") {
                t.parse::<toml_edit::DocumentMut>().ok().is_some_and(|d| d.get("mcp_servers").and_then(|s| s.get(SERVER)).is_some())
            } else {
                let (keys, _) = json_spec(a.file);
                let v = serde_json::from_str::<Value>(&t).ok();
                v.as_ref().and_then(|v| keys.iter().try_fold(v, |v, k| v.get(*k))).and_then(|s| s.get(SERVER)).is_some()
            }
        })
        .map(|a| a.id)
        .collect()
}

/// A link anywhere on the way from the Project to the file could lead outside it (a cloned repo
/// with `.codex -> ~/.codex`): such files are never written.
fn through_link(root: &Path, path: &str) -> bool {
    let mut p = root.to_path_buf();
    path.split('/').any(|seg| {
        p.push(seg);
        fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink())
    })
}

fn change(root: &Path, path: &str, f: impl FnOnce(Option<&str>) -> Result<Option<String>, String>) -> FileChange {
    let before = read(root, path);
    if through_link(root, path) {
        return FileChange { path: path.into(), after: before.clone(), before, error: Some(open_schema_core::lang::pick("collegamento simbolico: non modificato", "symbolic link: not changed").into()) };
    }
    match f(before.as_deref()) {
        Ok(after) => FileChange { path: path.into(), before, after, error: None },
        Err(e) => FileChange { path: path.into(), after: before.clone(), before, error: Some(e) },
    }
}

/// What connecting these agents would write (nothing is written yet).
pub fn plan_link(root: &Path, ids: &[&str]) -> Result<Vec<FileChange>, String> {
    let mut files: Vec<&str> = vec![];
    for id in ids {
        let a = agent(id).ok_or_else(|| open_schema_core::tr!("agent sconosciuto: {id}", "unknown agent: {id}"))?;
        if !files.contains(&a.file) {
            files.push(a.file);
        }
    }
    let mut out: Vec<FileChange> = files
        .into_iter()
        .map(|f| change(root, f, |t| if f.ends_with(".toml") { link_toml(t).map(Some) } else { link_json(f, t).map(Some) }))
        .collect();
    out.push(change(root, AGENTS_MD, |t| Ok(Some(link_agents_md(t, dialect_at(root))))));
    if ids.contains(&"claude")
        && let Some(t) = read(root, CLAUDE_MD).filter(|t| !has_import(t))
    {
        let nl = if t.contains("\r\n") { "\r\n" } else { "\n" };
        let sep = if t.ends_with('\n') || t.is_empty() { "" } else { nl };
        out.push(change(root, CLAUDE_MD, |_| Ok(Some(format!("{t}{sep}{nl}{IMPORT_MARK}{nl}{IMPORT_LINE}{nl}")))));
    }
    Ok(out.into_iter().filter(|c| c.error.is_some() || c.before != c.after).collect())
}

/// What disconnecting would write: every entry and the section go; files left empty are deleted.
pub fn plan_unlink(root: &Path) -> Vec<FileChange> {
    let mut files: Vec<&str> = vec![];
    for a in AGENTS {
        if !files.contains(&a.file) {
            files.push(a.file);
        }
    }
    let mut out: Vec<FileChange> = files
        .into_iter()
        .filter(|f| root.join(f).is_file())
        .map(|f| change(root, f, |t| if f.ends_with(".toml") { unlink_toml(t.unwrap_or("")) } else { unlink_json(f, t.unwrap_or("")) }))
        .collect();
    if let Some(t) = read(root, AGENTS_MD) {
        out.push(change(root, AGENTS_MD, |_| Ok(unlink_agents_md(&t))));
    }
    if let Some(t) = read(root, CLAUDE_MD) {
        // Only the marked block "Collega" added, with the blank line before it.
        let ours = ["\r\n", "\n"].map(|nl| format!("{nl}{IMPORT_MARK}{nl}{IMPORT_LINE}{nl}"));
        if let Some(block) = ours.iter().find(|b| t.contains(b.as_str())) {
            let s = t.replacen(block.as_str(), "", 1);
            out.push(change(root, CLAUDE_MD, |_| Ok((!s.trim().is_empty()).then_some(s))));
        }
    }
    out.into_iter().filter(|c| c.error.is_some() || c.before != c.after).collect()
}

/// Writes the planned files (skipping those with an error), only if each still holds what the plan
/// read. Returns the paths written or deleted.
pub fn apply(root: &Path, changes: &[FileChange]) -> Result<Vec<String>, String> {
    let ok: Vec<&FileChange> = changes.iter().filter(|c| c.error.is_none()).collect();
    if let Some(c) = ok.iter().find(|c| read(root, &c.path) != c.before) {
        return Err(open_schema_core::tr!("{} è cambiato nel frattempo: riapri l'anteprima", "{} changed in the meantime: open the preview again", c.path));
    }
    let mut done = vec![];
    for c in ok {
        let full = root.join(&c.path);
        match &c.after {
            Some(text) => {
                if let Some(d) = full.parent() {
                    fs::create_dir_all(d).map_err(|e| format!("{}: {e}", c.path))?;
                }
                fs::write(&full, text).map_err(|e| format!("{}: {e}", c.path))?;
            }
            None => {
                fs::remove_file(&full).map_err(|e| format!("{}: {e}", c.path))?;
                // A config folder we created (.codex, .gemini, .cursor) goes if left empty.
                if let Some(d) = full.parent().filter(|d| *d != root) {
                    let _ = fs::remove_dir(d);
                }
            }
        }
        done.push(c.path.clone());
    }
    Ok(done)
}

/// `open-schema agent-setup`: how to connect any MCP-capable agent.
pub fn agent_setup_markdown(dialect: Dialect) -> String {
    let (database, guide) = (dialect.label(), guide(dialect));
    format!(
        "# Connect a coding agent to open-schema

open-schema is a database modeller: the model of this Project is Schema SQL ({database}) in \
`schema/` and diagrams in `diagrams/`. Its MCP server lets an agent read and change the model with \
the same operations as the app; every change is marked for the user's review.

## MCP server

- Command: `open-schema mcp` (run in the Project folder, or add `--project <dir>`)
- Transport: stdio. No environment variables, no credentials.

Generic stdio block:

```json
{{ \"mcpServers\": {{ \"open-schema\": {{ \"command\": \"open-schema\", \"args\": [\"mcp\"] }} }} }}
```

Known commands:

- Claude Code: `claude mcp add --scope project open-schema -- open-schema mcp`
- Codex: `codex mcp add open-schema -- open-schema mcp`
- Gemini CLI: `gemini mcp add open-schema open-schema mcp`
- opencode: `opencode mcp add open-schema -- open-schema mcp`

## Instructions for the agent

Add this to the agent's instructions file (`AGENTS.md` is read by most agents):

{guide}"
    )
}

/// Whether `exe` is inside the mounted folder of an AppImage. The variables alone do not tell it: a
/// process started by another AppImage (an editor, say) inherits them.
fn in_appimage(exe: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> bool {
    env("APPDIR").is_some_and(|d| exe.starts_with(fs::canonicalize(&d).unwrap_or_else(|_| d.into())))
}

/// What the installed command points to. In an AppImage, `exe` is in a folder that is mounted while
/// the app runs: the file that stays is the AppImage itself.
pub fn command_target(exe: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    env("APPIMAGE").filter(|_| in_appimage(exe, env)).map_or_else(|| exe.to_path_buf(), PathBuf::from)
}

/// The folder a command was typed in, when an AppImage started it: it runs in its mounted folder.
pub fn started_in(exe: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    env("OWD").filter(|_| in_appimage(exe, env)).map(PathBuf::from)
}

/// Makes `open-schema` runnable from a terminal: a link in `~/.local/bin` (Linux, macOS) or a
/// `.cmd` in the per-user WindowsApps folder, which is on the PATH by default. Returns its path.
pub fn install_command(exe: &Path, home: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData/Local")).join("Microsoft/WindowsApps");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let target = dir.join("open-schema.cmd");
        fs::write(&target, format!("@\"{}\" %*\r\n", exe.display())).map_err(|e| e.to_string())?;
        Ok(target)
    }
    #[cfg(not(windows))]
    {
        let dir = home.join(".local/bin");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let target = dir.join("open-schema");
        match fs::symlink_metadata(&target) {
            Ok(m) if m.file_type().is_symlink() => fs::remove_file(&target).map_err(|e| e.to_string())?,
            Ok(_) => return Err(open_schema_core::tr!("{} esiste già e non è un collegamento: non sovrascritto", "{} already exists and is not a link: not overwritten", target.display())),
            Err(_) => {}
        }
        std::os::unix::fs::symlink(exe, &target).map_err(|e| e.to_string())?;
        Ok(target)
    }
}
