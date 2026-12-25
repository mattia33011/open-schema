//! Turns imported Schema SQL into one batch of operations on an open Project, resolving name
//! conflicts as the user chose (SPEC §3.5). One batch = one undo step.

use crate::model::{ConstraintKind, Opaque, QName, Schema, Table};
use crate::ops::{DiagramOp, ModelOp};
use crate::project::diagram::Entity;
use crate::session::Op;
use crate::sql::pg::quote_ident;
use crate::sql::rewrite::rename_in_index;
use crate::sql::{assemble, parse_file, write_opaque, write_table};
use pg_query::protobuf::{KeywordKind, Token};
use pg_query::NodeEnum;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What to do with an imported table whose name is already in the Project.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Resolution {
    /// Import as `<name>_imported` (the default).
    #[default]
    Rename,
    /// The imported definition replaces the Project's (FKs from other tables stay).
    Replace,
    /// Only the columns the Project's table does not have are added.
    Merge,
    Skip,
}

/// Where new tables appear: a diagram and the top-left point of their grid.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub diagram: String,
    pub x: i32,
    pub y: i32,
}

/// What an import did: the usual result, and the objects left out because the Project has them.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportApplied {
    pub result: crate::session::ApplyResult,
    pub skipped: Vec<String>,
}

/// The operations, and what was left out because the Project already has it.
#[derive(Debug, Default)]
pub struct Plan {
    pub ops: Vec<Op>,
    pub skipped: Vec<String>,
}

const COLS: i32 = 4;
const STEP_X: i32 = 300;
const STEP_Y: i32 = 240;

/// Names Postgres keeps per schema for relations: tables, views, sequences, indexes, and the
/// indexes behind primary keys and UNIQUE constraints.
fn relation_names(tables: &BTreeMap<QName, Table>, opaque: &[Opaque]) -> BTreeSet<QName> {
    let mut out = BTreeSet::new();
    for (q, t) in tables {
        out.insert(q.clone());
        for c in &t.constraints {
            if matches!(c.kind, ConstraintKind::PrimaryKey { .. } | ConstraintKind::Unique { .. }) {
                out.insert(QName::new(&q.schema, &c.name));
            }
        }
        out.extend(t.indexes.iter().map(|i| QName::new(&q.schema, &i.name)));
    }
    out.extend(opaque.iter().filter(|o| matches!(o.kind.as_str(), "view" | "sequence" | "type")).filter_map(|o| o.name.clone()));
    out
}

fn free(taken: &mut BTreeSet<QName>, schema: &str, base: &str) -> String {
    let mut name = base.to_string();
    let mut n = 2;
    while taken.contains(&QName::new(schema, &name)) {
        name = format!("{base}_{n}");
        n += 1;
    }
    taken.insert(QName::new(schema, &name));
    name
}

/// The same index definition under another name.
fn rename_index(definition: &str, name: &str) -> Result<String, String> {
    let mut parsed = pg_query::parse(definition, 0).map_err(|e| e.to_string())?;
    let stmt = parsed.protobuf.stmts.first_mut().and_then(|s| s.stmt.as_mut()).and_then(|n| n.node.as_mut());
    match stmt {
        Some(NodeEnum::IndexStmt(ix)) => {
            ix.idxname = name.to_string();
            // As the reader does for its canonical form: the default method is not written.
            if ix.access_method == "btree" {
                ix.access_method.clear();
            }
        }
        _ => return Err(crate::tr!("indice non valido: {definition}", "invalid index: {definition}")),
    }
    pg_query::deparse(&parsed.protobuf, pg_query::DeparseOptions::default()).map_err(|e| e.to_string())
}

/// Text of a view, trigger or comment with renamed tables replaced: every name token equal to an
/// old table name, unqualified or qualified with its schema (`users`, `public.users`, `users.id`).
/// shortcut: a column that has exactly the old table's name is renamed too; upgrade to an AST
/// rewrite if that ever matters.
fn rename_tables_in(sql: &str, renamed: &BTreeMap<QName, QName>) -> String {
    let Ok(tokens) = pg_query::scan_tokens(sql) else { return sql.to_string() };
    let text = |t: &pg_query::protobuf::ScanToken| &sql[t.start as usize..t.end as usize];
    let name_of = |t: &pg_query::protobuf::ScanToken| {
        let is_name = t.token == Token::Ident as i32 || matches!(KeywordKind::try_from(t.keyword_kind), Ok(KeywordKind::UnreservedKeyword | KeywordKind::ColNameKeyword));
        is_name.then(|| {
            let raw = text(t);
            if raw.starts_with('"') { raw.trim_matches('"').replace("\"\"", "\"") } else { raw.to_lowercase() }
        })
    };
    let mut edits = vec![];
    for (i, t) in tokens.iter().enumerate() {
        let Some(name) = name_of(t) else { continue };
        let qualifier = (i >= 2 && text(&tokens[i - 1]) == ".").then(|| name_of(&tokens[i - 2])).flatten();
        for (old, new) in renamed {
            // `public.users`, `public.users.id`, `users.id`, `users`; but not `o.users`, where
            // `o` is an alias and `users` a column.
            let hit = name == old.name
                && match &qualifier {
                    Some(s) => *s == old.schema,
                    None => i == 0 || text(&tokens[i - 1]) != ".",
                };
            if hit {
                edits.push((t.start as usize, t.end as usize, quote_ident(&new.name)));
            }
        }
    }
    let mut out = sql.to_string();
    for (start, end, with) in edits.into_iter().rev() {
        out.replace_range(start..end, &with);
    }
    out
}

