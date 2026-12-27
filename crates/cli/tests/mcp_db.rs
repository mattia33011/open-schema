//! The MCP tools `compare`, `plan` and `stats` against a real Postgres 18 (Docker): the real binary
//! on stdio with a private HOME, config folder and pgpass. Set OPEN_SCHEMA_SKIP_DOCKER=1 to skip.

#[path = "../../pg/tests/common/mod.rs"]
mod common;

use common::{Pg, Setup};
use open_schema_core::ddl::full_script;
use open_schema_core::project::Project;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const PASSWORD: &str = "s3cr3t-xyz";

struct Agent {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    id: u64,
    /// Everything the server said.
    log: String,
}

impl Agent {
    fn start(s: &Setup, pgpass: &std::path::Path) -> Agent {
        let cfg = s.config.path();
        let mut child = Command::new(env!("CARGO_BIN_EXE_open-schema-cli"))
            .args(["--project", s.root().to_str().unwrap(), "mcp"])
            .env_clear()
            .env("LC_ALL", "it_IT.UTF-8")
            // Coverage of the spawned server counts too (cargo llvm-cov).
            .envs(std::env::vars().filter(|(k, _)| k.starts_with("LLVM_PROFILE")))
            .env("HOME", cfg)
            .env("XDG_CONFIG_HOME", cfg)
            .env("PGPASSFILE", pgpass)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut a = Agent { child, stdin: Some(stdin), stdout, id: 0, log: String::new() };
        a.request("initialize", json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }));
        let w = a.stdin.as_mut().unwrap();
        writeln!(w, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).unwrap();
        w.flush().unwrap();
        a
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        let w = self.stdin.as_mut().unwrap();
        writeln!(w, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).unwrap();
        w.flush().unwrap();
        loop {
            let mut line = String::new();
            assert!(self.stdout.read_line(&mut line).unwrap() > 0, "server closed");
            self.log.push_str(&line);
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                return v;
            }
        }
    }

    /// `Ok(structuredContent)` or `Err(error text)`.
    fn call(&mut self, tool: &str, environment: &str) -> Result<Value, String> {
        let r = self.request("tools/call", json!({ "name": tool, "arguments": { "environment": environment } }));
        let res = &r["result"];
        if res["isError"] == true {
            Err(res["content"][0]["text"].as_str().unwrap_or_default().to_string())
        } else {
            Ok(res["structuredContent"].clone())
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.stdin.take();
        for _ in 0..100 {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = self.child.kill();
    }
}

#[test]
fn compare_plan_and_stats_follow_ai_access() {
    let Some(pg) = Pg::start(Some(PASSWORD)) else { return };
    let s = Setup::new(&pg, &["dev", "prod"], |ds| ds.ai_access = ds.id == "dev");
    let pgpass = s.config.path().join("pgpass");
    std::fs::write(&pgpass, format!("127.0.0.1:{}:*:postgres:{PASSWORD}\n", pg.port)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&pgpass, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let count = |db: &str| pg.value(db, "SELECT count(*) FROM pg_tables WHERE schemaname IN ('public', 'store')");
    let mut agent = Agent::start(&s, &pgpass);

    // No apply tool, and the three read tools are there.
    let tools = agent.request("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for want in ["compare", "plan", "stats"] {
        assert!(names.contains(&want), "{names:?}");
    }
    assert!(names.iter().all(|n| !n.contains("apply") && !n.contains("sync")), "{names:?}");

    // A datasource not opened to agents: refused, for every tool, and nothing is read.
    for tool in ["compare", "plan", "stats"] {
        let e = agent.call(tool, "prod").unwrap_err();
        assert!(e.contains("ai_access"), "{tool}: {e}");
    }
    assert!(agent.call("compare", "nope").is_err());

    let c = agent.call("compare", "dev").unwrap();
    assert_eq!(c["database"], "dev");
    assert!(c["comparison"]["changes"].as_array().is_some_and(|c| !c.is_empty()), "{c}");

    let p = agent.call("plan", "dev").unwrap();
    assert!(p["plan"]["steps"].as_array().is_some_and(|c| !c.is_empty()), "{p}");
    assert!(p["script"].as_str().unwrap().contains("CREATE TABLE"));
    assert_eq!(count("dev"), "0", "plan must execute nothing");

    // Statistics of a database that has tables.
    let project = Project::open(s.root()).unwrap();
    pg.psql("dev", &full_script(&project.schema).unwrap().join("\n\n")).unwrap();
    let st = agent.call("stats", "dev").unwrap();
    assert_eq!(st["database"], "dev");
    let tables = st["stats"]["tables"].as_array().unwrap();
    assert!(tables.iter().any(|t| t["table"].as_str().is_some_and(|n| n.contains("product"))), "{st}");
    assert_eq!(count("prod"), "0");

    assert!(!agent.log.contains(PASSWORD), "the password reached an agent");
}
