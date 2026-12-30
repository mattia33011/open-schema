//! The MCP server end to end: the real binary on stdio, spoken to as an agent would.

use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const SQL: &str = "CREATE TABLE public.customer (id bigint PRIMARY KEY, email text);\n\
CREATE TABLE public.orders (id bigint PRIMARY KEY, customer_id bigint REFERENCES public.customer (id));\n\
CREATE VIEW public.big_orders AS SELECT id FROM public.orders;\n";

struct Agent {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    id: u64,
    /// What the server says of itself at the start.
    instructions: String,
}

impl Agent {
    fn start(root: &Path, name: &str) -> Agent {
        let mut child = Command::new(env!("CARGO_BIN_EXE_open-schema-cli"))
            .args(["--project", root.to_str().unwrap(), "mcp"])
            .env("LC_ALL", "it_IT.UTF-8")
            .env("OPEN_SCHEMA_LANG", "en") // not the choice of who runs the tests
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut a = Agent { child, stdin: Some(stdin), stdout, id: 0, instructions: String::new() };
        let init = a.request("initialize", json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": name, "version": "1" } }));
        assert_eq!(init["result"]["serverInfo"]["name"], "open-schema");
        a.instructions = init["result"]["instructions"].as_str().unwrap().to_string();
        a.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        a
    }

    fn send(&mut self, v: Value) {
        let w = self.stdin.as_mut().unwrap();
        writeln!(w, "{v}").unwrap();
        w.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let mut line = String::new();
            assert!(self.stdout.read_line(&mut line).unwrap() > 0, "server closed");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                return v;
            }
        }
    }

    /// `Ok(structuredContent)` or `Err(error text)`.
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        let r = self.request("tools/call", json!({ "name": tool, "arguments": args }));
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
        // Closing stdin ends the session: the server exits by itself (and writes its coverage).
        self.stdin.take();
        for _ in 0..100 {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        panic!("the MCP server did not exit when its client went away");
    }
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("open-schema.yaml"), "name: shop\n").unwrap();
    fs::create_dir_all(dir.path().join("schema")).unwrap();
    fs::create_dir_all(dir.path().join("diagrams")).unwrap();
    fs::write(dir.path().join("schema/all.sql"), SQL).unwrap();
    fs::write(dir.path().join("diagrams/main.yaml"), "diagram: Main\nentities:\n  - { ref: public.customer, x: 0, y: 0 }\n").unwrap();
    dir
}

#[test]
fn lists_tools_with_schemas_and_the_guide_prompt() {
    let dir = project();
    let mut a = Agent::start(dir.path(), "test");
    let tools = a.request("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for n in ["overview", "describe", "search", "usages", "validate", "ddl", "compatibility", "review_status", "edit", "diagram_edit"] {
        assert!(names.contains(&n), "{n} missing in {names:?}");
    }
    assert!(!tools.to_string().contains("\"format\":\"uint"), "integer formats unknown to clients");
    let edit = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "edit").unwrap();
    assert!(edit["inputSchema"].to_string().contains("RenameColumn"));
    assert!(edit["outputSchema"]["properties"]["to_review"].is_object());
    let overview = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "overview").unwrap();
    assert_eq!(overview["annotations"]["readOnlyHint"], true);
    for forbidden in ["apply", "accept", "reject", "credentials", "git"] {
        assert!(!names.iter().any(|n| n.contains(forbidden)), "{forbidden} must not be exposed");
    }
    let p = a.request("prompts/get", json!({ "name": "open-schema-guide" }));
    assert!(p["result"]["messages"][0]["content"]["text"].as_str().unwrap().contains("@ai"));
    // "Analizza": whole Project, or the listed tables (blank entries ignored).
    let prompts = a.request("prompts/list", json!({}));
    let analyze = prompts["result"]["prompts"].as_array().unwrap().iter().find(|p| p["name"] == "analyze").unwrap();
    assert_eq!(analyze["arguments"][0]["name"], "tables");
    let all = a.request("prompts/get", json!({ "name": "analyze" }));
    let text = all["result"]["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("the whole Project") && text.contains("Do not change anything until the user agrees"), "{text}");
    let some = a.request("prompts/get", json!({ "name": "analyze", "arguments": { "tables": " public.a , ,public.b" } }));
    assert!(some["result"]["messages"][0]["content"]["text"].as_str().unwrap().contains("only these tables: public.a, public.b"));
    let blank = a.request("prompts/get", json!({ "name": "analyze", "arguments": { "tables": " , " } }));
    assert!(blank["result"]["messages"][0]["content"]["text"].as_str().unwrap().contains("the whole Project"));
}