/// `sql`: the accepted Postgres statements. `resolutions` is keyed by `schema.table`; a conflict
/// without an entry is renamed.
pub fn plan(existing: &Schema, sql: &str, resolutions: &BTreeMap<String, Resolution>, placement: Option<&Placement>) -> Result<Plan, String> {
    let (stmts, _) = parse_file(sql)?;
    let (imported, issues) = assemble(vec![("import.sql".into(), stmts)]);
    if let Some(i) = issues.iter().find(|i| i.severity == crate::model::Severity::Error) {
        return Err(i.message.clone());
    }
    let tables = &existing.tables;
    let resolution = |q: &QName| if tables.contains_key(q) { resolutions.get(&q.to_string()).copied().unwrap_or_default() } else { Resolution::Rename };

    // Free names for the renamed tables.
    let mut taken = relation_names(tables, &existing.opaque);
    taken.extend(imported.tables.keys().cloned());
    let mut renamed: BTreeMap<QName, QName> = BTreeMap::new();
    for q in imported.tables.keys().filter(|q| tables.contains_key(*q) && resolution(q) == Resolution::Rename) {
        let name = free(&mut taken, &q.schema, &format!("{}_imported", q.name));
        renamed.insert(q.clone(), QName::new(&q.schema, name));
    }

    let mut plan = Plan::default();
    let mut placed = vec![];
    for (q, mut t) in imported.tables {
        for f in t.foreign_keys.iter_mut() {
            if let Some(new) = renamed.get(&f.ref_table) {
                f.ref_table = new.clone();
            }
        }
        let create = match (tables.get(&q), resolution(&q)) {
            (None, _) => true,
            (Some(_), Resolution::Rename) => {
                let new = renamed[&q].clone();
                for i in t.indexes.iter_mut() {
                    i.definition = rename_in_index(&i.definition, Some(&new), None)?;
                }
                t.name = new;
                true
            }
            (Some(_), Resolution::Replace) => {
                plan.ops.push(Op::Model(ModelOp::SetTableSql { table: q.clone(), sql: write_table(&t) }));
                false
            }
            (Some(current), Resolution::Merge) => {
                for c in t.columns.iter().filter(|c| current.columns.iter().all(|x| x.name != c.name)).cloned() {
                    plan.ops.push(Op::Model(ModelOp::AddColumn { table: q.clone(), column: c, position: None }));
                }
                false
            }
            (Some(_), Resolution::Skip) => false,
        };
        if !create {
            continue;
        }
        // Index, primary key and UNIQUE names must be free in the schema, as for any relation.
        let schema = t.name.schema.clone();
        let rename_from = |old: &str, table: &str| match old.strip_prefix(q.name.as_str()) {
            Some(rest) if table != q.name => format!("{table}{rest}"),
            _ => format!("{table}_{old}"),
        };
        for c in t.constraints.iter_mut().filter(|c| matches!(c.kind, ConstraintKind::PrimaryKey { .. } | ConstraintKind::Unique { .. })) {
            if !taken.insert(QName::new(&schema, &c.name)) {
                c.name = free(&mut taken, &schema, &rename_from(&c.name, &t.name.name));
            }
        }
        for i in t.indexes.iter_mut() {
            if !taken.insert(QName::new(&schema, &i.name)) {
                i.name = free(&mut taken, &schema, &rename_from(&i.name, &t.name.name));
                i.definition = rename_index(&i.definition, &i.name)?;
            }
        }
        placed.push(t.name.clone());
        plan.ops.push(Op::Model(ModelOp::CreateTable { table: t }));
    }

    // Objects kept as text: they follow renamed tables; triggers of tables not imported, and
    // objects whose name the Project already uses, are left out.
    let skipped_tables: BTreeSet<&QName> = resolutions.iter().filter(|(_, r)| **r == Resolution::Skip).filter_map(|(k, _)| tables.keys().find(|q| q.to_string() == *k)).collect();
    let mut objects = vec![];
    for o in &imported.opaque {
        let label = o.name.as_ref().map(|n| format!("{} {n}", o.kind)).unwrap_or_else(|| o.kind.clone());
        let named_taken = o.name.as_ref().is_some_and(|n| matches!(o.kind.as_str(), "view" | "type" | "sequence") && relation_names(tables, &existing.opaque).contains(n))
            || o.name.as_ref().is_some_and(|n| o.kind == "extension" && existing.opaque.iter().any(|x| x.kind == "extension" && x.name.as_ref() == Some(n)));
        let on_skipped = o.kind == "trigger" && o.name.as_ref().is_some_and(|n| skipped_tables.contains(n));
        if named_taken || on_skipped {
            plan.skipped.push(label);
            continue;
        }
        objects.push(rename_tables_in(&write_opaque(o), &renamed));
    }
    if !objects.is_empty() {
        plan.ops.push(Op::Model(ModelOp::AddObjects { sql: objects.join("\n") }));
    }
    if let (Some(p), false) = (placement, placed.is_empty()) {
        let entities = placed
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let i = i as i32;
                Entity { ai: None, table: q.to_string(), x: p.x + (i % COLS) * STEP_X, y: p.y + (i / COLS) * STEP_Y, color: None, columns: None }
            })
            .collect();
        plan.ops.push(Op::Diagram(DiagramOp::AddEntities { path: p.diagram.clone(), entities }));
    }
    Ok(plan)
}
