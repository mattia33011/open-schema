//! Schema SQL file → statements with their Annotations (SPEC §2.2, §2.3).
//!
//! Anything the model does not cover is kept as an [`Opaque`] statement with its verbatim text, so
//! reading never loses SQL.

use super::pg::{deparse_expr, deparse_type, qname, quote_ident, strings};
use crate::model::*;
use pg_query::protobuf::{self, AlterTableType, ConstrType, Node, ObjectType, Token};
use pg_query::{DeparseOptions, NodeEnum};

/// One top-level statement of a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub item: Item,
    /// Verbatim statement text without the trailing `;`, used when the item cannot be attached.
    pub sql: String,
    /// Annotations written above the statement.
    pub annotations: Vec<Annotation>,
    /// 1-based line of the statement start.
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColumnChange {
    /// New column with any column-level PK/UNIQUE/CHECK/FK it declared.
    Add { column: Box<Column>, constraints: Vec<Constraint>, foreign_keys: Vec<ForeignKey> },
    Drop(String),
    SetDefault(String, Option<String>),
    SetNotNull(String, bool),
    /// `ADD NOT NULL`, with its name.
    NotNull(String, Option<String>),
    NotNullNotValid(String, Option<String>),
    SetType(String, String),
    SetIdentity(String, Identity),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Table(Table),
    /// `implicit`: the source gave no name, so a clash may be resolved with a suffix; what the name is made of.
    Constraint { table: QName, constraint: Constraint, implicit: Option<Implicit> },
    ForeignKey { table: QName, fk: ForeignKey, implicit: Option<Implicit> },
    /// `implicit`: as above.
    Index { table: QName, index: Index, implicit: bool },
    TableComment { table: QName, comment: Option<String> },
    ColumnComment { table: QName, column: String, comment: Option<String> },
    Owner { table: QName, owner: String },
    /// `ALTER TABLE … ALTER/ADD/DROP COLUMN`, folded into the table definition.
    Column { table: QName, change: ColumnChange },
    /// `ALTER TABLE` with more than one command: each on its own, with its text.
    Several { table: QName, items: Vec<(Item, String)> },
    Opaque { kind: String, name: Option<QName> },
}

/// The parts of a name PostgreSQL gives: `table_columns_label`.
#[derive(Clone, Debug, PartialEq)]
pub struct Implicit {
    pub columns: String,
    pub label: &'static str,
}

/// The kind of a comment before its object is known.
pub(super) const OBJECT_COMMENT: &str = "comment";
/// The role that owns a sequence or a view: of the one with that name, if the Project has it.
pub(super) const ROLE_PART: &str = "role-part";

/// Parses a whole file. `Err` means the file is not valid SQL (`invalid-file`).
pub fn parse_file(text: &str) -> Result<(Vec<Stmt>, Vec<Issue>), String> {
    let text = crate::project::without_mark(text);
    // pg_query's scanner aborts the process on empty input (null slice): never call it with one.
    if text.trim().is_empty() {
        return Ok((vec![], vec![]));
    }
    let parsed = pg_query::parse(text, 0).map_err(|e| e.to_string())?;
    check_tree(&serde_json::to_value(&parsed.protobuf).map_err(|e| e.to_string())?, false)?;
    let tokens = pg_query::scan_tokens(text).map_err(|e| e.to_string())?;
    let mut issues = vec![];

    // Real statement spans: from the first non-comment token, so leading comments are not included.
    let is_comment = |t: &protobuf::ScanToken| t.token == Token::SqlComment as i32 || t.token == Token::CComment as i32;
    let spans: Vec<(usize, usize)> = parsed
        .protobuf
        .stmts
        .iter()
        .map(|s| {
            let loc = s.stmt_location.max(0) as usize;
            let end = if s.stmt_len == 0 { text.len() } else { loc + s.stmt_len as usize };
            let start = tokens.iter().filter(|t| !is_comment(t)).map(|t| t.start as usize).find(|&p| p >= loc).unwrap_or(loc);
            (start, end.min(text.len()))
        })
        .collect();

    // Annotation comments, routed to a statement (leading) or to an element inside it.
    let mut leading: Vec<Vec<Annotation>> = vec![vec![]; spans.len()];
    let mut inner: Vec<Vec<(usize, Annotation)>> = vec![vec![]; spans.len()];
    for t in tokens.iter().filter(|t| t.token == Token::SqlComment as i32) {
        let raw = &text[t.start as usize..t.end as usize];
        let body = raw.trim_start_matches('-').trim();
        if !body.starts_with('@') {
            continue; // plain comments are not kept (SPEC §2.2)
        }
        let ann = Annotation::new(body);
        let (start, end) = (t.start as usize, t.end as usize);
        if ann.key().is_none() {
            issues.push(issue(Severity::Warning, "bad-annotation", crate::tr!("Annotazione malformata: {raw}", "Malformed annotation: {raw}"), line_of(text, start)));
        }
        if let Some(i) = spans.iter().position(|&(s, e)| s <= start && start < e) {
            inner[i].push((end, ann));
        } else if let Some(i) = spans.iter().position(|&(s, _)| s > start) {
            leading[i].push(ann);
        } else if let Some(last) = leading.last_mut() {
            issues.push(issue(Severity::Warning, "bad-annotation", crate::tr!("Annotazione senza oggetto dopo l'ultima istruzione: {raw}", "Annotation without an object after the last statement: {raw}"), line_of(text, start)));
            last.push(ann);
        }
    }

    let mut out = vec![];
    for (i, raw) in parsed.protobuf.stmts.iter().enumerate() {
        let (start, end) = spans[i];
        let sql = text[start..end].trim().trim_end_matches(';').trim_end().to_string();
        let line = line_of(text, start);
        let node = raw.stmt.as_ref().and_then(|n| n.node.as_ref());
        let mut annotations = std::mem::take(&mut leading[i]);
        if let Some(NodeEnum::CreateSchemaStmt(cs)) = node.filter(|n| matches!(n, NodeEnum::CreateSchemaStmt(c) if !c.schema_elts.is_empty())) {
            annotations.extend(inner[i].iter().map(|(_, a)| a.clone()));
            out.extend(expand_schema(cs, annotations, line, &mut issues));
            continue;
        }
        let item = match node {
            Some(n) => match classify(n, &inner[i]) {
                Ok((item, table_level)) => {
                    annotations.extend(table_level);
                    item
                }
                Err(reason) => {
                    let several = several(n);
                    if let Some((item, reasons)) = several {
                        issues.extend(reasons.into_iter().map(|reason| issue(Severity::Info, "opaque-statement", crate::tr!("Istruzione conservata come testo: {reason}", "Statement kept as text: {reason}"), line)));
                        annotations.extend(inner[i].iter().map(|(_, a)| a.clone()));
                        out.push(Stmt { item, sql, annotations, line });
                        continue;
                    }
                    // Views, functions, types… are opaque by design; only report what the model could
                    // have covered but did not.
                    let modelable = matches!(n, NodeEnum::CreateStmt(_) | NodeEnum::AlterTableStmt(_) | NodeEnum::IndexStmt(_) | NodeEnum::CommentStmt(_));
                    if modelable && !is_schema_comment(n) {
                        issues.push(issue(Severity::Info, "opaque-statement", crate::tr!("Istruzione conservata come testo: {reason}", "Statement kept as text: {reason}"), line));
                    }
                    opaque_item(n)
                }
            },
            None => Item::Opaque { kind: "other".into(), name: None },
        };
        out.push(Stmt { item, sql, annotations, line });
    }
    Ok((out, issues))
}

