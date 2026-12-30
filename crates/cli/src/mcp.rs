//! `open-schema mcp`: the MCP server for coding agents (SPEC §7.1, stdio).
//!
//! Every call reads the Project from disk (the files are the truth: the app autosaves within a
//! second). Writes go through the same operations as the UI, as one atomic batch, saved in
//! canonical form and marked `mcp:<client>` for the user's review. Never available here: applying
//! to a database, Accept / Reject, credentials, Git.

use crate::guide::GUIDE;
use open_schema_core::dialect::Dialect;
use open_schema_core::import::plan::plan;
use open_schema_core::lint::{usages, Usage};
use open_schema_core::model::{Issue, QName, Schema, Severity, Table};
use open_schema_core::ops::{DiagramOp, ModelOp};
use open_schema_core::project::layout::stmt_rank;
use open_schema_core::project::Project;
use open_schema_core::reading;
use open_schema_core::review::{self, agent_origin, AiMark, Change};
use open_schema_core::session::{Op, Session};
use open_schema_core::sql::{assemble, parse_file};
use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{Implementation, PromptMessage, Role, ServerCapabilities, ServerConfig};
use rmcp::service::RequestContext;
use rmcp::{prompt, prompt_handler, prompt_router, tool, tool_handler, tool_router, RoleServer, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 500;

#[derive(Clone)]
pub struct Server {
    root: PathBuf,
    /// One write at a time: each one reads, changes and saves the whole Project.
    write: Arc<Mutex<()>>,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
}

/// `schema.name`, or `name` in `public`; where there are no schemas, the only one there is.
fn qname(schema: &Schema, s: &str) -> QName {
    // Names can have dots: one that exists is not split.
    if let Some(q) = schema.named(s).find(|q| q.to_string() == s) {
        return q.clone();
    }
    match s.split_once('.') {
        Some((a, b)) => QName::new(a, b),
        None => match schema.dialect.capabilities() {
            Ok(c) if !c.schemas => QName::new("main", s),
            _ => QName::new("public", s),
        },
    }
}

fn page<T>(items: Vec<T>, cursor: Option<&str>, limit: Option<u32>) -> Result<(Vec<T>, usize, Option<String>), String> {
    let start: usize = cursor.map(|c| c.parse().map_err(|_| open_schema_core::tr!("cursor non valido: {c}", "invalid cursor: {c}"))).transpose()?.unwrap_or(0);
    let limit = limit.map_or(DEFAULT_LIMIT, |l| (l as usize).clamp(1, MAX_LIMIT));
    let total = items.len();
    let end = start.saturating_add(limit).min(total);
    let next = (end < total).then(|| end.to_string());
    Ok((items.into_iter().skip(start).take(limit).collect(), total, next))
}

// ---- parameters ----

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PageParams {
    /// Opaque cursor from a previous response's `next_cursor`.
    pub cursor: Option<String>,
    /// Page size (default 100, max 500).
    pub limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AnalyzeParams {
    /// Comma-separated `schema.table` names to analyze; empty or absent = the whole Project.
    pub tables: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NamesParams {
    /// Tables or other objects, as `schema.name` (or `name` for `public`).
    pub names: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchParams {
    /// Text to find (case-insensitive) in names of tables, columns and objects, and in comments.
    pub query: String,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UsagesParams {
    /// `schema.table`.
    pub table: String,
    /// Only what uses this column.
    pub column: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ValidateParams {
    /// Only the problems of this table (`schema.table`).
    pub table: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct DdlParams {
    /// Only these tables (`schema.table`); the whole schema, dependency-ordered, if absent.
    pub tables: Option<Vec<String>>,
    /// The dialect of the Project (the default and, for now, the only one).
    #[schemars(with = "Option<String>")]
    pub dialect: Option<Dialect>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EnvParams {
    /// A Project environment (e.g. `dev`) linked to a datasource on this machine.
    pub environment: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareResult {
    pub database: String,
    pub version: String,
    pub warnings: Vec<String>,
    pub comparison: open_schema_core::compare::Comparison,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PlanResult {
    pub database: String,
    pub warnings: Vec<String>,
    pub plan: open_schema_core::plan::Plan,
    /// The whole script, for reading: only the user can run it, from the app or the CLI.
    pub script: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatsResult {
    pub database: String,
    /// `tables` (activity, size), `unused_indexes`, `statements` (top 20 by total time, when
    /// pg_stat_statements is installed).
    pub stats: Value,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DialectParams {
    #[schemars(with = "String")]
    pub dialect: Dialect,
}

/// Adds new objects written as PostgreSQL DDL: `CREATE TABLE` (with its constraints, indexes,
/// foreign keys and `COMMENT ON`), views, functions, triggers, types. Names already in the Project
/// are refused: change existing tables with the other operations or `SetTableSql`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "op")]
pub enum SqlOp {
    Sql { sql: String },
}

/// For the schema only: an `edit` operation is a model operation or a `Sql` one.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code, clippy::large_enum_variant)]
enum EditOp {
    Model(ModelOp),
    Sql(SqlOp),
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditParams {
    /// Applied in order as one all-or-nothing batch.
    #[schemars(with = "Vec<EditOp>")]
    pub ops: Vec<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiagramEditParams {
    /// Applied in order as one all-or-nothing batch. Diagram paths are `diagrams/<name>.yaml`;
    /// entity `ref`s are `schema.table`.
    pub ops: Vec<DiagramOp>,
}

// ---- results ----

#[derive(Debug, Serialize, JsonSchema)]
pub struct TableBrief {
    pub name: String,
    pub columns: usize,
    pub comment: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectBrief {
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DiagramBrief {
    pub path: String,
    pub name: String,
    pub tables: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Overview {
    pub project: String,
    pub total_tables: usize,
    pub tables: Vec<TableBrief>,
    pub next_cursor: Option<String>,
    pub objects: Vec<ObjectBrief>,
    pub diagrams: Vec<DiagramBrief>,
    pub errors: usize,
    pub warnings: usize,
    /// Changes the user still has to review.
    pub to_review: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Described {
    pub name: String,
    /// `table`, `view`, `function`, …
    pub kind: String,
    /// The object's Schema SQL text.
    pub sql: String,
    /// The table as structured data (tables only).
    pub table: Option<Table>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Description {
    pub items: Vec<Described>,
    pub missing: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Hit {
    /// `table`, `column` or an object kind.
    pub kind: String,
    pub name: String,
    pub detail: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchResult {
    pub hits: Vec<Hit>,
    pub total: usize,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Usages {
    pub usages: Vec<Usage>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Validation {
    pub issues: Vec<Issue>,
    pub total: usize,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Ddl {
    #[schemars(with = "String")]
    pub dialect: Dialect,
    pub sql: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Compatibility {
    #[schemars(with = "String")]
    pub dialect: Dialect,
    pub compatible: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReviewBrief {
    pub object: String,
    /// `added`, `modified` or `removed`.
    pub change: String,
    pub from: Option<String>,
    pub at: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReviewStatus {
    pub items: Vec<ReviewBrief>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    /// Tables and diagrams changed by the batch.
    pub changed: Vec<String>,
    /// Problems of the changed tables, and every error (they do not block the edit).
    pub issues: Vec<Issue>,
    /// Changes waiting for the user's review, this batch's included.
    pub to_review: usize,
    /// Files changed meanwhile by someone else and not overwritten (retry the batch).
    pub conflicts: Vec<String>,
}

impl Server {
    pub fn new(root: PathBuf) -> Self {
        let mut tool_router = Self::tool_router();
        // schemars marks integers with `format: uint`/`uint32`, which JSON Schema validators in
        // clients do not know and warn about on every start.
        for r in tool_router.map.values_mut() {
            let mut input = Value::Object((*r.attr.input_schema).clone());
            drop_int_formats(&mut input);
            r.attr.input_schema = Arc::new(input.as_object().cloned().unwrap_or_default());
            if let Some(out) = &r.attr.output_schema {
                let mut v = Value::Object((**out).clone());
                drop_int_formats(&mut v);
                r.attr.output_schema = Some(Arc::new(v.as_object().cloned().unwrap_or_default()));
            }
        }
        Self { root, write: Arc::new(Mutex::new(())), tool_router, prompt_router: Self::prompt_router() }
    }

    fn open(&self) -> Result<Session, String> {
        Ok(Session::new(Project::open(&self.root)?))
    }

    /// Tells the app, if it is open on the Project, which tables the agent is looking at.
    fn reading<'a>(&self, tables: impl IntoIterator<Item = &'a QName>) {
        reading::note(&self.root, tables, reading::now());
    }

    /// Connects to the datasource of an environment, only if it allows agents (`ai_access: true`).
    /// Credentials are read from the keyring, pgpass or environment and never returned.
    async fn datasource(&self, env: &str) -> Result<(Project, open_schema_db::flow::Conn, open_schema_db::flow::Compared), String> {
        let project = Project::open(&self.root)?;
        let vars = |k: &str| std::env::var(k).ok();
        let all = open_schema_core::datasource::Datasources::load(&open_schema_core::datasource::datasources_path(&vars).ok_or(open_schema_core::lang::pick("Cartella di configurazione dell'utente non trovata", "User configuration folder not found"))?)?;
        let target = open_schema_db::flow::by_env(&project, &all, env)?;
        if !target.ds.ai_access {
            return Err(open_schema_core::tr!("Il datasource dell'ambiente {env} non consente l'accesso agli agent (ai_access: false). Solo l'utente può abilitarlo.", "The datasource of the environment {env} does not allow access to agents (ai_access: false). Only the user can enable it."));
        }
        let keyring = open_schema_db::secret::OsKeyring;
        let secrets = open_schema_db::secret::Secrets { keyring: &keyring, pgpass: open_schema_db::secret::pgpass_path(&vars), env: &vars };
        let (conn, c) = open_schema_db::flow::run_compare(open_schema_drivers::driver(target.ds.dialect)?, &project, target, &secrets).await?;
        Ok((project, conn, c))
    }

    fn to_review(&self, s: &Session) -> Result<usize, String> {
        Ok(review::store::load(&self.root)?.map_or(0, |acc| review::items(&s.state(), &acc).len()))
    }

    /// Opens, applies with the client's mark, saves.
    fn write(&self, ops: Vec<Op>, client: Option<Implementation>) -> Result<EditResult, String> {
        let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = Session::with_review(Project::open(&self.root)?)?;
        let name = client.map(|c| c.title.unwrap_or(c.name)).unwrap_or_default();
        let patch = s.apply_marked(ops, &AiMark::now(&agent_origin(&name)))?;
        // All or nothing on disk too: a save skips files changed meanwhile and writes the rest.
        let changed = s.project.changed_on_disk();
        if !changed.is_empty() {
            return Err(open_schema_core::tr!("Modificati nel frattempo da altri: {}. Nessuna modifica scritta: riprova", "Changed by others in the meantime: {}. Nothing was written: try again", changed.join(", ")));
        }
        let report = s.save()?;
        let mut changed: Vec<String> = patch.tables.iter().map(|t| t.name.to_string()).chain(patch.removed_tables.iter().map(QName::to_string)).collect();
        changed.extend(patch.diagrams.keys().cloned().chain(patch.removed_diagrams.iter().cloned()));
        let touches = |i: &Issue| i.object.as_ref().is_some_and(|o| changed.iter().any(|c| o == c || o.starts_with(&format!("{c}."))));
        let issues = patch.issues.unwrap_or_default().into_iter().filter(|i| i.severity == Severity::Error || touches(i)).collect();
        Ok(EditResult { to_review: s.review().len(), changed, issues, conflicts: report.conflicts })
    }
}

fn drop_int_formats(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("format").and_then(Value::as_str).is_some_and(|f| f.starts_with("uint") || f.starts_with("int")) {
                m.remove("format");
            }
            m.values_mut().for_each(drop_int_formats);
        }
        Value::Array(a) => a.iter_mut().for_each(drop_int_formats),
        _ => {}
    }
}

/// `Sql` operations become the same operations an import would make (new objects only).
fn sql_ops(schema: &Schema, sql: &str) -> Result<Vec<Op>, String> {
    let (stmts, _) = parse_file(sql)?;
    let (parsed, issues) = assemble(vec![("sql".into(), stmts)]);
    if let Some(i) = issues.iter().find(|i| i.severity == Severity::Error) {
        return Err(i.message.clone());
    }
    if let Some(q) = parsed.tables.keys().find(|q| schema.tables.contains_key(*q)) {
        return Err(open_schema_core::tr!("{q} esiste già: cambiala con le altre operazioni o con SetTableSql", "{q} already exists: change it with the other operations or with SetTableSql"));
    }
    let p = plan(schema, sql, &BTreeMap::new(), None)?;
    if !p.skipped.is_empty() {
        return Err(open_schema_core::tr!("già presenti nel Progetto: {}", "already in the Project: {}", p.skipped.join(", ")));
    }
    Ok(p.ops)
}

fn edit_ops(schema: &Schema, ops: Vec<Value>) -> Result<Vec<Op>, String> {
    let mut out = vec![];
    for (i, v) in ops.into_iter().enumerate() {
        if v.get("op").and_then(Value::as_str) == Some("Sql") {
            let SqlOp::Sql { sql } = serde_json::from_value(v).map_err(|e| open_schema_core::tr!("operazione {i}: {e}", "operation {i}: {e}"))?;
            out.extend(sql_ops(schema, &sql).map_err(|e| open_schema_core::tr!("operazione {i}: {e}", "operation {i}: {e}"))?);
        } else {
            out.push(Op::Model(serde_json::from_value(v).map_err(|e| open_schema_core::tr!("operazione {i}: {e}", "operation {i}: {e}"))?));
        }
    }
    Ok(out)
}

fn change_name(c: Change) -> &'static str {
    match c {
        Change::Added => "added",
        Change::Modified => "modified",
        Change::Removed => "removed",
    }
}

#[tool_router]
impl Server {
    #[tool(description = "Summary of the Project: tables (paginated), other objects, diagrams, problem counts and Changes waiting for review.", annotations(read_only_hint = true))]
    pub async fn overview(&self, Parameters(p): Parameters<PageParams>) -> Result<Json<Overview>, String> {
        let s = self.open()?;
        let pr = &s.project;
        let tables = pr.schema.tables.values().map(|t| TableBrief { name: t.name.to_string(), columns: t.columns.len(), comment: t.comment.clone() }).collect();
        let (tables, total_tables, next_cursor) = page(tables, p.cursor.as_deref(), p.limit)?;
        let issues = s.issues();
        let count = |sev| issues.iter().filter(|i| i.severity == sev).count();
        Ok(Json(Overview {
            project: pr.config.name.clone(),
            total_tables,
            tables,
            next_cursor,
            objects: pr.schema.opaque.iter().filter(|o| stmt_rank(&o.sql) == 0).filter_map(|o| o.name.as_ref().map(|n| ObjectBrief { kind: o.kind.clone(), name: n.to_string() })).collect(),
            diagrams: pr.diagrams.iter().map(|(p, d)| DiagramBrief { path: p.clone(), name: d.name.clone(), tables: d.entities.len() }).collect(),
            errors: count(Severity::Error),
            warnings: count(Severity::Warning),
            to_review: self.to_review(&s)?,
        }))
    }

    #[tool(description = "Full definition of tables, views, functions and other objects: their Schema SQL text, and tables also as structured data.", annotations(read_only_hint = true))]
    pub async fn describe(&self, Parameters(p): Parameters<NamesParams>) -> Result<Json<Description>, String> {
        let s = self.open()?;
        let schema = &s.project.schema;
        let lang = schema.dialect.language()?;
        self.reading(p.names.iter().map(|n| qname(schema, n)).filter(|q| schema.tables.contains_key(q)).collect::<Vec<_>>().iter());
        let (mut items, mut missing) = (vec![], vec![]);
        for n in p.names {
            let q = qname(schema, &n);
            if let Some(t) = schema.tables.get(&q) {
                items.push(Described { name: q.to_string(), kind: "table".into(), sql: lang.write_table(t), table: Some(t.clone()) });
                continue;
            }
            let parts: Vec<_> = schema.opaque.iter().filter(|o| o.name.as_ref() == Some(&q)).collect();
            match parts.iter().find(|o| stmt_rank(&o.sql) == 0).or(parts.first()) {
                Some(main) => items.push(Described { name: q.to_string(), kind: main.kind.clone(), sql: parts.iter().map(|o| lang.write_opaque(o)).collect::<Vec<_>>().join("\n"), table: None }),
                None => missing.push(n),
            }
        }
        Ok(Json(Description { items, missing }))
    }

    #[tool(description = "Find tables, columns and objects by name or comment (case-insensitive).", annotations(read_only_hint = true))]
    pub async fn search(&self, Parameters(p): Parameters<SearchParams>) -> Result<Json<SearchResult>, String> {
        let s = self.open()?;
        let needle = p.query.to_lowercase();
        if needle.trim().is_empty() {
            return Err(open_schema_core::lang::pick("query vuota", "empty query").into());
        }
        let has = |x: &str| x.to_lowercase().contains(&needle);
        let mut hits = vec![];
        for t in s.project.schema.tables.values() {
            if has(&t.name.to_string()) || t.comment.as_deref().is_some_and(has) {
                hits.push(Hit { kind: "table".into(), name: t.name.to_string(), detail: t.comment.clone().unwrap_or_default() });
            }
            for c in t.columns.iter().filter(|c| has(&c.name) || c.comment.as_deref().is_some_and(has)) {
                hits.push(Hit { kind: "column".into(), name: format!("{}.{}", t.name, c.name), detail: c.data_type.clone() });
            }
        }
        for o in s.project.schema.opaque.iter().filter(|o| stmt_rank(&o.sql) == 0) {
            if let Some(n) = o.name.as_ref().filter(|n| has(&n.to_string())) {
                hits.push(Hit { kind: o.kind.clone(), name: n.to_string(), detail: String::new() });
            }
        }
        let (hits, total, next_cursor) = page(hits, p.cursor.as_deref(), p.limit)?;
        Ok(Json(SearchResult { hits, total, next_cursor }))
    }

    #[tool(description = "What uses a table or one of its columns: foreign keys, indexes, checks, triggers, views, functions, diagrams. `exact: false` = found by text only.", annotations(read_only_hint = true))]
    pub async fn usages(&self, Parameters(p): Parameters<UsagesParams>) -> Result<Json<Usages>, String> {
        let s = self.open()?;
        let q = qname(&s.project.schema, &p.table);
        if !s.project.schema.tables.contains_key(&q) {
            return Err(open_schema_core::tr!("Tabella {q} inesistente", "Table {q} does not exist"));
        }
        self.reading([&q]);
        Ok(Json(Usages { usages: usages(&s.project.schema, &s.project.diagrams, &q, p.column.as_deref()) }))
    }

    #[tool(description = "Problems of the Project (invalid files, lint rules), optionally for one table. Errors should be fixed; warnings are advice.", annotations(read_only_hint = true))]
    pub async fn validate(&self, Parameters(p): Parameters<ValidateParams>) -> Result<Json<Validation>, String> {
        let s = self.open()?;
        let mut issues = s.issues();
        if let Some(t) = p.table.as_deref() {
            let key = qname(&s.project.schema, t).to_string();
            issues.retain(|i| i.object.as_ref().is_some_and(|o| *o == key || o.starts_with(&format!("{key}."))));
        }
        let (issues, total, next_cursor) = page(issues, p.cursor.as_deref(), p.limit)?;
        Ok(Json(Validation { issues, total, next_cursor }))
    }

    #[tool(description = "DDL script: the whole schema in dependency order, or the Schema SQL of some tables.", annotations(read_only_hint = true))]
    pub async fn ddl(&self, Parameters(p): Parameters<DdlParams>) -> Result<Json<Ddl>, String> {
        let s = self.open()?;
        let dialect = crate::own_dialect(&s.project, p.dialect)?;
        let lang = dialect.language()?;
        let schema = &s.project.schema;
        let sql = match p.tables {
            None => {
                s.project.check_sql_files()?;
                open_schema_core::ddl::full_script(schema)?.join("\n\n") + "\n"
            }
            Some(names) => {
                let tables = names.iter().map(|n| schema.tables.get(&qname(schema, n)).ok_or_else(|| open_schema_core::tr!("Tabella {} inesistente", "Table {} does not exist", qname(schema, n)))).collect::<Result<Vec<_>, _>>()?;
                self.reading(tables.iter().map(|t| &t.name));
                tables.into_iter().map(|t| lang.write_table(t)).collect::<Vec<_>>().join("\n")
            }
        };
        Ok(Json(Ddl { dialect, sql }))
    }

    #[tool(description = "Whether the Project can be generated for a database dialect, with notes on what is approximated.", annotations(read_only_hint = true))]
    pub async fn compatibility(&self, Parameters(p): Parameters<DialectParams>) -> Result<Json<Compatibility>, String> {
        let dialect = crate::only_postgres(p.dialect)?;
        Ok(Json(Compatibility { dialect, compatible: true, notes: vec![] }))
    }

    #[tool(description = "Changes waiting for the user's review (made by agents or by editing files). Only the user can accept or reject them, in the app.", annotations(read_only_hint = true))]
    pub async fn review_status(&self) -> Result<Json<ReviewStatus>, String> {
        let s = self.open()?;
        let items = match review::store::load(&self.root)? {
            Some(acc) => review::items(&s.state(), &acc),
            None => vec![],
        };
        let items = items.into_iter().map(|i| ReviewBrief { object: review::describe(&i.target), change: change_name(i.change).into(), from: i.mark.as_ref().map(|m| m.from.clone()), at: i.mark.map(|m| m.at) }).collect();
        Ok(Json(ReviewStatus { items }))
    }

    #[tool(description = "Differences between the Project and the database of an environment (read-only): items changed in the Project (to apply), in the database (to sync) or on both sides (conflicts). Only for datasources the user opened to agents.", annotations(read_only_hint = true))]
    pub async fn compare(&self, Parameters(p): Parameters<EnvParams>) -> Result<Json<CompareResult>, String> {
        let (_, _, c) = self.datasource(&p.environment).await?;
        Ok(Json(CompareResult { database: c.database, version: c.version, warnings: c.warnings, comparison: c.cmp }))
    }

    #[tool(description = "Preview of the migration script that would bring the database of an environment to the Project (read-only, never executed: only the user applies it). Destructive steps are marked, with impact counts.", annotations(read_only_hint = true))]
    pub async fn plan(&self, Parameters(p): Parameters<EnvParams>) -> Result<Json<PlanResult>, String> {
        let (project, mut conn, c) = self.datasource(&p.environment).await?;
        let o = open_schema_core::plan::PlanOptions::default();
        let mut plan = open_schema_db::flow::build_plan(&mut conn, &project, &c, &crate::db::default_apply(&c.cmp), &o).await?;
        plan.excluded.extend(crate::db::left_out(&c.cmp));
        let script = open_schema_core::plan::script(&plan, &c.database, &o);
        Ok(Json(PlanResult { database: c.database, warnings: c.warnings, plan, script }))
    }

    #[tool(description = "Real usage statistics of an environment's database (read-only): table activity and size, indexes never used, heaviest statements (pg_stat_statements, if installed). Use it to back performance advice.", annotations(read_only_hint = true))]
    pub async fn stats(&self, Parameters(p): Parameters<EnvParams>) -> Result<Json<StatsResult>, String> {
        let (_, mut conn, c) = self.datasource(&p.environment).await?;
        let st = open_schema_db::flow::stats(&mut conn, &c.target.ds).await?;
        Ok(Json(StatsResult { database: c.database, stats: serde_json::to_value(st).map_err(|e| e.to_string())? }))
    }

    #[tool(description = "Change the model with one all-or-nothing batch of operations, the same as the app's: CreateTable, RenameTable, DropTable, AddColumn, AlterColumn, RenameColumn, DropColumn, MoveColumn, AddConstraint, DropConstraint, AddForeignKey, DropForeignKey, AddIndex, DropIndex, SetComment, SetAnnotations, SetTableSql (replace a table with new SQL text), AddObjects (views, functions…), plus `{\"op\":\"Sql\",\"sql\":\"CREATE TABLE …\"}` to add new objects written as PostgreSQL DDL (the easiest way to create tables). Renames keep `@prior` and update foreign keys, indexes and diagrams. Every change is marked for the user's review. Lint problems do not block the edit and are returned.", annotations(destructive_hint = true, idempotent_hint = false))]
    pub async fn edit(&self, Parameters(p): Parameters<EditParams>, ctx: RequestContext<RoleServer>) -> Result<Json<EditResult>, String> {
        let schema = Project::open(&self.root)?.schema;
        let ops = edit_ops(&schema, p.ops)?;
        self.write(ops, ctx.client_info()).map(Json)
    }

    #[tool(description = "Change diagrams with one all-or-nothing batch: CreateDiagram, AddEntities, MoveEntities, AutoLayout (arrange a whole diagram after adding entities), SetEntityColor, RemoveEntities, AddNote, UpdateNote, RemoveNote, AddArea, UpdateArea, RemoveArea, RenameDiagram, DeleteDiagram, SetShow, SetEntityColumns. Every change is marked for the user's review.", annotations(destructive_hint = true, idempotent_hint = false))]
    pub async fn diagram_edit(&self, Parameters(p): Parameters<DiagramEditParams>, ctx: RequestContext<RoleServer>) -> Result<Json<EditResult>, String> {
        self.write(p.ops.into_iter().map(Op::Diagram).collect(), ctx.client_info()).map(Json)
    }
}

#[prompt_router]
impl Server {
    #[prompt(name = "open-schema-guide", description = "How to work on an open-schema Project.")]
    pub async fn guide(&self) -> Vec<PromptMessage> {
        vec![PromptMessage::new_text(Role::User, GUIDE.to_string())]
    }

    #[prompt(name = "analyze", description = "Analyze the model to improve database performance (indexes, keys, types): report first, change only after the user agrees.")]
    pub async fn analyze(&self, Parameters(p): Parameters<AnalyzeParams>) -> Vec<PromptMessage> {
        let tables: Vec<String> = p.tables.as_deref().unwrap_or("").split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect();
        vec![PromptMessage::new_text(Role::User, crate::guide::analyze_prompt(&tables))]
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_prompts().build())
            .with_server_info(Implementation::new("open-schema", crate::VERSION))
            .with_instructions(GUIDE)
    }
}

/// Serves the Project at `root` on stdin/stdout until the client closes the connection.
pub fn serve_stdio(root: PathBuf) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let service = Server::new(root).serve(rmcp::transport::stdio()).await.map_err(|e| e.to_string())?;
        service.waiting().await.map_err(|e| e.to_string())?;
        Ok(())
    })
}
