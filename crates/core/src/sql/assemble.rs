//! Statements from all files → one [`Schema`]. The content wins over the path (SPEC §2.2): an index
//! or FK attaches to its table wherever it was written. Statements that cannot attach stay opaque.

use super::read::{ColumnChange, Item, Stmt, OBJECT_COMMENT, ROLE_PART};
use crate::dialect::Dialect;
use crate::model::*;
use pg_query::protobuf::{ConstrType, SortByDir, SortByNulls};
use pg_query::{Node, NodeEnum};

pub fn assemble(files: Vec<(String, Vec<Stmt>)>) -> (Schema, Vec<Issue>) {
    let mut schema = Schema { dialect: Dialect::Postgres, ..Schema::default() };
    let mut issues = vec![];
    let mut rest = vec![];

    for (file, stmts) in files {
        for stmt in stmts {
            match stmt.item {
                Item::Table(mut t) if !schema.tables.contains_key(&t.name) => {
                    let mut anns = stmt.annotations;
                    anns.append(&mut t.annotations);
                    t.annotations = anns;
                    schema.table_sources.insert(t.name.clone(), file.clone());
                    schema.tables.insert(t.name.clone(), t);
                }
                Item::Table(t) => {
                    issues.push(err(&file, stmt.line, "duplicate-name", crate::tr!("Tabella {} definita più volte", "Table {} defined more than once", t.name)));
                    schema.opaque.push(Opaque { kind: "table".into(), name: Some(t.name), sql: stmt.sql, annotations: stmt.annotations, source: Some(file.clone()) });
                }
                Item::Several { items, .. } => {
                    let mut annotations = stmt.annotations;
                    rest.extend(items.into_iter().map(|(item, sql)| (file.clone(), Stmt { item, sql, annotations: std::mem::take(&mut annotations), line: stmt.line })));
                }
                item => rest.push((file.clone(), Stmt { item, ..stmt })),
            }
        }
    }

    // What a comment may be about: a view and a function may have the same name.
    let objects: std::collections::BTreeSet<(String, QName)> = schema.opaque.iter().map(|o| (&o.kind, &o.name)).chain(rest.iter().filter_map(|(_, s)| if let Item::Opaque { kind, name } = &s.item { Some((kind, name)) } else { None })).filter_map(|(k, n)| Some((k.clone(), n.clone()?))).collect();

    // Named opaque objects (unmodeled tables, views, sequences…): statements that target them, such
    // as pg_dump's `ALTER TABLE <view or sequence> OWNER TO`, stay opaque next to them instead of
    // being reported as missing references. A function, a schema or the triggers of a view may have the
    // same name: these statements are about the relation, or else about the type.
    let rank = |kind: &str| match kind {
        "table" | "view" | "sequence" => 2,
        "type" => 1,
        _ => 0,
    };
    let mut named: Vec<(QName, String)> = schema
        .opaque
        .iter()
        .filter(|o| o.kind != "grant")
        .filter_map(|o| o.name.clone().map(|n| (n, o.kind.clone())))
        .chain(rest.iter().filter_map(|(_, s)| match &s.item {
            // A GRANT names its object but is not one, and so does a part of a table.
            Item::Opaque { kind, name: Some(n) } if !matches!(kind.as_str(), "grant" | "table-part" | ROLE_PART | OBJECT_COMMENT) => Some((n.clone(), kind.clone())),
            _ => None,
        }))
        .collect();
    named.sort_by_key(|(_, kind)| rank(kind)); // the last one stays
    // A policy of a table says nothing of how the table is kept.
    let opaque_kinds: std::collections::BTreeMap<QName, String> = named.into_iter().filter(|(_, kind)| !super::table_parts::KINDS.contains(&kind.as_str())).collect();

    for (file, stmt) in rest {
        let Stmt { item, sql, annotations, line } = stmt;
        let target = match &item {
            Item::Constraint { table, .. }
            | Item::ForeignKey { table, .. }
            | Item::Index { table, .. }
            | Item::TableComment { table, .. }
            | Item::ColumnComment { table, .. }
            | Item::Owner { table, .. }
            | Item::Column { table, .. } => Some(table.clone()),
            Item::Opaque { .. } | Item::Table(_) | Item::Several { .. } => None,
        };
        let table = target.as_ref().and_then(|q| schema.tables.get_mut(q));
        let attached = match (item, table) {
            (Item::Constraint { mut constraint, implicit: Some(i), .. }, Some(t)) => {
                constraint.name = free_name(t, &i);
                constraint.annotations = annotations.clone();
                t.constraints.push(constraint);
                true
            }
            (Item::Constraint { constraint, .. }, Some(t)) if index_name_clash(t, &constraint) => {
                issues.push(err(&file, line, "duplicate-name", crate::tr!("Nome {} già usato in {}", "Name {} already used in {}", constraint.name, t.name)));
                false
            }
            (Item::Constraint { mut constraint, .. }, Some(t)) => {
                constraint.annotations = annotations.clone();
                t.constraints.push(constraint);
                true
            }
            (Item::ForeignKey { mut fk, implicit, .. }, Some(t)) => {
                if let Some(i) = implicit {
                    fk.name = free_name(t, &i);
                }
                fk.annotations = annotations.clone();
                t.foreign_keys.push(fk);
                true
            }
            (Item::Index { mut index, implicit, .. }, Some(t)) => {
                let taken = |t: &Table, n: &str| t.indexes.iter().any(|i| i.name == n) || t.constraints.iter().any(|c| has_index(c) && c.name == n);
                if taken(t, &index.name) && implicit {
                    // Postgres numbers clashing implicit names: t_a_idx, t_a_idx1, …
                    let base = if index.columns.is_empty() { "expr".to_string() } else { index.columns.join("_") };
                    let name = (1..).map(|n| super::read::object_name(&t.name.name, &base, &format!("idx{n}"))).find(|n| !taken(t, n)).unwrap();
                    if let Ok(def) = super::rewrite::rename_index(&index.definition, &name) {
                        index.name = name;
                        index.definition = def;
                    }
                }
                if taken(t, &index.name) {
                    issues.push(err(&file, line, "duplicate-name", crate::tr!("Nome {} già usato in {}", "Name {} already used in {}", index.name, t.name)));
                    false
                } else {
                    index.annotations = annotations.clone();
                    t.indexes.push(index);
                    true
                }
            }
            (Item::TableComment { comment, .. }, Some(t)) => {
                t.comment = comment;
                t.annotations.extend(annotations.clone());
                true
            }
            (Item::ColumnComment { column, comment, .. }, Some(t)) => match t.columns.iter_mut().find(|c| c.name == column) {
                Some(c) => {
                    c.comment = comment;
                    c.annotations.extend(annotations.clone());
                    true
                }
                None => false,
            },
            (Item::Column { change, .. }, Some(t)) => apply_column_change(t, change, &annotations),
            (Item::Owner { owner, .. }, Some(t)) => {
                t.owner = Some(owner);
                t.annotations.extend(annotations.clone());
                true
            }
            (Item::Opaque { kind, name }, _) => {
                let (kind, name) = match super::comments::parse(&sql).filter(|_| kind == OBJECT_COMMENT) {
                    Some(c) if objects.contains(&(c.kind.to_string(), c.name.clone())) => (c.kind.to_string(), name),
                    Some(_) => ("other".into(), None),
                    None if kind == ROLE_PART => match name.as_ref().and_then(|n| opaque_kinds.get(n)).filter(|k| matches!(k.as_str(), "sequence" | "view")) {
                        Some(k) => (k.clone(), name),
                        None => ("other".into(), None),
                    },
                    None => (kind, name),
                };
                // A part has the kind of what it is a part of, if that is kept as text.
                let (kind, name) = match name.as_ref().filter(|_| kind == "table-part").map(|n| opaque_kinds.get(n).map(String::as_str)) {
                    Some(Some("table")) | None => (kind, name),
                    Some(Some("view")) => ("view".into(), name),
                    Some(_) => ("other".into(), None),
                };
                schema.opaque.push(Opaque { kind, name, sql: sql.clone(), annotations: annotations.clone(), source: Some(file.clone()) });
                true
            }
            _ => false,
        };
        if let (false, Some(kind)) = (attached, target.as_ref().and_then(|t| opaque_kinds.get(t))) {
            let kind = if kind == "table" { "table-part".to_string() } else { kind.clone() };
            schema.opaque.push(Opaque { kind, name: target, sql, annotations, source: Some(file.clone()) });
        } else if !attached {
            let who = target.map(|t| t.to_string()).unwrap_or_default();
            issues.push(err(&file, line, "missing-reference", crate::tr!("Riferimento a un oggetto inesistente: {who}", "Reference to an object that does not exist: {who}")));
            schema.opaque.push(Opaque { kind: "other".into(), name: None, sql, annotations, source: Some(file.clone()) });
        }
    }
    let Schema { tables, opaque, .. } = &mut schema;
    opaque.retain(|o| o.name.is_some() || !o.sql.to_uppercase().contains("USING INDEX") || !key_from_index(tables, &o.sql));
    super::part_comments::resolve(&mut schema);
    (schema, issues)
}