/// `CREATE SCHEMA s CREATE TABLE t …` → `CREATE SCHEMA s` plus one statement per element, with
/// unqualified relation names placed in `s` (as Postgres does while running the elements).
fn expand_schema(cs: &protobuf::CreateSchemaStmt, annotations: Vec<Annotation>, line: u32, issues: &mut Vec<Issue>) -> Vec<Stmt> {
    let qualify = |rv: &mut protobuf::RangeVar| {
        if rv.schemaname.is_empty() {
            rv.schemaname = cs.schemaname.clone();
        }
    };
    let mut head = cs.clone();
    head.schema_elts.clear();
    let head_node = NodeEnum::CreateSchemaStmt(head);
    let mut out = vec![Stmt {
        item: Item::Opaque { kind: "schema".into(), name: Some(QName::new(&cs.schemaname, &cs.schemaname)) },
        sql: head_node.deparse(DeparseOptions::default()).unwrap_or_default(),
        annotations,
        line,
    }];
    for e in &cs.schema_elts {
        let Some(mut node) = e.node.clone() else { continue };
        match &mut node {
            NodeEnum::CreateStmt(c) => {
                c.relation.as_mut().map(qualify);
                for el in &mut c.table_elts {
                    let cons: Vec<&mut protobuf::Constraint> = match &mut el.node {
                        Some(NodeEnum::Constraint(k)) => vec![&mut **k],
                        Some(NodeEnum::ColumnDef(cd)) => cd.constraints.iter_mut().filter_map(|n| match &mut n.node {
                            Some(NodeEnum::Constraint(k)) => Some(&mut **k),
                            _ => None,
                        }).collect(),
                        _ => vec![],
                    };
                    for k in cons {
                        k.pktable.as_mut().map(qualify);
                    }
                }
            }
            NodeEnum::ViewStmt(v) => {
                v.view.as_mut().map(qualify);
            }
            NodeEnum::IndexStmt(ix) => {
                ix.relation.as_mut().map(qualify);
            }
            NodeEnum::CreateSeqStmt(sq) => {
                sq.sequence.as_mut().map(qualify);
            }
            NodeEnum::CreateTrigStmt(t) => {
                t.relation.as_mut().map(qualify);
            }
            _ => {}
        }
        let sql = node.deparse(DeparseOptions::default()).unwrap_or_default();
        let item = match classify(&node, &[]) {
            Ok((item, _)) => item,
            Err(reason) => {
                issues.push(issue(Severity::Info, "opaque-statement", crate::tr!("Istruzione conservata come testo: {reason}", "Statement kept as text: {reason}"), line));
                opaque_item(&node)
            }
        };
        out.push(Stmt { item, sql, annotations: vec![], line });
    }
    out
}