#[test]
fn the_guide_names_the_database_of_the_project() {
    use open_schema_core::dialect::Dialect;
    for (dialect, name, other) in [(Dialect::Postgres, "PostgreSQL syntax", "SQLite"), (Dialect::Sqlite, "SQLite syntax", "PostgreSQL")] {
        let dir = tempfile::tempdir().unwrap();
        open_schema_core::project::Project::create_for(dialect, dir.path(), "p").unwrap();
        let mut a = Agent::start(dir.path(), "test");
        let p = a.request("prompts/get", json!({ "name": "open-schema-guide" }));
        let guide = p["result"]["messages"][0]["content"]["text"].as_str().unwrap();
        assert_eq!(guide, a.instructions);
        let tools = a.request("tools/list", json!({}));
        let edit = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "edit").unwrap();
        assert!(edit["description"].as_str().unwrap().contains("DDL of the Project's database") && !edit.to_string().contains("PostgreSQL DDL"));
        assert!(guide.matches(name).count() == 2 && !guide.contains(other), "{guide}");

        // The section of `AGENTS.md` and `agent-setup` have the same text.
        let plan = open_schema_cli::setup::plan_link(dir.path(), &["claude"]).unwrap();
        open_schema_cli::setup::apply(dir.path(), &plan).unwrap();
        assert!(fs::read_to_string(dir.path().join("AGENTS.md")).unwrap().contains(guide));
        let mut out = vec![];
        open_schema_cli::run(&["agent-setup".into()], dir.path(), &mut out, &mut vec![]);
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains(guide) && out.contains(&format!("Schema SQL ({})", dialect.label())), "{out}");
    }
}