/// `ALTER TABLE … ADD PRIMARY KEY USING INDEX i`: the index becomes that of the key, and takes its name. False
/// when the key would have something that the model does not.
fn key_from_index(tables: &mut std::collections::BTreeMap<QName, Table>, sql: &str) -> bool {
    let mut run = || {
        let NodeEnum::AlterTableStmt(a) = pg_query::parse(sql, 0).ok()?.protobuf.stmts.pop()?.stmt?.node? else { return None };
        let [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] = a.cmds.as_slice() else { return None };
        let Some(NodeEnum::Constraint(c)) = c.def.as_ref()?.node.as_ref() else { return None };
        let t = tables.get_mut(&super::pg::qname(a.relation.as_ref()?))?;
        let at = t.indexes.iter().position(|i| i.name == c.indexname)?;
        let columns = plain_columns(&t.indexes[at].definition).filter(|_| !c.deferrable && !c.initdeferred)?;
        let kind = match ConstrType::try_from(c.contype).ok()? {
            ConstrType::ConstrPrimary => ConstraintKind::PrimaryKey { columns },
            ConstrType::ConstrUnique => ConstraintKind::Unique { columns, nulls_not_distinct: false },
            _ => return None,
        };
        let i = t.indexes.remove(at);
        t.constraints.push(Constraint { native_options: vec![], name: if c.conname.is_empty() { i.name } else { c.conname.clone() }, kind, comment: i.comment, annotations: i.annotations });
        Some(())
    };
    run().is_some()
}