/// `int8(3)` and `bpchar(1,2)` parse as any `name(…)` does, but Postgres refuses them, and under their short
/// names (`bigint(3)`, `char(1,2)`) they would not even parse again.
fn check_modifiers(names: Option<&serde_json::Value>, mods: &[serde_json::Value]) -> Result<(), String> {
    let names: Vec<&str> = names.and_then(|n| n.as_array()).into_iter().flatten().filter_map(|n| n.pointer("/node/String/sval")?.as_str()).collect();
    let ([name] | ["pg_catalog", name]) = names[..] else { return Ok(()) };
    let integer = |n: &serde_json::Value| n.pointer("/node/AConst/val/Ival").is_some();
    let ok = match name {
        _ if mods.is_empty() => true,
        "int2" | "int4" | "int8" | "float4" | "float8" | "bool" => false,
        "varchar" | "bpchar" | "time" | "timetz" | "timestamp" | "timestamptz" => mods.len() == 1 && integer(&mods[0]),
        "interval" => mods.iter().all(integer),
        _ => true,
    };
    if ok { Ok(()) } else { Err(format!("invalid type modifiers for type {name}")) }
}

/// Rejects what Postgres's grammar accepts but its analysis refuses, and that pg_query's deparser
/// would abort on or print as invalid SQL:
/// - non-constant type modifiers ("type modifiers must be simple constants or identifiers");
/// - parameters (`$1`) in tables and indexes ("there is no parameter $1"); `$0` deparses to `?`.
///   Function bodies may use them, so only table and index statements are checked.
fn check_tree(v: &serde_json::Value, in_table: bool) -> Result<(), String> {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            if let Some(Value::Array(mods)) = m.get("typmods") {
                let simple = |n: &Value| n.get("node").and_then(Value::as_object).is_some_and(|k| k.keys().all(|k| matches!(k.as_str(), "AConst" | "ColumnRef" | "ParamRef")));
                if !mods.iter().all(simple) {
                    return Err("type modifiers must be simple constants or identifiers".into());
                }
                check_modifiers(m.get("names"), mods)?;
            }
            if in_table && m.contains_key("ParamRef") {
                return Err("parameters ($1) are not allowed in tables and indexes".into());
            }
            m.iter().try_for_each(|(k, v)| check_tree(v, in_table || matches!(k.as_str(), "CreateStmt" | "AlterTableStmt" | "IndexStmt")))
        }
        Value::Array(a) => a.iter().try_for_each(|v| check_tree(v, in_table)),
        _ => Ok(()),
    }
}

pub(super) fn issue(severity: Severity, code: &str, message: String, line: u32) -> Issue {
    Issue { severity, code: code.into(), message, file: None, line: Some(line), object: None, fix: None }
}

pub(super) fn line_of(text: &str, pos: usize) -> u32 {
    text[..pos.min(text.len())].matches('\n').count() as u32 + 1
}

/// Returns the item and any inner annotations that belong to the statement itself.
fn classify(node: &NodeEnum, inner: &[(usize, Annotation)]) -> Result<(Item, Vec<Annotation>), String> {
    match node {
        NodeEnum::CreateStmt(cs) => {
            let (table, rest) = table_from(cs, inner)?;
            Ok((Item::Table(table), rest))
        }
        NodeEnum::AlterTableStmt(a) => Ok((alter_item(a)?, inner.iter().map(|(_, a)| a.clone()).collect())),
        NodeEnum::IndexStmt(ix) => Ok((index_item(ix)?, vec![])),
        NodeEnum::CommentStmt(c) => Ok((comment_item(c)?, vec![])),
        _ => Err(crate::lang::pick("tipo di istruzione non modellato", "kind of statement not modelled").into()),
    }
}

/// The commands of an `ALTER TABLE`, one by one, and why some stay text. `None` when all of them do.
fn several(node: &NodeEnum) -> Option<(Item, Vec<String>)> {
    let NodeEnum::AlterTableStmt(a) = node else { return None };
    if a.cmds.len() < 2 || a.objtype != ObjectType::ObjectTable as i32 {
        return None;
    }
    let mut reasons = vec![];
    let mut one = |cmd: &Node| {
        let alone = NodeEnum::AlterTableStmt(protobuf::AlterTableStmt { cmds: vec![cmd.clone()], ..a.clone() });
        let item = classify(&alone, &[]).map(|(item, _)| item).unwrap_or_else(|reason| {
            reasons.push(reason);
            opaque_item(&alone)
        });
        Some((item, alone.deparse(DeparseOptions::default()).ok()?))
    };
    let items = a.cmds.iter().map(&mut one).collect::<Option<Vec<_>>>()?;
    let table = qname(a.relation.as_ref()?);
    (reasons.len() < items.len()).then_some((Item::Several { table, items }, reasons))
}

fn grant_target(g: &protobuf::GrantStmt) -> Option<QName> {
    let simple = g.targtype == protobuf::GrantTargetType::AclTargetObject as i32 && g.objtype == ObjectType::ObjectTable as i32;
    match g.objects.as_slice() {
        [n] if simple => match &n.node {
            Some(NodeEnum::RangeVar(rv)) => Some(qname(rv)),
            _ => None,
        },
        _ => None,
    }
}