#[test]
fn reads_the_project() {
    let dir = project();
    let mut a = Agent::start(dir.path(), "test");
    let o = a.call("overview", json!({ "limit": 1 })).unwrap();
    assert_eq!((o["project"].as_str(), o["total_tables"].as_u64(), o["tables"].as_array().unwrap().len()), (Some("shop"), Some(2), 1));
    assert_eq!(o["next_cursor"], "1");
    assert_eq!(o["objects"][0]["name"], "public.big_orders");
    assert_eq!(o["to_review"], 0);
    let o2 = a.call("overview", json!({ "cursor": "1" })).unwrap();
    assert_eq!((o2["tables"][0]["name"].as_str(), &o2["next_cursor"]), (Some("public.orders"), &Value::Null));
    assert!(a.call("overview", json!({ "cursor": "x" })).unwrap_err().contains("cursor"));

    let d = a.call("describe", json!({ "names": ["customer", "public.big_orders", "nope"] })).unwrap();
    assert_eq!(d["items"][0]["table"]["columns"][1]["name"], "email");
    assert!(d["items"][0]["sql"].as_str().unwrap().starts_with("CREATE TABLE public.customer"));
    assert_eq!(d["items"][1]["kind"], "view");
    assert_eq!(d["missing"], json!(["nope"]));

    let s = a.call("search", json!({ "query": "CUSTOMER" })).unwrap();
    let names: Vec<&str> = s["hits"].as_array().unwrap().iter().map(|h| h["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["public.customer", "public.orders.customer_id"]);
    assert!(a.call("search", json!({ "query": " " })).is_err());

    let u = a.call("usages", json!({ "table": "public.customer", "column": "id" })).unwrap();
    assert!(u["usages"].as_array().unwrap().iter().any(|x| x["kind"] == "fk-in"));
    assert!(a.call("usages", json!({ "table": "nope" })).is_err());

    let v = a.call("validate", json!({ "table": "public.orders" })).unwrap();
    assert!(v["issues"].as_array().unwrap().iter().all(|i| i["object"].as_str().unwrap().starts_with("public.orders")));
    assert!(v["total"].as_u64().unwrap() >= 1, "orders has an FK without index");

    let ddl = a.call("ddl", json!({})).unwrap();
    assert!(ddl["sql"].as_str().unwrap().find("public.customer").unwrap() < ddl["sql"].as_str().unwrap().find("CREATE TABLE public.orders").unwrap());
    assert!(a.call("ddl", json!({ "tables": ["orders"] })).unwrap()["sql"].as_str().unwrap().starts_with("CREATE TABLE public.orders"));
    assert!(a.call("ddl", json!({ "tables": ["nope"] })).is_err());
    assert!(a.call("ddl", json!({ "dialect": "mysql" })).is_err());
    fs::write(dir.path().join("schema/broken.sql"), "CREATE TABLE (").unwrap();
    assert!(a.call("ddl", json!({})).unwrap_err().contains("schema/broken.sql"), "never a script with objects missing");
    fs::remove_file(dir.path().join("schema/broken.sql")).unwrap();
    assert_eq!(a.call("compatibility", json!({ "dialect": "postgres" })).unwrap()["compatible"], true);
    assert!(a.call("compatibility", json!({ "dialect": "mysql" })).is_err());
}

#[test]
fn edits_are_atomic_canonical_and_marked() {
    let dir = project();
    let mut a = Agent::start(dir.path(), "Claude Code");
    let r = a
        .call(
            "edit",
            json!({ "ops": [
                { "op": "Sql", "sql": "CREATE TABLE public.coupon (code text PRIMARY KEY, discount numeric NOT NULL);" },
                { "op": "AddColumn", "table": { "schema": "public", "name": "orders" }, "column": { "name": "coupon_code", "data_type": "TEXT", "not_null": false, "default": null, "identity": null, "generated": null, "collation": null, "comment": null, "annotations": [] }, "position": null },
                { "op": "RenameColumn", "table": { "schema": "public", "name": "customer" }, "column": "email", "new_name": "mail" }
            ] }),
        )
        .unwrap();
    assert_eq!(r["changed"], json!(["public.coupon", "public.customer", "public.orders"]));
    assert_eq!(r["conflicts"], json!([]));
    let coupon = fs::read_to_string(dir.path().join("schema/public/coupon.sql")).unwrap();
    assert!(coupon.starts_with("-- @ai mcp:claude-code "), "{coupon}");
    let orders = fs::read_to_string(dir.path().join("schema/public/orders.sql")).unwrap();
    assert!(orders.contains("-- @ai mcp:claude-code") && orders.contains("  coupon_code text"), "canonical type: {orders}");
    let customer = fs::read_to_string(dir.path().join("schema/public/customer.sql")).unwrap();
    assert!(customer.contains("@prior email") && customer.contains("mail text"), "{customer}");
    assert!(!dir.path().join("schema/all.sql").exists(), "objects moved to their canonical files");

    let st = a.call("review_status", json!({})).unwrap();
    let objects: Vec<&str> = st["items"].as_array().unwrap().iter().map(|i| i["object"].as_str().unwrap()).collect();
    assert_eq!(objects, ["public.coupon", "public.customer.mail", "public.orders.coupon_code"]);
    assert!(st["items"].as_array().unwrap().iter().all(|i| i["from"] == "mcp:claude-code"));

    // All or nothing: the second operation fails, the first is not written.
    let before = fs::read_to_string(dir.path().join("schema/public/orders.sql")).unwrap();
    let e = a.call("edit", json!({ "ops": [
        { "op": "DropColumn", "table": { "schema": "public", "name": "orders" }, "column": "coupon_code" },
        { "op": "DropColumn", "table": { "schema": "public", "name": "orders" }, "column": "nope" }
    ] })).unwrap_err();
    assert!(e.contains("nope"), "{e}");
    assert_eq!(fs::read_to_string(dir.path().join("schema/public/orders.sql")).unwrap(), before);

    assert!(a.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE TABLE public.coupon (x int);" }] })).unwrap_err().contains("already exists"));
    assert!(a.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE VIEW public.big_orders AS SELECT 1;" }] })).unwrap_err().contains("already in the Project"));
    assert!(a.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE TABLE (" }] })).is_err());
    assert!(a.call("edit", json!({ "ops": [{ "op": "Sql" }] })).unwrap_err().contains("operation 0"));
    for refused in ["Review", "Accept", "Apply", "Commit"] {
        assert!(a.call("edit", json!({ "ops": [{ "op": refused, "targets": [] }] })).is_err(), "{refused}");
    }
    assert!(a.call("edit", json!({ "ops": [{ "kind": "Review", "op": "Accept", "targets": [] }] })).is_err());
}

#[test]
fn diagram_edits_are_marked() {
    let dir = project();
    let mut a = Agent::start(dir.path(), "codex");
    let r = a
        .call("diagram_edit", json!({ "ops": [
            { "op": "AddEntities", "path": "diagrams/main.yaml", "entities": [{ "ref": "public.orders", "x": 300, "y": 0 }] },
            { "op": "CreateDiagram", "path": "diagrams/sales.yaml", "name": "Sales" }
        ] }))
        .unwrap();
    assert_eq!(r["changed"], json!(["diagrams/main.yaml", "diagrams/sales.yaml"]));
    let main = fs::read_to_string(dir.path().join("diagrams/main.yaml")).unwrap();
    assert!(main.contains(r#"ref: public.orders, x: 300, y: 0, ai: { from: "mcp:codex""#), "{main}");
    assert!(fs::read_to_string(dir.path().join("diagrams/sales.yaml")).unwrap().contains("ai: { from: \"mcp:codex\""));
    a.call("diagram_edit", json!({ "ops": [{ "op": "AutoLayout", "path": "diagrams/main.yaml" }] })).unwrap();
    let main = fs::read_to_string(dir.path().join("diagrams/main.yaml")).unwrap();
    assert!(main.contains("ref: public.orders, x: 320, y: 0"), "orders points at customer: {main}");
    assert!(a.call("diagram_edit", json!({ "ops": [{ "op": "CreateDiagram", "path": "../evil.yaml", "name": "x" }] })).is_err());
    assert!(!dir.path().join("evil.yaml").exists());
}

#[test]
fn concurrent_agents_both_land() {
    let dir = project();
    let mut a = Agent::start(dir.path(), "a");
    let mut b = Agent::start(dir.path(), "b");
    a.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE TABLE public.ta (x int);" }] })).unwrap();
    b.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE TABLE public.tb (x int);" }] })).unwrap();
    let st = a.call("review_status", json!({})).unwrap();
    let from: Vec<&str> = st["items"].as_array().unwrap().iter().map(|i| i["from"].as_str().unwrap()).collect();
    assert_eq!(from, ["mcp:a", "mcp:b"]);
}

#[test]
fn review_status_lists_deletions_and_works_before_any_edit() {
    let dir = project();
    let mut a = Agent::start(dir.path(), "test");
    assert_eq!(a.call("review_status", json!({})).unwrap()["items"], json!([]), "no Accepted state yet");
    a.call("edit", json!({ "ops": [{ "op": "DropColumn", "table": { "schema": "public", "name": "customer" }, "column": "email" }] })).unwrap();
    let st = a.call("review_status", json!({})).unwrap();
    assert_eq!(st["items"][0]["change"], "removed");
    assert_eq!(st["items"][0]["from"], Value::Null);
    let hits = a.call("search", json!({ "query": "big_" })).unwrap();
    assert_eq!(hits["hits"][0]["kind"], "view");
    // Lint errors do not block the edit: they come back with it.
    let r = a.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE TABLE public.d (x int, x int);" }] })).unwrap();
    assert!(r["issues"].as_array().unwrap().iter().any(|i| i["code"] == "duplicate-name" && i["severity"] == "Error"), "{r}");
}

#[test]
fn edit_reports_only_its_own_problems_and_overview_counts() {
    let dir = project();
    let mut a = Agent::start(dir.path(), "test");
    let r = a.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE TABLE public.tag (x int);" }] })).unwrap();
    let objects: Vec<&str> = r["issues"].as_array().unwrap().iter().map(|i| i["object"].as_str().unwrap()).collect();
    assert!(!objects.is_empty() && objects.iter().all(|o| *o == "public.tag" || o.starts_with("public.tag.")), "{objects:?}");
    let o = a.call("overview", json!({})).unwrap();
    assert_eq!((o["to_review"].as_u64(), o["errors"].as_u64()), (Some(1), Some(0)));
    assert!(o["warnings"].as_u64().unwrap() > 0);
}

#[test]
fn tables_asked_for_are_noted_for_the_app() {
    use open_schema_core::reading::{current, now, FILE};
    let dir = project();
    let mut a = Agent::start(dir.path(), "test");
    a.call("describe", json!({ "names": ["customer"] })).unwrap();
    assert!(!dir.path().join(".open-schema").exists(), "a read creates nothing where the app was never used");

    fs::create_dir(dir.path().join(".open-schema")).unwrap();
    let seen = || current(dir.path(), now()).into_keys().collect::<Vec<_>>();
    a.call("overview", json!({})).unwrap();
    a.call("search", json!({ "query": "email" })).unwrap();
    a.call("ddl", json!({})).unwrap();
    a.call("describe", json!({ "names": ["big_orders", "nope"] })).unwrap();
    assert!(!dir.path().join(FILE).exists(), "the whole Project, a view or a missing name is not a table being read");
    a.call("describe", json!({ "names": ["customer", "nope"] })).unwrap();
    assert_eq!(seen(), ["public.customer"]);
    a.call("usages", json!({ "table": "public.orders" })).unwrap();
    assert_eq!(seen(), ["public.customer", "public.orders"]);
    fs::remove_file(dir.path().join(FILE)).unwrap();
    a.call("ddl", json!({ "tables": ["orders"] })).unwrap();
    assert_eq!(seen(), ["public.orders"]);
}

#[test]
fn names_with_dots_are_found() {
    let dir = project();
    fs::write(dir.path().join("schema/dots.sql"), "CREATE TABLE \"a.b\".t (id int PRIMARY KEY, d datetime);\n").unwrap();
    let mut a = Agent::start(dir.path(), "test");
    let v = a.call("describe", json!({ "names": ["a.b.t", "a.c.t"] })).unwrap();
    assert_eq!((&v["items"][0]["table"]["name"], &v["missing"]), (&json!({ "schema": "a.b", "name": "t" }), &json!(["a.c.t"])));
    a.call("usages", json!({ "table": "a.b.t" })).unwrap();
    assert!(a.call("ddl", json!({ "tables": ["a.b.t"] })).unwrap()["sql"].as_str().unwrap().contains("\"a.b\".t"));
    let v = a.call("validate", json!({ "table": "a.b.t" })).unwrap();
    assert!(v["issues"].as_array().unwrap().iter().any(|i| i["code"] == "unknown-type" && i["object"] == "a.b.t.d"), "{v}");
}

#[test]
fn a_sqlite_project_is_read_in_its_own_language() {
    let dir = tempfile::tempdir().unwrap();
    open_schema_core::project::Project::create_for(open_schema_core::dialect::Dialect::Sqlite, dir.path(), "library").unwrap();
    fs::create_dir_all(dir.path().join("schema/main")).unwrap();
    fs::write(dir.path().join("schema/main/all.sql"), include_str!("../../../fixtures/library.sql")).unwrap();
    let mut a = Agent::start(dir.path(), "test");
    let d = a.call("describe", json!({ "names": ["Book", "main.shelf", "nope"] })).unwrap();
    assert!(d["items"][0]["sql"].as_str().unwrap().contains(") WITHOUT ROWID;"), "{d}");
    assert_eq!((&d["items"][1]["kind"], &d["missing"]), (&json!("view"), &json!(["nope"])));
    let ddl = a.call("ddl", json!({ "tables": ["author"] })).unwrap();
    assert!(ddl["dialect"] == "sqlite" && ddl["sql"].as_str().unwrap().contains("AUTOINCREMENT"), "{ddl}");
    assert!(a.call("ddl", json!({})).unwrap()["sql"].as_str().unwrap().contains("CREATE VIRTUAL TABLE book_search"));
    assert!(a.call("ddl", json!({ "dialect": "postgres" })).unwrap_err().contains("the Project is for SQLite"));
    let u = a.call("usages", json!({ "table": "copy" })).unwrap();
    assert!(u.to_string().contains("main.shelf"), "{u}");
    let e = a.call("edit", json!({ "ops": [{ "op": "Sql", "sql": "CREATE TABLE Loan (id INTEGER PRIMARY KEY AUTOINCREMENT, isbn REFERENCES book); CREATE INDEX loan_i ON loan (isbn);" }] })).unwrap();
    assert!(!e.to_string().contains("\"error\""), "{e}");
    let d = a.call("describe", json!({ "names": ["Loan"] })).unwrap();
    assert!(d["items"][0]["sql"].as_str().unwrap().contains("CREATE INDEX loan_i ON Loan (isbn);"), "{d}");
    assert!(a.call("compatibility", json!({ "dialect": "sqlite" })).is_err());
    assert!(a.call("search", json!({ "query": "cheap" })).unwrap()["total"].as_u64().unwrap() >= 1);
}