/// The columns of a unique index with nothing else in it.
fn plain_columns(definition: &str) -> Option<Vec<String>> {
    let NodeEnum::IndexStmt(i) = pg_query::parse(definition, 0).ok()?.protobuf.stmts.pop()?.stmt?.node? else { return None };
    let more = !i.unique || i.nulls_not_distinct || i.where_clause.is_some() || !i.index_including_params.is_empty() || !i.options.is_empty() || !i.table_space.is_empty() || !matches!(i.access_method.as_str(), "" | "btree");
    let column = |n: &Node| match &n.node {
        Some(NodeEnum::IndexElem(e)) if !e.name.is_empty() && e.collation.is_empty() && e.opclass.is_empty() && e.ordering <= SortByDir::SortbyAsc as i32 && e.nulls_ordering <= SortByNulls::SortbyNullsDefault as i32 => Some(e.name.clone()),
        _ => None,
    };
    i.index_params.iter().filter(|_| !more).map(column).collect::<Option<Vec<_>>>().filter(|c| !c.is_empty())
}

/// Primary keys and UNIQUE have an index of their own, with their name. The names of checks and foreign keys
/// live apart from those of the indexes: Postgres lets them be equal.
fn has_index(c: &Constraint) -> bool {
    matches!(c.kind, ConstraintKind::PrimaryKey { .. } | ConstraintKind::Unique { .. })
}

/// The name PostgreSQL gives to a constraint of `t` without one.
fn free_name(t: &Table, i: &super::read::Implicit) -> String {
    let taken = |n: &str| t.constraints.iter().any(|c| c.name == n) || t.foreign_keys.iter().any(|f| f.name == n) || t.indexes.iter().any(|x| x.name == n);
    let labels = std::iter::once(i.label.to_string()).chain((1..).map(|n| format!("{}{n}", i.label)));
    labels.map(|l| super::read::object_name(&t.name.name, &i.columns, &l)).find(|n| !taken(n)).unwrap_or_default()
}

fn index_name_clash(t: &Table, c: &Constraint) -> bool {
    has_index(c) && t.indexes.iter().any(|i| i.name == c.name)
}

fn set_not_null(c: &mut Column, valid: bool, not_valid: bool, name: Option<String>) {
    // What makes one valid keeps its name.
    c.not_null_name = name.or(c.not_null_name.take()).filter(|_| valid || not_valid);
    c.not_null = valid;
    c.native_options = if not_valid { vec![super::write::NOT_NULL_NOT_VALID.into()] } else { vec![] };
}

/// Folds an `ALTER TABLE` column change into the table. False when the column does not exist (or
/// already exists, for ADD), so the statement stays opaque and is reported.
fn apply_column_change(t: &mut Table, change: ColumnChange, annotations: &[Annotation]) -> bool {
    let col = |t: &mut Table, name: &str| t.columns.iter().position(|c| c.name == name);
    match change {
        ColumnChange::Add { mut column, constraints, foreign_keys } => {
            if col(t, &column.name).is_some() || constraints.iter().any(|c| index_name_clash(t, c)) {
                return false;
            }
            column.annotations.extend(annotations.iter().cloned());
            t.columns.push(*column);
            t.constraints.extend(constraints);
            t.foreign_keys.extend(foreign_keys);
            true
        }
        ColumnChange::Drop(name) => match col(t, &name) {
            Some(i) => {
                t.columns.remove(i);
                true
            }
            None => false,
        },
        ColumnChange::SetDefault(name, expr) => col(t, &name).map(|i| t.columns[i].default = expr).is_some(),
        ColumnChange::SetNotNull(name, nn) => col(t, &name).map(|i| set_not_null(&mut t.columns[i], nn, false, None)).is_some(),
        ColumnChange::NotNull(name, called) => col(t, &name).map(|i| set_not_null(&mut t.columns[i], true, false, called)).is_some(),
        ColumnChange::NotNullNotValid(name, called) => col(t, &name).map(|i| set_not_null(&mut t.columns[i], false, true, called)).is_some(),
        ColumnChange::SetIdentity(name, i) => col(t, &name).map(|n| t.columns[n].identity = Some(i)).is_some(),
        ColumnChange::SetType(name, ty) => col(t, &name).map(|i| t.columns[i].data_type = ty).is_some(),
    }
}

pub(super) fn err(file: &str, line: u32, code: &str, message: String) -> Issue {
    Issue { severity: Severity::Error, code: code.into(), message, file: Some(file.into()), line: Some(line), object: None, fix: None }
}