fn opaque_item(node: &NodeEnum) -> Item {
    if let Some((kind, name)) = super::table_parts::kind_of(node) {
        return Item::Opaque { kind: kind.into(), name };
    }
    let (kind, name) = match node {
        NodeEnum::ViewStmt(v) => ("view", v.view.as_ref().map(qname)),
        NodeEnum::CreateTableAsStmt(c) => ("view", c.into.as_ref().and_then(|i| i.rel.as_ref()).map(qname)),
        NodeEnum::CreateFunctionStmt(f) => ("function", name_list(&f.funcname)),
        NodeEnum::DefineStmt(d) if d.kind == ObjectType::ObjectAggregate as i32 => ("function", name_list(&d.defnames)),
        NodeEnum::CreateTrigStmt(t) => ("trigger", t.relation.as_ref().map(qname)),
        NodeEnum::CreateSeqStmt(s) => ("sequence", s.sequence.as_ref().map(qname)),
        NodeEnum::CreateEnumStmt(e) => ("type", name_list(&e.type_name)),
        NodeEnum::CreateRangeStmt(r) => ("type", name_list(&r.type_name)),
        NodeEnum::CreateDomainStmt(d) => ("type", name_list(&d.domainname)),
        NodeEnum::CompositeTypeStmt(c) => ("type", c.typevar.as_ref().map(qname)),
        NodeEnum::CreateSchemaStmt(s) => ("schema", Some(QName::new(&s.schemaname, &s.schemaname))),
        NodeEnum::CreateExtensionStmt(e) => ("extension", Some(QName::new("", &e.extname))),
        // A GRANT on one table or view belongs to it (SPEC §5.3); others stay unnamed.
        NodeEnum::GrantStmt(g) => ("grant", grant_target(g)),
        NodeEnum::CommentStmt(c) if is_schema_comment(node) => match c.object.as_deref().and_then(|o| o.node.as_ref()) {
            Some(NodeEnum::String(s)) => ("schema", Some(QName::new(&s.sval, &s.sval))),
            _ => ("other", None),
        },
        NodeEnum::CreateStmt(c) => ("table", c.relation.as_ref().map(qname)),
        // `assemble` finds their object.
        NodeEnum::CommentStmt(c) if super::part_comments::of(c).is_some() => (OBJECT_COMMENT, None),
        // A part of its object: with none, it has no name.
        NodeEnum::CommentStmt(c) if super::comments::of(c).is_some() => match super::comments::of(c) {
            Some(c) => (OBJECT_COMMENT, Some(c.name)),
            None => ("other", None),
        },
        // A check that is not valid cannot be in the `CREATE DOMAIN`.
        NodeEnum::AlterDomainStmt(d) if d.subtype == "C" && matches!(d.def.as_deref().and_then(constr), Some(c) if c.skip_validation) => ("type", name_list(&d.type_name)),
        NodeEnum::AlterTableStmt(a) if a.objtype == ObjectType::ObjectView as i32 && a.cmds.len() == 1 && is_default(&a.cmds[0]) => ("view", a.relation.as_ref().map(qname)),
        // Next to its sequence; that of a `serial` has no name.
        NodeEnum::AlterTableStmt(a) if [ObjectType::ObjectSequence, ObjectType::ObjectView, ObjectType::ObjectMatview].iter().any(|t| *t as i32 == a.objtype) && matches!(a.cmds.as_slice(), [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] if c.subtype == AlterTableType::AtChangeOwner as i32) => (ROLE_PART, a.relation.as_ref().map(qname)),
        // Of a table kept as text; next to any other table it has no name.
        NodeEnum::AlterTableStmt(a) if in_text_key(a) => ("table-part", a.relation.as_ref().map(qname)),
        _ => ("other", None),
    };
    Item::Opaque { kind: kind.into(), name }
}

/// Whether the key of a table kept as text has what this command says ([`super::text_table`]). The others
/// (`ENABLE ROW LEVEL SECURITY`, `SET STATISTICS`…) are not read from a database.
fn in_text_key(a: &protobuf::AlterTableStmt) -> bool {
    use AlterTableType::*;
    let [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] = a.cmds.as_slice() else { return false };
    let known = matches!(AlterTableType::try_from(c.subtype), Ok(AtAddConstraint | AtSetRelOptions | AtSetStorage | AtSetCompression | AtSetTableSpace | AtSetAccessMethod | AtSetLogged | AtSetUnLogged | AtAddInherit | AtAddIdentity));
    known && a.objtype == ObjectType::ObjectTable as i32
}

fn is_default(command: &Node) -> bool {
    matches!(&command.node, Some(NodeEnum::AlterTableCmd(c)) if c.subtype == AlterTableType::AtColumnDefault as i32)
}

fn is_schema_comment(node: &NodeEnum) -> bool {
    matches!(node, NodeEnum::CommentStmt(c) if c.objtype == ObjectType::ObjectSchema as i32)
}

fn name_list(nodes: &[Node]) -> Option<QName> {
    match strings(nodes).as_slice() {
        [name] => Some(QName::new("public", name)),
        [schema, name] => Some(QName::new(schema, name)),
        _ => None,
    }
}

fn unsupported<T>(what: &str) -> Result<T, String> {
    Err(what.to_string())
}

fn constr(n: &Node) -> Option<&protobuf::Constraint> {
    match &n.node {
        Some(NodeEnum::Constraint(c)) => Some(c),
        _ => None,
    }
}

