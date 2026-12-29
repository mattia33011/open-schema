//! DbSchema `.dbs` models (XML) to a Project (SPEC §3.5).
//!
//! Every object becomes SQL text that the normal reader must accept as exactly that object; the
//! Project is then opened and saved, so what lands on disk is the canonical form. Anything that has
//! no place in a Postgres Project is listed in the report instead of being silently dropped.

use super::{Level, ReportItem};
use crate::model::QName;
use crate::project::diagram::{Area, Color, Diagram, Entity, Note};
use crate::project::layout::encode;
use crate::sql::pg::{literal, quote_ident, quote_qname};
use crate::sql::read::{parse_file, Item};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Schemas that belong to Postgres itself: never imported.
const SYSTEM_SCHEMAS: [&str; 3] = ["pg_catalog", "information_schema", "pg_toast"];

/// What a `.dbs` turns into, before it is written to a folder.
#[derive(Debug, Default)]
pub struct DbsModel {
    pub name: String,
    /// Project-relative path → content: Schema SQL chunks (canonicalized when the Project saves),
    /// Diagram YAML and diagram scripts.
    pub files: BTreeMap<String, String>,
    pub report: Vec<ReportItem>,
    extensions: BTreeSet<String>,
}

impl DbsModel {
    fn note(&mut self, level: Level, object: impl Into<String>, message: impl Into<String>) {
        self.report.push(ReportItem { level, object: object.into(), message: message.into() });
    }

    fn add(&mut self, path: String, chunk: String) {
        let e = self.files.entry(path).or_default();
        if !e.is_empty() {
            e.push_str("\n\n");
        }
        e.push_str(&chunk);
    }
}

fn attr<'a>(n: Node<'a, '_>, name: &str) -> &'a str {
    n.attribute(name).unwrap_or("")
}

fn child_text(n: Node, tag: &str) -> Option<String> {
    n.children().find(|c| c.has_tag_name(tag)).map(|c| c.text().unwrap_or("").to_string())
}

fn children<'a, 'i>(n: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.has_tag_name(tag))
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `catalog.schema` (FK targets, entities) → `schema`.
fn last_segment(s: &str) -> &str {
    s.rsplit('.').next().unwrap_or(s)
}

fn color(raw: &str) -> Option<Color> {
    let hex = raw.trim_start_matches('#').to_ascii_lowercase();
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| Color(format!("#{hex}")))
}

/// Column type with the length and scale DbSchema stores separately. Lengths on types that take
/// none (`bigint` 64, `date` 0) are DbSchema's display sizes and are dropped.
fn column_type(c: Node) -> String {
    let ty = attr(c, "type");
    let schema = attr(c, "type_schema");
    let (base, array) = match ty.find('[') {
        Some(i) => (&ty[..i], &ty[i..]),
        None => (ty, ""),
    };
    let len = attr(c, "length").parse::<u32>().ok().filter(|&n| n > 0);
    let scale = attr(c, "decimal").parse::<u32>().ok();
    let lower = base.to_ascii_lowercase();
    let sized = match (lower.as_str(), len, scale) {
        ("numeric" | "decimal", Some(p), Some(s)) => format!("{lower}({p},{s})"),
        ("numeric" | "decimal", Some(p), None) => format!("{lower}({p})"),
        ("varchar" | "char" | "bpchar" | "bit" | "varbit" | "character" | "character varying", Some(n), _) => format!("{lower}({n})"),
        _ if schema.is_empty() || schema == "pg_catalog" => base.to_string(),
        _ => format!("{}.{}", quote_ident(schema), quote_ident(base)),
    };
    format!("{sized}{array}")
}

/// Text of a CHECK as DbSchema stores it: sometimes without its outer parentheses
/// (`a IS NULL) OR (b > 0`), so it is wrapped twice.
fn check_expr(s: &str) -> String {
    format!("(({}))", s.trim())
}

fn fk_action(a: &str) -> Option<&'static str> {
    match a {
        "cascade" => Some("CASCADE"),
        "restrict" => Some("RESTRICT"),
        "setNull" => Some("SET NULL"),
        "setDefault" => Some("SET DEFAULT"),
        _ => None,
    }
}