pub(super) fn table_from(cs: &protobuf::CreateStmt, inner: &[(usize, Annotation)]) -> Result<(Table, Vec<Annotation>), String> {
    let rv = cs.relation.as_ref().ok_or(crate::lang::pick("CREATE TABLE senza nome", "CREATE TABLE without a name"))?;
    if rv.relpersistence != "p" {
        return unsupported(crate::lang::pick("tabella temporanea o unlogged", "temporary or unlogged table"));
    }
    if !cs.inh_relations.is_empty() || cs.partbound.is_some() || cs.partspec.is_some() || cs.of_typename.is_some() {
        return unsupported(crate::lang::pick("ereditarietà, partizioni o tipo OF", "inheritance, partitions or OF type"));
    }
    if !cs.options.is_empty() || !cs.tablespacename.is_empty() || !cs.access_method.is_empty() || !cs.constraints.is_empty() {
        return unsupported(crate::lang::pick("opzioni di storage, tablespace o access method", "storage options, tablespace or access method"));
    }
    let mut table = Table::new(qname(rv));
    let tname = table.name.name.clone();

    // Inner annotations go to the first element that starts after them.
    let mut locs: Vec<(usize, usize)> = vec![]; // (location, element index)
    for (i, e) in cs.table_elts.iter().enumerate() {
        let loc = match &e.node {
            Some(NodeEnum::ColumnDef(c)) => c.location,
            Some(NodeEnum::Constraint(c)) => c.location,
            _ => return unsupported(crate::lang::pick("elemento di tabella non modellato (LIKE …)", "table element not modelled (LIKE …)")),
        };
        locs.push((loc.max(0) as usize, i));
    }
    let ann_for = |idx: usize| -> Vec<Annotation> {
        inner
            .iter()
            .filter(|(end, _)| locs.iter().find(|(loc, _)| loc >= end).map(|&(_, i)| i) == Some(idx))
            .map(|(_, a)| a.clone())
            .collect()
    };
    let table_level: Vec<Annotation> =
        inner.iter().filter(|(end, _)| !locs.iter().any(|(loc, _)| loc >= end)).map(|(_, a)| a.clone()).collect();

    let mut names = Names::default();
    for (i, e) in cs.table_elts.iter().enumerate() {
        match &e.node {
            Some(NodeEnum::ColumnDef(cd)) => {
                let col = column_from(cd, &tname, &mut table, &mut names, ann_for(i))?;
                table.columns.push(col);
            }
            Some(NodeEnum::Constraint(c)) => table_constraint(c, &tname, &[], &mut table, &mut names, ann_for(i))?,
            _ => unreachable!("checked above"),
        }
    }
    Ok((table, table_level))
}

/// Default constraint names, Postgres convention, deduplicated with a numeric suffix.
#[derive(Default)]
pub(super) struct Names(std::collections::HashSet<String>);

impl Names {
    /// `base` is `(table, columns, label)`, assembled and truncated like Postgres' makeObjectName.
    pub(super) fn pick(&mut self, explicit: &str, base: (&str, &str, &str)) -> String {
        if !explicit.is_empty() {
            self.0.insert(explicit.to_string());
            return explicit.to_string();
        }
        let mut n = 0;
        loop {
            let label = if n == 0 { base.2.to_string() } else { format!("{}{n}", base.2) };
            let name = object_name(base.0, base.1, &label);
            if self.0.insert(name.clone()) {
                return name;
            }
            n += 1;
        }
    }
}

/// `name1_name2_label` within 63 bytes: the longer of `name1`/`name2` is shortened first, as
/// Postgres does for implicit constraint and index names.
pub fn object_name(name1: &str, name2: &str, label: &str) -> String {
    let (mut a, mut b) = (name1.to_string(), name2.to_string());
    let len = |a: &str, b: &str| a.len() + if b.is_empty() { 0 } else { b.len() + 1 } + label.len() + 1;
    while len(&a, &b) > 63 {
        // `pop` removes a whole char, so multibyte names stay valid UTF-8.
        if a.len() >= b.len() { a.pop() } else { b.pop() };
    }
    if b.is_empty() { format!("{a}_{label}") } else { format!("{a}_{b}_{label}") }
}

/// The column that names a CHECK without a name: Postgres puts it there only when the expression uses exactly one.
pub(super) fn only_column(expr: &Node) -> Option<String> {
    fn walk(v: &serde_json::Value, out: &mut std::collections::BTreeSet<String>) {
        if let Some(c) = v.get("ColumnRef") {
            let last = c["fields"].as_array().and_then(|f| f.last());
            out.extend(last.and_then(|n| n["node"]["String"]["sval"].as_str()).map(String::from));
            return;
        }
        match v {
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            serde_json::Value::Object(m) => m.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut columns = std::collections::BTreeSet::new();
    walk(&serde_json::to_value(expr).ok()?, &mut columns);
    (columns.len() == 1).then(|| columns.pop_first()).flatten()
}

/// The name that the text gives to a constraint.
fn given(name: &str) -> Option<String> {
    (!name.is_empty()).then(|| name.to_string())
}

fn column_from(cd: &protobuf::ColumnDef, tname: &str, table: &mut Table, names: &mut Names, annotations: Vec<Annotation>) -> Result<Column, String> {
    if !cd.compression.is_empty() || !cd.storage.is_empty() || !cd.storage_name.is_empty() || !cd.fdwoptions.is_empty() {
        return unsupported(crate::lang::pick("colonna con compression, storage o opzioni FDW", "column with compression, storage or FDW options"));
    }
    let tn = cd.type_name.as_ref().ok_or(crate::lang::pick("colonna senza tipo", "column without a type"))?;
    let mut col = Column {
        not_null_name: None,
            native_options: vec![],
        name: cd.colname.clone(),
        data_type: deparse_type(tn)?,
        not_null: cd.is_not_null,
        default: cd.raw_default.as_deref().map(deparse_expr).transpose()?,
        identity: None,
        generated: None,
        collation: cd.coll_clause.as_ref().map(|c| strings(&c.collname).iter().map(|n| quote_ident(n)).collect::<Vec<_>>().join(".")),
        comment: None,
        annotations,
    };
    let colname = std::slice::from_ref(&col.name);
    for c in cd.constraints.iter().filter_map(constr) {
        match ConstrType::try_from(c.contype) {
            Ok(ConstrType::ConstrNull) => {}
            Ok(ConstrType::ConstrNotnull) if c.is_no_inherit => {
                return unsupported(crate::lang::pick("vincolo non modellato (EXCLUDE, NO INHERIT, opzioni di indice…)", "constraint not modelled (EXCLUDE, NO INHERIT, index options…)"));
            }
            Ok(ConstrType::ConstrNotnull) => {
                col.not_null = true;
                col.not_null_name = given(&c.conname).or(col.not_null_name);
            }
            Ok(ConstrType::ConstrDefault) => col.default = Some(deparse_expr(c.raw_expr.as_deref().ok_or(crate::lang::pick("DEFAULT vuoto", "empty DEFAULT"))?)?),
            Ok(ConstrType::ConstrIdentity) => {
                if !super::text_table::usual_identity(&c.options) {
                    return unsupported(crate::lang::pick("IDENTITY con opzioni di sequenza", "IDENTITY with sequence options"));
                }
                col.identity = Some(if c.generated_when == "a" { Identity::Always } else { Identity::ByDefault });
            }
            Ok(ConstrType::ConstrGenerated) => {
                let expr = deparse_expr(c.raw_expr.as_deref().ok_or(crate::lang::pick("GENERATED vuoto", "empty GENERATED"))?)?;
                col.generated = Some(Generated { expr, stored: c.generated_kind != "v" });
            }
            Ok(ConstrType::ConstrAttrDeferrable | ConstrType::ConstrAttrDeferred | ConstrType::ConstrAttrNotDeferrable | ConstrType::ConstrAttrImmediate) => {
                let fk = table.foreign_keys.last_mut().filter(|f| f.columns == colname).ok_or(crate::lang::pick("DEFERRABLE fuori da una FK", "DEFERRABLE outside a FK"))?;
                match ConstrType::try_from(c.contype) {
                    Ok(ConstrType::ConstrAttrDeferrable) => fk.deferrable = true,
                    Ok(ConstrType::ConstrAttrDeferred) => fk.initially_deferred = true,
                    _ => {}
                }
            }
            _ => table_constraint(c, tname, colname, table, names, vec![])?,
        }
    }
    Ok(col)
}

/// PK / UNIQUE / CHECK / FK, either table-level or column-level (`column` is that column).
fn table_constraint(c: &protobuf::Constraint, tname: &str, column: &[String], table: &mut Table, names: &mut Names, annotations: Vec<Annotation>) -> Result<(), String> {
    let keys = if c.keys.is_empty() { column.to_vec() } else { strings(&c.keys) };
    let plain = !c.without_overlaps && !c.deferrable && !c.initdeferred && c.including.is_empty() && c.options.is_empty() && c.indexspace.is_empty() && c.indexname.is_empty();
    match ConstrType::try_from(c.contype) {
        Ok(ConstrType::ConstrPrimary) if plain => {
            let name = names.pick(&c.conname, (tname, "", "pkey"));
            table.constraints.push(Constraint { native_options: vec![], name, kind: ConstraintKind::PrimaryKey { columns: keys }, comment: None, annotations });
        }
        Ok(ConstrType::ConstrUnique) if plain => {
            let name = names.pick(&c.conname, (tname, &keys.join("_"), "key"));
            table.constraints.push(Constraint { native_options: vec![], name, kind: ConstraintKind::Unique { columns: keys, nulls_not_distinct: c.nulls_not_distinct }, comment: None, annotations });
        }
        // In `CREATE TABLE` a `NOT VALID` check is valid.
        Ok(ConstrType::ConstrCheck) if !c.is_no_inherit && c.is_enforced => {
            let col = c.raw_expr.as_deref().and_then(only_column);
            let name = names.pick(&c.conname, (tname, col.as_deref().unwrap_or(""), "check"));
            let expr = deparse_expr(c.raw_expr.as_deref().ok_or(crate::lang::pick("CHECK vuoto", "empty CHECK"))?)?;
            table.constraints.push(Constraint { native_options: vec![], name, kind: ConstraintKind::Check { expr }, comment: None, annotations });
        }
        Ok(ConstrType::ConstrForeign) => {
            let mut fk = fk_from(c, tname, column, names)?;
            fk.annotations = annotations;
            table.foreign_keys.push(fk);
        }
        _ => return unsupported(crate::lang::pick("vincolo non modellato (EXCLUDE, NO INHERIT, opzioni di indice…)", "constraint not modelled (EXCLUDE, NO INHERIT, index options…)")),
    }
    Ok(())
}

fn fk_from(c: &protobuf::Constraint, tname: &str, column: &[String], names: &mut Names) -> Result<ForeignKey, String> {
    if !c.fk_del_set_cols.is_empty() || c.fk_with_period || c.pk_with_period || c.fk_matchtype == "p" || !c.is_enforced {
        return unsupported(crate::lang::pick("FK con opzioni non modellate", "FK with options that are not modelled"));
    }
    let columns = if c.fk_attrs.is_empty() { column.to_vec() } else { strings(&c.fk_attrs) };
    let action = |a: &str| match a {
        "r" => FkAction::Restrict,
        "c" => FkAction::Cascade,
        "n" => FkAction::SetNull,
        "d" => FkAction::SetDefault,
        _ => FkAction::NoAction,
    };
    Ok(ForeignKey {
        name: names.pick(&c.conname, (tname, &columns.join("_"), "fkey")),
        ref_table: qname(c.pktable.as_ref().ok_or(crate::lang::pick("FK senza tabella referenziata", "FK without a referenced table"))?),
        ref_columns: strings(&c.pk_attrs),
        columns,
        on_delete: action(&c.fk_del_action),
        on_update: action(&c.fk_upd_action),
        match_full: c.fk_matchtype == "f",
        deferrable: c.deferrable,
        initially_deferred: c.initdeferred,
        not_valid: c.skip_validation,
        comment: None, annotations: vec![],
    })
}

fn alter_item(a: &protobuf::AlterTableStmt) -> Result<Item, String> {
    if a.objtype != ObjectType::ObjectTable as i32 || a.cmds.len() != 1 || a.missing_ok {
        return unsupported(crate::lang::pick("ALTER TABLE con più comandi o su oggetti diversi da tabelle", "ALTER TABLE with more than one command, or on objects other than tables"));
    }
    let table = qname(a.relation.as_ref().ok_or(crate::lang::pick("ALTER TABLE senza nome", "ALTER TABLE without a name"))?);
    let Some(NodeEnum::AlterTableCmd(cmd)) = &a.cmds[0].node else { return unsupported(crate::lang::pick("comando ALTER non riconosciuto", "ALTER command not recognized")) };
    match AlterTableType::try_from(cmd.subtype) {
        Ok(AlterTableType::AtChangeOwner) => {
            let role = cmd.newowner.as_ref().map(|r| r.rolename.clone()).filter(|r| !r.is_empty()).ok_or(crate::lang::pick("OWNER TO speciale", "special OWNER TO"))?;
            Ok(Item::Owner { table, owner: role })
        }
        Ok(AlterTableType::AtAddColumn) => {
            let Some(NodeEnum::ColumnDef(cd)) = cmd.def.as_deref().and_then(|d| d.node.as_ref()) else { return unsupported(crate::lang::pick("ADD COLUMN senza colonna", "ADD COLUMN without a column")) };
            if cmd.missing_ok {
                return unsupported("ADD COLUMN IF NOT EXISTS");
            }
            let mut tmp = Table::new(table.clone());
            let mut names = Names::default();
            let column = column_from(cd, &table.name, &mut tmp, &mut names, vec![])?;
            Ok(Item::Column { table, change: ColumnChange::Add { column: Box::new(column), constraints: tmp.constraints, foreign_keys: tmp.foreign_keys } })
        }
        Ok(AlterTableType::AtDropColumn) if !cmd.missing_ok => Ok(Item::Column { table, change: ColumnChange::Drop(cmd.name.clone()) }),
        Ok(AlterTableType::AtColumnDefault) => {
            let expr = cmd.def.as_deref().map(deparse_expr).transpose()?;
            Ok(Item::Column { table, change: ColumnChange::SetDefault(cmd.name.clone(), expr) })
        }
        Ok(AlterTableType::AtSetNotNull) => Ok(Item::Column { table, change: ColumnChange::SetNotNull(cmd.name.clone(), true) }),
        Ok(AlterTableType::AtDropNotNull) => Ok(Item::Column { table, change: ColumnChange::SetNotNull(cmd.name.clone(), false) }),
        Ok(AlterTableType::AtAlterColumnType) => {
            let Some(NodeEnum::ColumnDef(cd)) = cmd.def.as_deref().and_then(|d| d.node.as_ref()) else { return unsupported(crate::lang::pick("ALTER TYPE senza tipo", "ALTER TYPE without a type")) };
            let tn = cd.type_name.as_ref().ok_or(crate::lang::pick("ALTER TYPE senza tipo", "ALTER TYPE without a type"))?;
            if cd.coll_clause.is_some() {
                return unsupported(crate::lang::pick("ALTER TYPE con COLLATE", "ALTER TYPE with COLLATE"));
            }
            Ok(Item::Column { table, change: ColumnChange::SetType(cmd.name.clone(), deparse_type(tn)?) })
        }
        Ok(AlterTableType::AtAddIdentity) => {
            let c = cmd.def.as_deref().and_then(constr).filter(|c| super::text_table::usual_identity(&c.options)).ok_or(crate::lang::pick("IDENTITY con opzioni di sequenza", "IDENTITY with sequence options"))?;
            Ok(Item::Column { table, change: ColumnChange::SetIdentity(cmd.name.clone(), if c.generated_when == "a" { Identity::Always } else { Identity::ByDefault }) })
        }
        Ok(AlterTableType::AtAddConstraint) => {
            let c = cmd.def.as_deref().and_then(constr).ok_or(crate::lang::pick("ADD CONSTRAINT senza vincolo", "ADD CONSTRAINT without a constraint"))?;
            let mut names = Names::default();
            let implicit = |columns: String, label| c.conname.is_empty().then_some(Implicit { columns, label });
            if c.contype == ConstrType::ConstrForeign as i32 {
                return Ok(Item::ForeignKey { fk: fk_from(c, &table.name, &[], &mut names)?, implicit: implicit(strings(&c.fk_attrs).join("_"), "fkey"), table });
            }
            if let ([column], false, true) = (strings(&c.keys).as_slice(), c.is_no_inherit, c.contype == ConstrType::ConstrNotnull as i32) {
                let change = if c.skip_validation { ColumnChange::NotNullNotValid(column.clone(), given(&c.conname)) } else { ColumnChange::NotNull(column.clone(), given(&c.conname)) };
                return Ok(Item::Column { table, change });
            }
            let mut tmp = Table::new(table.clone());
            table_constraint(c, &table.name, &[], &mut tmp, &mut names, vec![])?;
            let mut constraint = tmp.constraints.pop().ok_or(crate::lang::pick("vincolo non modellato", "constraint not modelled"))?;
            if c.skip_validation {
                constraint.native_options.push(super::write::NOT_VALID.into());
            }
            let implicit = match &constraint.kind {
                ConstraintKind::PrimaryKey { .. } => implicit(String::new(), "pkey"),
                ConstraintKind::Unique { columns, .. } => implicit(columns.join("_"), "key"),
                ConstraintKind::Check { .. } => implicit(c.raw_expr.as_deref().and_then(only_column).unwrap_or_default(), "check"),
            };
            Ok(Item::Constraint { table, constraint, implicit })
        }
        _ => unsupported(crate::lang::pick("comando ALTER TABLE non modellato", "ALTER TABLE command not modelled")),
    }
}

fn index_item(ix: &protobuf::IndexStmt) -> Result<Item, String> {
    let rv = ix.relation.as_ref().ok_or(crate::lang::pick("indice senza tabella", "index without a table"))?;
    let table = qname(rv);
    let columns: Vec<String> = ix
        .index_params
        .iter()
        .filter_map(|p| match &p.node {
            Some(NodeEnum::IndexElem(e)) if !e.name.is_empty() => Some(e.name.clone()),
            _ => None,
        })
        .collect();
    let mut canon = ix.clone();
    if canon.idxname.is_empty() {
        let base = if columns.is_empty() { "expr".to_string() } else { columns.join("_") };
        canon.idxname = object_name(&table.name, &base, "idx");
    }
    canon.concurrent = false; // CONCURRENTLY is an apply-time choice, not part of the model
    canon.if_not_exists = false;
    if let Some(r) = canon.relation.as_mut() {
        r.schemaname = table.schema.clone();
    }
    if canon.access_method == "btree" {
        canon.access_method.clear();
    }
    let definition = NodeEnum::IndexStmt(Box::new(canon.clone())).deparse(DeparseOptions::default()).map_err(|e| e.to_string())?;
    Ok(Item::Index { implicit: ix.idxname.is_empty(), table, index: Index { name: canon.idxname, unique: ix.unique, columns, definition, comment: None, annotations: vec![] } })
}

fn comment_item(c: &protobuf::CommentStmt) -> Result<Item, String> {
    let comment = (!c.comment.is_empty()).then(|| c.comment.clone());
    let parts = match c.object.as_deref().and_then(|o| o.node.as_ref()) {
        Some(NodeEnum::List(l)) => strings(&l.items),
        _ => return unsupported(crate::lang::pick("COMMENT su oggetto non modellato", "COMMENT on an object that is not modelled")),
    };
    let tq = |p: &[String]| match p {
        [t] => Some(QName::new("public", t)),
        [s, t] => Some(QName::new(s, t)),
        _ => None,
    };
    match ObjectType::try_from(c.objtype) {
        Ok(ObjectType::ObjectTable) => Ok(Item::TableComment { table: tq(&parts).ok_or(crate::lang::pick("nome tabella non valido", "invalid table name"))?, comment }),
        Ok(ObjectType::ObjectColumn) if parts.len() >= 2 => {
            let (col, rest) = parts.split_last().unwrap();
            Ok(Item::ColumnComment { table: tq(rest).ok_or(crate::lang::pick("nome tabella non valido", "invalid table name"))?, column: col.clone(), comment })
        }
        _ => unsupported(crate::lang::pick("COMMENT su oggetto non modellato", "COMMENT on an object that is not modelled")),
    }
}