/// One table as SQL, plus what had to be left out.
/// `names`: index and constraint names already used in the schema (one namespace in Postgres).
fn table_sql(m: &mut DbsModel, schema: &str, t: Node, names: &mut BTreeMap<String, String>) -> String {
    let q = QName::new(schema, attr(t, "name"));
    let qn = quote_qname(&q);
    let mut head = vec![];
    if let Some(p) = t.attribute("prior").filter(|p| !p.is_empty()) {
        head.push(format!("-- @prior {p}"));
    }
    let mut owner = None;
    if let Some(pre) = child_text(t, "pre_script") {
        let flat = squash(&pre);
        let flat = flat.trim_end_matches(';');
        match flat.get(..9) {
            Some(p) if p.eq_ignore_ascii_case("set role ") && !flat.contains(';') => owner = Some(flat[9..].trim().trim_matches('"').to_string()),
            _ if !pre.trim().contains('\n') => head.push(format!("-- @pre-script {flat}")),
            _ => m.note(Level::Lost, q.to_string(), crate::lang::pick("pre-script su più righe non importato", "multi-line pre-script not imported")),
        }
    }

    // Columns marked `functional` are index expressions, not columns.
    let functional: BTreeSet<&str> = children(t, "column").filter(|c| attr(*c, "spec") == "functional").map(|c| attr(c, "name")).collect();
    let mut lines = vec![];
    let mut comments = vec![];
    if let Some(c) = child_text(t, "comment") {
        comments.push(format!("COMMENT ON TABLE {qn} IS {};", literal(&c)));
    }
    for c in children(t, "column").filter(|c| attr(*c, "spec") != "functional") {
        let name = attr(c, "name");
        let mut col = String::new();
        if let Some(p) = c.attribute("prior").filter(|p| !p.is_empty()) {
            col.push_str(&format!("  -- @prior {p}\n"));
        }
        if let Some(todo) = c.attribute("todo").filter(|p| !p.is_empty()) {
            col.push_str(&format!("  -- @flag {}\n", todo.to_ascii_lowercase()));
        }
        col.push_str(&format!("  {} {}", quote_ident(name), column_type(c)));
        for o in children(c, "column_options") {
            let o = squash(o.text().unwrap_or(""));
            match o.strip_prefix("COLLATE ") {
                Some(coll) => col.push_str(&format!(" COLLATE {}", quote_ident(coll.trim_matches('"')))),
                None if o.is_empty() => {}
                None => m.note(Level::Lost, format!("{q}.{name}"), crate::tr!("opzione di colonna non importata: {o}", "column option not imported: {o}")),
            }
        }
        if let Some(id) = child_text(c, "identity") {
            col.push_str(&format!(" {}", squash(&id)));
        }
        if let Some(d) = child_text(c, "defo").filter(|d| !d.trim().is_empty()) {
            col.push_str(&format!(" DEFAULT {}", d.trim()));
        }
        if attr(c, "mandatory") == "y" {
            col.push_str(" NOT NULL");
        }
        lines.push(col);
        // Virtual columns describe a JSON document's fields: kept as text in the column comment.
        let fields: Vec<String> = children(c, "column").filter(|v| attr(*v, "virtual") == "y").map(|v| format!("{} {}", attr(v, "name"), attr(v, "type").trim_start_matches('_'))).collect();
        let mut comment = child_text(c, "comment").unwrap_or_default();
        if !fields.is_empty() {
            if !comment.is_empty() {
                comment.push_str("\n\n");
            }
            comment.push_str(&crate::tr!("Campi JSON: {}", "JSON fields: {}", fields.join(", ")));
        }
        if !comment.is_empty() {
            comments.push(format!("COMMENT ON COLUMN {qn}.{} IS {};", quote_ident(name), literal(&comment)));
        }
    }

    let mut after = vec![];
    let index_cols = |i: Node| -> String {
        children(i, "column")
            .map(|c| {
                let n = attr(c, "name");
                let base = if functional.contains(n) { format!("({n})") } else { quote_ident(n) };
                format!("{base}{}", attr(c, "options").split_whitespace().map(|o| format!(" {o}")).collect::<String>())
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    for i in children(t, "index") {
        // DbSchema can hold the same index several times; Postgres cannot.
        let signature = format!("{} {} {}", attr(i, "unique"), index_cols(i), squash(attr(i, "options")));
        if let Some(prev) = names.get(attr(i, "name")) {
            let msg = if *prev == signature { crate::lang::pick("indice duplicato nel modello, tenuto una volta", "index duplicated in the model, kept once") } else { crate::lang::pick("nome di indice già usato nello schema, indice non importato", "index name already used in the schema, index not imported") };
            m.note(if *prev == signature { Level::Info } else { Level::Lost }, format!("{q} {}", attr(i, "name")), msg);
            continue;
        }
        names.insert(attr(i, "name").to_string(), signature);
        let name = quote_ident(attr(i, "name"));
        let spec = squash(attr(i, "spec"));
        let options = squash(attr(i, "options"));
        let cols = index_cols(i);
        match attr(i, "unique") {
            "PRIMARY_KEY" => lines.push(format!("  CONSTRAINT {name} PRIMARY KEY ({cols})")),
            "UNIQUE_KEY" => {
                let nnd = if spec.contains("NULLS NOT DISTINCT") { " NULLS NOT DISTINCT" } else { "" };
                lines.push(format!("  CONSTRAINT {name} UNIQUE{nnd} ({cols})"));
            }
            kind @ ("UNIQUE_INDEX" | "NORMAL") => {
                let unique = if kind == "UNIQUE_INDEX" { "UNIQUE " } else { "" };
                let method = spec.strip_prefix("USING ").map(|m| m.split_whitespace().next().unwrap_or("btree")).filter(|m| *m != "btree");
                let using = method.map(|m| format!(" USING {m}")).unwrap_or_default();
                let tail = if options.is_empty() { String::new() } else { format!(" {options}") };
                after.push(format!("CREATE {unique}INDEX {name} ON {qn}{using} ({cols}){tail};"));
            }
            other => m.note(Level::Lost, format!("{q} {}", attr(i, "name")), crate::tr!("indice {other} non convertibile in Postgres", "index {other} cannot be converted to Postgres")),
        }
    }
    for c in children(t, "constraint") {
        let name = quote_ident(attr(c, "name"));
        let body = child_text(c, "string").unwrap_or_default();
        let options = squash(attr(c, "options"));
        match attr(c, "type") {
            // NOT VALID exists only on ALTER TABLE.
            "CHECK" if options.is_empty() => lines.push(format!("  CONSTRAINT {name} CHECK {}", check_expr(&body))),
            "CHECK" => after.push(format!("ALTER TABLE {qn} ADD CONSTRAINT {name} CHECK {} {options};", check_expr(&body))),
            ty if ty.starts_with("EXCLUDE") => {
                let method = squash(ty.trim_start_matches("EXCLUDE")).to_ascii_lowercase().trim_start_matches("using ").to_string();
                if method == "gist" {
                    // GiST on scalar columns (the usual `id WITH =`) needs btree_gist.
                    m.extensions.insert("btree_gist".into());
                }
                after.push(format!("ALTER TABLE {qn} ADD CONSTRAINT {name} EXCLUDE USING {method} ({}) {options};", body.trim()));
            }
            other => m.note(Level::Lost, format!("{q} {}", attr(c, "name")), crate::tr!("vincolo {other} non importato", "constraint {other} not imported")),
        }
    }
    let mut fk_names = BTreeSet::new();
    for fk in children(t, "fk") {
        if !fk_names.insert(attr(fk, "name")) {
            m.note(Level::Info, format!("{q} {}", attr(fk, "name")), crate::lang::pick("FK duplicata nel modello, tenuta una volta", "FK duplicated in the model, kept once"));
            continue;
        }
        let target = QName::new(last_segment(attr(fk, "to_schema")), attr(fk, "to_table"));
        let cols: Vec<String> = children(fk, "fk_column").map(|c| quote_ident(attr(c, "name"))).collect();
        let refs: Vec<String> = children(fk, "fk_column").map(|c| quote_ident(attr(c, "pk"))).collect();
        let mut s = format!("ALTER TABLE {qn} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})", quote_ident(attr(fk, "name")), cols.join(", "), quote_qname(&target), refs.join(", "));
        if let Some(a) = fk_action(attr(fk, "delete_action")) {
            s.push_str(&format!(" ON DELETE {a}"));
        }
        if let Some(a) = fk_action(attr(fk, "update_action")) {
            s.push_str(&format!(" ON UPDATE {a}"));
        }
        after.push(format!("{s};"));
    }
    if let Some(o) = owner {
        after.push(format!("ALTER TABLE {qn} OWNER TO {};", quote_ident(&o)));
    }

    let mut sql = head.join("\n");
    if !sql.is_empty() {
        sql.push('\n');
    }
    sql.push_str(&format!("CREATE TABLE {qn} (\n{}\n);", lines.join(",\n")));
    for s in after.into_iter().chain(comments) {
        sql.push_str("\n\n");
        sql.push_str(&s);
    }
    sql
}

/// Checks that a chunk reads back as statements of the expected kinds only, so text taken from
/// the `.dbs` can never smuggle in other statements.
fn accepts(chunk: &str, ok: impl Fn(&Item) -> bool) -> Result<(), String> {
    let (stmts, _) = parse_file(chunk)?;
    if stmts.is_empty() {
        return Err(crate::lang::pick("vuoto", "empty").into());
    }
    match stmts.iter().find(|s| !ok(&s.item)) {
        Some(s) => Err(crate::tr!("istruzione inattesa: {}", "unexpected statement: {}", s.sql.lines().next().unwrap_or(""))),
        None => Ok(()),
    }
}

/// Every statement of a table chunk is CREATE TABLE, ALTER TABLE, CREATE INDEX or COMMENT ON that
/// very table (comments are checked by the reader's items).
fn only_on_table(chunk: &str, q: &QName) -> Result<(), String> {
    use pg_query::NodeEnum;
    let parsed = pg_query::parse(chunk, 0).map_err(|e| e.to_string())?;
    for s in &parsed.protobuf.stmts {
        let rel = match s.stmt.as_ref().and_then(|n| n.node.as_ref()) {
            Some(NodeEnum::CreateStmt(c)) => c.relation.as_ref(),
            Some(NodeEnum::AlterTableStmt(a)) => a.relation.as_ref(),
            Some(NodeEnum::IndexStmt(i)) => i.relation.as_ref(),
            Some(NodeEnum::CommentStmt(_)) => continue,
            _ => return Err(crate::lang::pick("istruzione inattesa", "unexpected statement").into()),
        };
        if rel.map(crate::sql::pg::qname).as_ref() != Some(q) {
            return Err(crate::lang::pick("istruzione su un'altra tabella", "statement on another table").into());
        }
    }
    Ok(())
}

fn opaque_kind(item: &Item, kind: &str) -> bool {
    matches!(item, Item::Opaque { kind: k, .. } if k == kind)
}

/// `${name}`-style placeholders in DbSchema scripts.
fn fill(script: &str, q: &QName) -> String {
    let full = quote_qname(q);
    script.replace("${nameWithSchemaName}", &full).replace("${name}", &full).replace("${view}", &full).replace("${schemaName}", &quote_ident(&q.schema))
}

/// Functions that live in a C library shipped by an extension (`$libdir/pg_trgm`): they come with
/// `CREATE EXTENSION`, so the extension is created instead.
fn extension_of(function: &str) -> Option<String> {
    let at = function.find("$libdir/")? + "$libdir/".len();
    let name: String = function[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    (!name.is_empty()).then_some(name)
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "diagramma".into() } else { out }
}

fn unique(taken: &mut BTreeSet<String>, path: String, ext: &str) -> String {
    let stem = path.trim_end_matches(ext).to_string();
    let mut candidate = path;
    let mut n = 2;
    while !taken.insert(candidate.to_lowercase()) {
        candidate = format!("{stem}-{n}{ext}");
        n += 1;
    }
    candidate
}

fn entity(e: Node) -> Option<Entity> {
    let table = format!("{}.{}", last_segment(attr(e, "schema")), attr(e, "name"));
    let columns: Vec<String> = children(e, "column").map(|c| attr(c, "name").to_string()).collect();
    Some(Entity { ai: None, table, x: attr(e, "x").parse().ok()?, y: attr(e, "y").parse().ok()?, color: color(attr(e, "color")), columns: (!columns.is_empty()).then_some(columns) })
}

/// A `<diagram>` (inside a `<diagram_group>`) or a `<layout>` (older files, no group).
fn diagram(m: &mut DbsModel, taken: &mut BTreeSet<String>, folder: Option<&str>, d: Node) {
    let name = attr(d, "name");
    let mut out = Diagram::new(name);
    for e in children(d, "entity") {
        match entity(e) {
            Some(en) => out.entities.push(en),
            None => m.note(Level::Lost, format!("{name}: {}", attr(e, "name")), crate::lang::pick("entity senza posizione", "entity without a position")),
        }
        for c in children(e, "callout") {
            match child_text(c, "comment").filter(|t| !t.trim().is_empty()) {
                Some(text) => out.notes.push(Note { ai: None,
                    text,
                    x: attr(c, "x").parse().unwrap_or(0),
                    y: attr(c, "y").parse().unwrap_or(0),
                    color: None,
                    attach: Some(format!("{}.{}", last_segment(attr(e, "schema")), attr(e, "name"))),
                }),
                None => m.note(Level::Info, format!("{name}: {}", attr(e, "name")), crate::lang::pick("callout senza testo non importato", "callout without text not imported")),
            }
        }
    }
    for g in children(d, "group") {
        out.areas.push(Area { ai: None,
            name: attr(g, "name").to_string(),
            color: color(attr(g, "color")),
            tables: children(g, "entity").map(|e| format!("{}.{}", last_segment(attr(e, "schema")), attr(e, "name"))).collect(),
        });
    }
    for s in children(d, "shape") {
        if let Some(text) = child_text(s, "comment").filter(|t| !t.trim().is_empty()) {
            out.notes.push(Note { ai: None, text, x: attr(s, "x").parse().unwrap_or(0), y: attr(s, "y").parse().unwrap_or(0), color: color(attr(s, "color")), attach: None });
        }
    }
    if let Some(text) = child_text(d, "comment").filter(|t| !t.trim().is_empty()) {
        out.notes.push(Note { ai: None, text, x: 0, y: 0, color: None, attach: None });
    }
    let dir = folder.map(|f| format!("diagrams/{}/", slug(f))).unwrap_or_else(|| "diagrams/".into());
    let path = unique(taken, format!("{dir}{}.yaml", slug(name)), ".yaml");
    let mut script_names = BTreeSet::new();
    for s in children(d, "script") {
        let text = child_text(s, "string").unwrap_or_default();
        let base = format!("{}.scripts/{}.sql", path.trim_end_matches(".yaml"), encode(attr(s, "name")));
        let file = unique(&mut script_names, base, ".sql");
        m.files.insert(file, text);
    }
    m.files.insert(path, out.to_yaml());
}

/// Reads a `.dbs` file's text.
pub fn read_dbs(xml: &str) -> Result<DbsModel, String> {
    // roxmltree refuses DTDs by default, so no entity expansion (XXE, billion laughs).
    let doc = Document::parse(xml).map_err(|e| crate::tr!(".dbs non leggibile: {e}", ".dbs not readable: {e}"))?;
    let root = doc.root_element();
    if !root.has_tag_name("project") {
        return Err(crate::lang::pick(".dbs non valido: manca <project>", "invalid .dbs: <project> is missing").into());
    }
    let db = attr(root, "database");
    if !db.eq_ignore_ascii_case("postgresql") {
        return Err(crate::tr!("Modello {db} non supportato: si importano solo modelli PostgreSQL", "Model {db} not supported: only PostgreSQL models can be imported"));
    }
    let mut m = DbsModel { name: attr(root, "name").to_string(), ..Default::default() };
    let catalogs: BTreeSet<&str> = children(root, "schema").filter_map(|s| s.attribute("catalogname")).collect();
    if catalogs.len() > 1 {
        m.note(Level::Warning, "", crate::tr!("{} database nel modello: il Progetto li unisce in uno solo", "{} databases in the model: the Project merges them into one", catalogs.len()));
    }

    // Extensions first: objects they create (their functions, `pg_stat_statements` views) are not
    // imported, since `CREATE EXTENSION` brings them.
    let user_schemas = || children(root, "schema").filter(|s| !SYSTEM_SCHEMAS.contains(&attr(*s, "name")));
    for f in user_schemas().flat_map(|s| children(s, "function").chain(children(s, "procedure"))) {
        if let Some(ext) = child_text(f, "string").as_deref().and_then(extension_of) {
            m.extensions.insert(ext);
        }
    }
    let from_extension = |name: &str| m.extensions.iter().find(|e| name.starts_with(e.as_str())).cloned();
    let mut provided: Vec<(String, String)> = vec![];
    for s in user_schemas() {
        for o in children(s, "table").chain(children(s, "view")) {
            if let Some(e) = from_extension(attr(o, "name")) {
                provided.push((format!("{}.{}", attr(s, "name"), attr(o, "name")), e));
            }
        }
    }
    let provided_names: BTreeSet<String> = provided.iter().map(|(n, _)| n.clone()).collect();
    for (name, ext) in provided {
        m.note(Level::Info, name, crate::tr!("creato dall'estensione {ext}, non importato", "created by the extension {ext}, not imported"));
    }

    for s in children(root, "schema") {
        let sname = attr(s, "name");
        if SYSTEM_SCHEMAS.contains(&sname) {
            m.note(Level::Info, sname, crate::lang::pick("schema di sistema escluso", "system schema left out"));
            continue;
        }
        let dir = format!("schema/{}", encode(sname));
        let mut schema_sql = vec![];
        if sname != "public" {
            schema_sql.push(format!("CREATE SCHEMA {};", quote_ident(sname)));
        }
        if let Some(c) = child_text(s, "comment") {
            schema_sql.push(format!("COMMENT ON SCHEMA {} IS {};", quote_ident(sname), literal(&c)));
        }
        for q in children(s, "sequence") {
            schema_sql.push(format!("CREATE SEQUENCE {} {};", quote_qname(&QName::new(sname, attr(q, "name"))), squash(attr(q, "options"))));
        }
        let chunk = schema_sql.join("\n\n");
        if !chunk.is_empty() {
            match accepts(&chunk, |i| matches!(i, Item::Opaque { kind, .. } if kind == "schema" || kind == "sequence")) {
                Ok(()) => m.add(format!("{dir}/_schema.sql"), chunk),
                Err(e) => m.note(Level::Lost, sname, crate::tr!("schema o sequenze non importati: {e}", "schema or sequences not imported: {e}")),
            }
        }

        let tables: BTreeSet<&str> = children(s, "table").map(|t| attr(t, "name")).collect();
        let mut index_names = BTreeMap::new();
        for t in children(s, "table").filter(|t| !provided_names.contains(&format!("{sname}.{}", attr(*t, "name")))) {
            let q = QName::new(sname, attr(t, "name"));
            let chunk = table_sql(&mut m, sname, t, &mut index_names);
            let ok = |i: &Item| match i {
                Item::Table(t) => t.name == q,
                Item::Constraint { table, .. } | Item::ForeignKey { table, .. } | Item::Index { table, .. } | Item::TableComment { table, .. } | Item::ColumnComment { table, .. } | Item::Owner { table, .. } => *table == q,
                // Unmodeled parts (EXCLUDE, NOT VALID…): the statement kind is checked below.
                Item::Opaque { kind, name } => matches!(kind.as_str(), "table" | "table-part" | "other") && name.as_ref().is_none_or(|n| *n == q),
                Item::Column { .. } | Item::Several { .. } => false,
            };
            let ok_chunk = accepts(&chunk, ok).and_then(|()| only_on_table(&chunk, &q));
            match ok_chunk {
                Ok(()) => m.add(format!("{dir}/{}.sql", encode(&q.name)), chunk),
                Err(e) => m.note(Level::Lost, q.to_string(), crate::tr!("tabella non importata: {e}\n{chunk}", "table not imported: {e}\n{chunk}")),
            }
        }

        let opaque = |m: &mut DbsModel, kind: &str, folder: &str, name: &str, text: String| {
            let q = QName::new(sname, name);
            let chunk = format!("{};", fill(&text, &q).trim().trim_end_matches(';'));
            match accepts(&chunk, |i| opaque_kind(i, kind)) {
                Ok(()) => m.add(format!("{dir}/{folder}/{}.sql", encode(name)), chunk),
                Err(e) => m.note(Level::Lost, q.to_string(), crate::tr!("{kind} non importato: {e}", "{kind} not imported: {e}")),
            }
        };
        for v in children(s, "view").filter(|v| !provided_names.contains(&format!("{sname}.{}", attr(*v, "name")))) {
            opaque(&mut m, "view", "views", attr(v, "name"), child_text(v, "view_script").unwrap_or_default());
        }
        for f in children(s, "function").chain(children(s, "procedure")) {
            let text = child_text(f, "string").unwrap_or_default();
            if extension_of(&text).is_some() {
                continue;
            }
            opaque(&mut m, "function", "functions", attr(f, "name"), text);
        }
        for u in children(s, "udt") {
            if let Some(ext) = u.attribute("udt_extension").filter(|e| !e.is_empty()) {
                m.extensions.insert(ext.to_string());
            }
            match child_text(u, "udt_script") {
                Some(text) => opaque(&mut m, "type", "types", attr(u, "name"), text),
                None => m.note(Level::Info, format!("{sname}.{}", attr(u, "name")), crate::lang::pick("tipo senza script non importato", "type without a script not imported")),
            }
        }
        for tr in children(s, "trigger") {
            let table = attr(tr, "table");
            let q = QName::new(sname, table);
            let chunk = format!("{};", child_text(tr, "string").unwrap_or_default().trim().trim_end_matches(';'));
            match accepts(&chunk, |i| opaque_kind(i, "trigger")) {
                Ok(()) if tables.contains(table) => m.add(format!("{dir}/{}.sql", encode(table)), chunk),
                Ok(()) => m.add(format!("{dir}/objects/trigger/{}.sql", encode(attr(tr, "name"))), chunk),
                Err(e) => m.note(Level::Lost, format!("{q} {}", attr(tr, "name")), crate::tr!("trigger non importato: {e}", "trigger not imported: {e}")),
            }
        }
        for r in children(s, "rule") {
            m.note(Level::Lost, format!("{sname}.{}", attr(r, "name")), crate::lang::pick("rule non importata", "rule not imported"));
        }
    }
    if !m.extensions.is_empty() {
        let sql = m.extensions.iter().map(|e| format!("CREATE EXTENSION IF NOT EXISTS {};", quote_ident(e))).collect::<Vec<_>>().join("\n\n");
        m.add("schema/_extensions.sql".into(), sql);
    }

    let mut taken = BTreeSet::new();
    for g in children(root, "diagram_group") {
        for d in children(g, "diagram") {
            diagram(&mut m, &mut taken, Some(attr(g, "name")), d);
        }
    }
    for l in children(root, "layout") {
        diagram(&mut m, &mut taken, None, l);
    }
    if let Some(c) = child_text(root, "comment").filter(|c| !c.trim().is_empty()) {
        m.note(Level::Info, "", crate::tr!("commento del modello non importato: {}", "model comment not imported: {}", c.trim()));
    }
    Ok(m)
}

/// Result of importing into a folder.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DbsImport {
    pub report: Vec<ReportItem>,
    /// Problems the new Project has on opening (none expected; listed for the report).
    pub issues: Vec<crate::model::Issue>,
}

/// Creates a new Project in `root` from a `.dbs`. The folder must be empty (hidden entries aside).
pub fn import_dbs(xml: &str, root: &std::path::Path) -> Result<DbsImport, String> {
    let m = read_dbs(xml)?;
    // Opening and saving a folder rewrites what is in it: only an empty one (hidden entries such
    // as .git aside) is safe.
    if let Ok(entries) = std::fs::read_dir(root)
        && let Some(e) = entries.filter_map(Result::ok).find(|e| !e.file_name().to_string_lossy().starts_with('.'))
    {
        return Err(crate::tr!("La cartella non è vuota ({}): scegli una cartella vuota", "The folder is not empty ({}): choose an empty folder", e.file_name().to_string_lossy()));
    }
    crate::project::Project::create(root, if m.name.is_empty() { "progetto" } else { &m.name })?;
    for (path, content) in &m.files {
        let p = root.join(path);
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, content).map_err(|e| format!("{path}: {e}"))?;
    }
    // Opening reads the chunks; saving moves every object to its canonical file.
    let mut project = crate::project::Project::open(root)?;
    project.save()?;
    let project = crate::project::Project::open(root)?;
    Ok(DbsImport { report: m.report, issues: project.issues })
}
