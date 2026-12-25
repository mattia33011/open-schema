//! Model operations, shared by the UI and the MCP `edit` tool (SPEC §3.1). A batch applies to a
//! copy and is committed only if every operation succeeds.

use crate::model::*;
use crate::project::diagram::{Area, Color, Entity, Note, Show};
use crate::project::Diagram;
use crate::sql::rewrite::{canonical_expr, canonical_type, expr_uses_column, index_uses_column, rename_column_in_expr, rename_in_index};
use crate::sql::{assemble, parse_file};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A change to an optional value: set it or clear it. (`Option<Option<T>>` cannot say "clear" in JSON.)
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub enum Edit<T> {
    Set(T),
    Clear,
}

impl<T> Edit<T> {
    fn into_option(self) -> Option<T> {
        match self {
            Edit::Set(v) => Some(v),
            Edit::Clear => None,
        }
    }
}

/// Partial column update: only the fields that are `Some` change.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColumnUpdate {
    pub data_type: Option<String>,
    pub not_null: Option<bool>,
    pub default: Option<Edit<String>>,
    pub identity: Option<Edit<Identity>>,
    pub comment: Option<Edit<String>>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ModelOp {
    CreateTable { table: Table },
    DropTable { table: QName },
    RenameTable { table: QName, new_name: QName },
    AddColumn { table: QName, column: Column, position: Option<u32> },
    AlterColumn { table: QName, column: String, update: ColumnUpdate },
    DropColumn { table: QName, column: String },
    RenameColumn { table: QName, column: String, new_name: String },
    MoveColumn { table: QName, column: String, position: u32 },
    AddConstraint { table: QName, constraint: Constraint },
    DropConstraint { table: QName, name: String },
    AddForeignKey { table: QName, foreign_key: ForeignKey },
    DropForeignKey { table: QName, name: String },
    AddIndex { table: QName, name: String, columns: Vec<String>, unique: bool },
    DropIndex { table: QName, name: String },
    SetComment { table: QName, column: Option<String>, comment: Option<String> },
    SetAnnotations { table: QName, column: Option<String>, annotations: Vec<Annotation> },
    /// Replace a table with the result of parsing `sql` (one `CREATE TABLE` and its statements).
    SetTableSql { table: QName, sql: String },
    /// Adds objects kept as text (views, functions, triggers, types…), e.g. from an import.
    AddObjects { sql: String },
    /// Replaces every statement kept as text of one object (`kind`, `name`) with the statements of
    /// `sql` (Sync from a datasource); empty `sql` removes the object. Kind `table` also covers the
    /// statements of an unmodeled table.
    ReplaceObjects { kind: String, name: QName, sql: String },
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum DiagramOp {
    CreateDiagram { path: String, name: String },
    AddEntities { path: String, entities: Vec<Entity> },
    MoveEntities { path: String, moves: Vec<(String, i32, i32)> },
    /// Arranges every entity in columns: referenced tables left of the tables that point at them.
    AutoLayout { path: String },
    SetEntityColor { path: String, table: String, color: Option<Color> },
    RemoveEntities { path: String, tables: Vec<String> },
    AddNote { path: String, note: Note },
    /// New display name; `new_path` moves the file (another name or folder).
    RenameDiagram { path: String, name: String, new_path: Option<String> },
    DeleteDiagram { path: String },
    SetShow { path: String, show: Show },
    /// Columns shown for one entity; `None` shows them all.
    SetEntityColumns { path: String, table: String, columns: Option<Vec<String>> },
    AddArea { path: String, area: Area },
    /// Replaces the area called `name` (which may get a new name).
    UpdateArea { path: String, name: String, area: Area },
    RemoveArea { path: String, name: String },
    UpdateNote { path: String, index: u32, note: Note },
    RemoveNote { path: String, index: u32 },
}

/// Everything an edit can touch: the tables, the objects kept as text and the diagrams.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub tables: BTreeMap<QName, Table>,
    pub opaque: Vec<Opaque>,
    pub diagrams: BTreeMap<String, Diagram>,
}

/// Kinds `AddObjects` accepts: whole objects, never tables or loose statements.
const OBJECT_KINDS: [&str; 6] = ["view", "function", "trigger", "type", "sequence", "extension"];

type R = Result<(), String>;

fn table<'a>(s: &'a mut State, q: &QName) -> Result<&'a mut Table, String> {
    s.tables.get_mut(q).ok_or_else(|| crate::tr!("Tabella {q} inesistente", "Table {q} does not exist"))
}

fn column_index(t: &Table, c: &str) -> Result<usize, String> {
    t.columns.iter().position(|x| x.name == c).ok_or_else(|| crate::tr!("Colonna {}.{c} inesistente", "Column {}.{c} does not exist", t.name))
}

fn check_name(name: &str) -> R {
    if name.is_empty() || name.len() > 63 || name.contains('\0') {
        Err(crate::tr!("Nome non valido: {name:?} (1-63 byte)", "Invalid name: {name:?} (1-63 bytes)"))
    } else {
        Ok(())
    }
}

/// Names of constraints and indexes share one namespace per schema in Postgres; checked per table.
fn name_taken(t: &Table, name: &str) -> bool {
    t.constraints.iter().any(|c| c.name == name) || t.foreign_keys.iter().any(|f| f.name == name) || t.indexes.iter().any(|i| i.name == name)
}

fn canonical_column(mut c: Column) -> Result<Column, String> {
    check_name(&c.name)?;
    c.data_type = canonical_type(&c.data_type)?;
    c.default = c.default.as_deref().map(canonical_expr).transpose()?;
    if let Some(g) = c.generated.as_mut() {
        g.expr = canonical_expr(&g.expr)?;
    }
    if c.identity.is_some() && (c.default.is_some() || c.generated.is_some()) {
        return Err(crate::tr!("{}: IDENTITY non può avere DEFAULT o GENERATED", "{}: IDENTITY cannot have DEFAULT or GENERATED", c.name));
    }
    Ok(c)
}

fn prior(old: &str) -> Annotation {
    Annotation::new(format!("@prior {old}"))
}

/// Adds `@prior old` as the most recent entry, unless the object is being renamed back to a name it
/// already had (then that entry and the newer ones are dropped).
fn record_rename(annotations: &mut Vec<Annotation>, old: &str, new: &str) {
    if let Some(i) = annotations.iter().position(|a| a.key() == Some("prior") && a.value() == new) {
        let first_prior = annotations.iter().position(|a| a.key() == Some("prior")).unwrap_or(i);
        annotations.drain(first_prior..=i);
        return;
    }
    let at = annotations.iter().position(|a| a.key() == Some("prior")).unwrap_or(annotations.len());
    annotations.insert(at, prior(old));
}

fn check_columns(t: &Table, cols: &[String]) -> R {
    if cols.is_empty() {
        return Err(crate::lang::pick("Serve almeno una colonna", "At least one column is needed").into());
    }
    cols.iter().try_for_each(|c| column_index(t, c).map(|_| ()))
}

pub fn apply_model_op(s: &mut State, op: ModelOp) -> R {
    match op {
        ModelOp::CreateTable { table: mut t } => {
            check_name(&t.name.schema)?;
            check_name(&t.name.name)?;
            if s.tables.contains_key(&t.name) {
                return Err(crate::tr!("La tabella {} esiste già", "The table {} already exists", t.name));
            }
            t.columns = t.columns.into_iter().map(canonical_column).collect::<Result<_, _>>()?;
            s.tables.insert(t.name.clone(), t);
        }
        ModelOp::DropTable { table: q } => {
            s.tables.remove(&q).ok_or_else(|| crate::tr!("Tabella {q} inesistente", "Table {q} does not exist"))?;
            for t in s.tables.values_mut() {
                t.foreign_keys.retain(|f| f.ref_table != q);
            }
            let r = q.to_string();
            for d in s.diagrams.values_mut() {
                d.entities.retain(|e| e.table != r);
                d.areas.iter_mut().for_each(|a| a.tables.retain(|t| *t != r));
            }
        }
        ModelOp::RenameTable { table: q, new_name } => {
            check_name(&new_name.schema)?;
            check_name(&new_name.name)?;
            if s.tables.contains_key(&new_name) {
                return Err(crate::tr!("La tabella {new_name} esiste già", "The table {new_name} already exists"));
            }
            let mut t = s.tables.remove(&q).ok_or_else(|| crate::tr!("Tabella {q} inesistente", "Table {q} does not exist"))?;
            if q.schema == new_name.schema {
                record_rename(&mut t.annotations, &q.name, &new_name.name);
            }
            t.indexes.iter_mut().try_for_each(|i| rename_in_index(&i.definition, Some(&new_name), None).map(|d| i.definition = d))?;
            t.name = new_name.clone();
            for f in t.foreign_keys.iter_mut().filter(|f| f.ref_table == q) {
                f.ref_table = new_name.clone(); // self reference
            }
            s.tables.insert(new_name.clone(), t);
            for other in s.tables.values_mut() {
                for f in other.foreign_keys.iter_mut().filter(|f| f.ref_table == q) {
                    f.ref_table = new_name.clone();
                }
            }
            let (old, new) = (q.to_string(), new_name.to_string());
            for d in s.diagrams.values_mut() {
                d.entities.iter_mut().filter(|e| e.table == old).for_each(|e| e.table = new.clone());
                d.notes.iter_mut().filter(|n| n.attach.as_deref() == Some(&old)).for_each(|n| n.attach = Some(new.clone()));
                d.areas.iter_mut().flat_map(|a| a.tables.iter_mut()).filter(|t| **t == old).for_each(|t| *t = new.clone());
            }
        }
        ModelOp::AddColumn { table: q, column, position } => {
            let c = canonical_column(column)?;
            let t = table(s, &q)?;
            if t.columns.iter().any(|x| x.name == c.name) {
                return Err(crate::tr!("La colonna {} esiste già", "The column {} already exists", c.name));
            }
            let at = position.map_or(t.columns.len(), |p| p as usize).min(t.columns.len());
            t.columns.insert(at, c);
        }
        ModelOp::AlterColumn { table: q, column, update } => {
            let t = table(s, &q)?;
            let i = column_index(t, &column)?;
            let mut c = t.columns[i].clone();
            if let Some(ty) = update.data_type {
                c.data_type = ty;
            }
            if let Some(nn) = update.not_null {
                c.not_null = nn;
            }
            if let Some(d) = update.default {
                c.default = d.into_option();
            }
            if let Some(id) = update.identity {
                c.identity = id.into_option();
            }
            if let Some(cm) = update.comment {
                c.comment = cm.into_option().filter(|c| !c.is_empty());
            }
            t.columns[i] = canonical_column(c)?;
        }
        ModelOp::DropColumn { table: q, column } => {
            let t = table(s, &q)?;
            let i = column_index(t, &column)?;
            t.columns.remove(i);
            let uses = |cols: &[String]| cols.contains(&column);
            // As Postgres does: constraints and indexes involving the column go with it.
            t.constraints.retain(|c| match &c.kind {
                ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } => !uses(columns),
                ConstraintKind::Check { expr } => !expr_uses_column(expr, &column),
            });
            t.foreign_keys.retain(|f| !uses(&f.columns));
            t.indexes.retain(|ix| !uses(&ix.columns) && !index_uses_column(&ix.definition, &column));
            if t.columns.iter().any(|c| c.generated.as_ref().is_some_and(|g| expr_uses_column(&g.expr, &column))) {
                return Err(crate::tr!("La colonna {column} è usata da una colonna generata: elimina prima quella", "The column {column} is used by a generated column: delete that one first"));
            }
            let r = q.to_string();
            for other in s.tables.values_mut() {
                other.foreign_keys.retain(|f| !(f.ref_table.to_string() == r && f.ref_columns.contains(&column)));
            }
            for d in s.diagrams.values_mut() {
                for e in d.entities.iter_mut().filter(|e| e.table == r) {
                    if let Some(cols) = e.columns.as_mut() {
                        cols.retain(|c| *c != column);
                    }
                }
            }
        }
        ModelOp::RenameColumn { table: q, column, new_name } => {
            check_name(&new_name)?;
            let t = table(s, &q)?;
            let i = column_index(t, &column)?;
            if t.columns.iter().any(|c| c.name == new_name) {
                return Err(crate::tr!("La colonna {new_name} esiste già", "The column {new_name} already exists"));
            }
            let ren = |v: &mut Vec<String>| v.iter_mut().filter(|c| **c == column).for_each(|c| *c = new_name.clone());
            record_rename(&mut t.columns[i].annotations, &column, &new_name);
            t.columns[i].name = new_name.clone();
            for c in t.columns.iter_mut() {
                if let Some(g) = c.generated.as_mut() {
                    g.expr = rename_column_in_expr(&g.expr, &column, &new_name)?;
                }
            }
            for c in t.constraints.iter_mut() {
                match &mut c.kind {
                    ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } => ren(columns),
                    ConstraintKind::Check { expr } => *expr = rename_column_in_expr(expr, &column, &new_name)?,
                }
            }
            for f in t.foreign_keys.iter_mut() {
                ren(&mut f.columns);
                if f.ref_table == q {
                    ren(&mut f.ref_columns);
                }
            }
            for ix in t.indexes.iter_mut() {
                ix.definition = rename_in_index(&ix.definition, None, Some((&column, &new_name)))?;
                ren(&mut ix.columns);
            }
            for other in s.tables.values_mut().filter(|o| o.name != q) {
                other.foreign_keys.iter_mut().filter(|f| f.ref_table == q).for_each(|f| ren(&mut f.ref_columns));
            }
            let r = q.to_string();
            for d in s.diagrams.values_mut() {
                for e in d.entities.iter_mut().filter(|e| e.table == r) {
                    if let Some(cols) = e.columns.as_mut() {
                        ren(cols);
                    }
                }
            }
        }
        ModelOp::MoveColumn { table: q, column, position } => {
            let t = table(s, &q)?;
            let i = column_index(t, &column)?;
            let c = t.columns.remove(i);
            let at = (position as usize).min(t.columns.len());
            t.columns.insert(at, c);
        }
        ModelOp::AddConstraint { table: q, mut constraint } => {
            check_name(&constraint.name)?;
            let t = table(s, &q)?;
            if name_taken(t, &constraint.name) {
                return Err(crate::tr!("Il nome {} è già usato", "The name {} is already used", constraint.name));
            }
            match &mut constraint.kind {
                ConstraintKind::PrimaryKey { columns } => {
                    if t.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PrimaryKey { .. })) {
                        return Err(crate::tr!("{} ha già una chiave primaria", "{} already has a primary key", t.name));
                    }
                    check_columns(t, columns)?
                }
                ConstraintKind::Unique { columns, .. } => check_columns(t, columns)?,
                ConstraintKind::Check { expr } => *expr = canonical_expr(expr)?,
            }
            t.constraints.push(constraint);
        }
        ModelOp::DropConstraint { table: q, name } => {
            let t = table(s, &q)?;
            let n = t.constraints.len();
            t.constraints.retain(|c| c.name != name);
            if t.constraints.len() == n {
                return Err(crate::tr!("Vincolo {name} inesistente", "Constraint {name} does not exist"));
            }
        }
        ModelOp::AddForeignKey { table: q, foreign_key: fk } => {
            check_name(&fk.name)?;
            let target = s.tables.get(&fk.ref_table).ok_or_else(|| crate::tr!("Tabella referenziata {} inesistente", "Referenced table {} does not exist", fk.ref_table))?.clone();
            if !fk.ref_columns.is_empty() {
                check_columns(&target, &fk.ref_columns)?;
                if fk.ref_columns.len() != fk.columns.len() {
                    return Err(crate::lang::pick("Colonne della FK e colonne referenziate in numero diverso", "The FK columns and the referenced columns differ in number").into());
                }
            }
            let t = table(s, &q)?;
            check_columns(t, &fk.columns)?;
            if name_taken(t, &fk.name) {
                return Err(crate::tr!("Il nome {} è già usato", "The name {} is already used", fk.name));
            }
            t.foreign_keys.push(fk);
        }
        ModelOp::DropForeignKey { table: q, name } => {
            let t = table(s, &q)?;
            let n = t.foreign_keys.len();
            t.foreign_keys.retain(|f| f.name != name);
            if t.foreign_keys.len() == n {
                return Err(crate::tr!("FK {name} inesistente", "FK {name} does not exist"));
            }
        }
        ModelOp::AddIndex { table: q, name, columns, unique } => {
            check_name(&name)?;
            let t = table(s, &q)?;
            check_columns(t, &columns)?;
            if name_taken(t, &name) {
                return Err(crate::tr!("Il nome {name} è già usato", "The name {name} is already used"));
            }
            use crate::sql::pg::{quote_ident, quote_list, quote_qname};
            let sql = format!("CREATE {}INDEX {} ON {} ({})", if unique { "UNIQUE " } else { "" }, quote_ident(&name), quote_qname(&q), quote_list(&columns));
            let (stmts, _) = parse_file(&sql)?;
            match stmts.into_iter().next().map(|s| s.item) {
                Some(crate::sql::read::Item::Index { index, .. }) => t.indexes.push(index),
                _ => return Err(crate::lang::pick("indice non valido", "invalid index").into()),
            }
        }
        ModelOp::DropIndex { table: q, name } => {
            let t = table(s, &q)?;
            let n = t.indexes.len();
            t.indexes.retain(|i| i.name != name);
            if t.indexes.len() == n {
                return Err(crate::tr!("Indice {name} inesistente", "Index {name} does not exist"));
            }
        }
        ModelOp::SetComment { table: q, column, comment } => {
            let t = table(s, &q)?;
            let comment = comment.filter(|c| !c.is_empty());
            match column {
                Some(c) => {
                    let i = column_index(t, &c)?;
                    t.columns[i].comment = comment;
                }
                None => t.comment = comment,
            }
        }
        ModelOp::SetAnnotations { table: q, column, annotations } => {
            if annotations.iter().any(|a| a.raw.contains('\n')) {
                return Err(crate::lang::pick("Un'Annotazione sta su una riga sola", "An Annotation stays on a single line").into());
            }
            let t = table(s, &q)?;
            match column {
                Some(c) => {
                    let i = column_index(t, &c)?;
                    t.columns[i].annotations = annotations;
                }
                None => t.annotations = annotations,
            }
        }
        ModelOp::SetTableSql { table: q, sql } => {
            let (stmts, _) = parse_file(&sql)?;
            let (schema, issues) = assemble(vec![("edit.sql".into(), stmts)]);
            if let Some(i) = issues.iter().find(|i| i.severity == Severity::Error) {
                return Err(i.message.clone());
            }
            if !schema.opaque.is_empty() || schema.tables.len() != 1 {
                return Err(crate::lang::pick("Serve esattamente una CREATE TABLE con i suoi vincoli, indici e commenti", "Exactly one CREATE TABLE is needed, with its constraints, indexes and comments").into());
            }
            let t = schema.tables.into_values().next().unwrap();
            if t.name != q {
                return Err(crate::tr!("Il testo definisce {} invece di {q}", "The text defines {} instead of {q}", t.name));
            }
            if !s.tables.contains_key(&q) {
                return Err(crate::tr!("Tabella {q} inesistente", "Table {q} does not exist"));
            }
            s.tables.insert(q, t);
        }
        ModelOp::AddObjects { sql } => {
            let (stmts, _) = parse_file(&sql)?;
            let (schema, issues) = assemble(vec![("objects.sql".into(), stmts)]);
            if let Some(i) = issues.iter().find(|i| i.severity == Severity::Error) {
                return Err(i.message.clone());
            }
            if !schema.tables.is_empty() || schema.opaque.is_empty() {
                return Err(crate::lang::pick("Servono viste, funzioni, trigger o tipi, senza tabelle", "Views, functions, triggers or types are needed, without tables").into());
            }
            for mut o in schema.opaque {
                if !OBJECT_KINDS.contains(&o.kind.as_str()) || o.name.is_none() {
                    return Err(crate::tr!("Istruzione non ammessa qui: {}", "Statement not allowed here: {}", o.sql.lines().next().unwrap_or("")));
                }
                // Functions may be overloaded and triggers live on their table: only views, types,
                // sequences and extensions must have a new name.
                let unique = matches!(o.kind.as_str(), "view" | "type" | "sequence" | "extension");
                if unique && s.opaque.iter().any(|x| x.kind == o.kind && x.name == o.name) {
                    return Err(crate::tr!("{} esiste già", "{} already exists", o.name.as_ref().map(|n| n.to_string()).unwrap_or_default()));
                }
                o.source = None;
                s.opaque.push(o);
            }
        }
        ModelOp::ReplaceObjects { kind, name, sql } => {
            let same_kind = |k: &str| k == kind || (kind == "table" && k == "table-part");
            let mut new = vec![];
            if !sql.trim().is_empty() {
                let (stmts, _) = parse_file(&sql)?;
                let (schema, issues) = assemble(vec![("objects.sql".into(), stmts)]);
                if let Some(i) = issues.iter().find(|i| i.severity == Severity::Error) {
                    return Err(i.message.clone());
                }
                // An unmodeled table may be read back as a modeled one: only the object itself is allowed.
                if !schema.tables.is_empty() {
                    return Err(crate::tr!("{name}: atteso un oggetto {kind}, trovata una tabella", "{name}: expected a {kind}, found a table"));
                }
                for mut o in schema.opaque {
                    if !same_kind(&o.kind) || o.name.as_ref() != Some(&name) {
                        return Err(crate::tr!("Istruzione non ammessa per {kind} {name}: {}", "Statement not allowed for {kind} {name}: {}", o.sql.lines().next().unwrap_or("")));
                    }
                    o.source = None;
                    new.push(o);
                }
            }
            // GRANTs the compare does not manage (columns, WITH GRANT OPTION, REVOKE) stay as written.
            let managed = |o: &Opaque| kind != "grant" || crate::compare::grants::parse(&o.sql).is_some();
            s.opaque.retain(|o| !(same_kind(&o.kind) && o.name.as_ref() == Some(&name) && managed(o)));
            s.opaque.extend(new);
        }
    }
    Ok(())
}

/// A diagram path: under `diagrams/`, plain segments of a safe charset, `.yaml`, free ignoring case
/// (`except`: the diagram being moved).
fn free_diagram_path(s: &State, path: &str, except: Option<&str>) -> R {
    let ok = path.strip_prefix("diagrams/").and_then(|p| p.strip_suffix(".yaml")).is_some_and(|p| {
        p.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != ".." && seg.chars().all(|c| c.is_ascii_alphanumeric() || "-_.%".contains(c)))
    });
    if !ok {
        return Err(crate::tr!("Percorso di diagramma non valido: {path}", "Invalid diagram path: {path}"));
    }
    if s.diagrams.keys().any(|k| Some(k.as_str()) != except && k.eq_ignore_ascii_case(path)) {
        return Err(crate::tr!("Il diagramma {path} esiste già", "The diagram {path} already exists"));
    }
    Ok(())
}

/// A named area of tables that are on the diagram (an area of absent tables could not be seen).
fn check_area(a: &Area, d: &Diagram) -> R {
    if a.name.trim().is_empty() || a.name.contains('\0') {
        return Err(crate::lang::pick("Il nome dell'area non può essere vuoto", "The area name cannot be empty").into());
    }
    if let Some(t) = a.tables.iter().find(|t| !d.entities.iter().any(|e| e.table == **t)) {
        return Err(crate::tr!("{t} non è nel diagramma", "{t} is not in the diagram"));
    }
    Ok(())
}

fn diagram<'a>(s: &'a mut State, path: &str) -> Result<&'a mut Diagram, String> {
    s.diagrams.get_mut(path).ok_or_else(|| crate::tr!("Diagramma {path} inesistente", "Diagram {path} does not exist"))
}

pub fn apply_diagram_op(s: &mut State, op: DiagramOp) -> R {
    match op {
        DiagramOp::CreateDiagram { path, name } => {
            free_diagram_path(s, &path, None)?;
            s.diagrams.insert(path, Diagram::new(name));
        }
        DiagramOp::RenameDiagram { path, name, new_path } => {
            if name.trim().is_empty() {
                return Err(crate::lang::pick("Il nome del diagramma non può essere vuoto", "The diagram name cannot be empty").into());
            }
            let mut d = s.diagrams.remove(&path).ok_or_else(|| crate::tr!("Diagramma {path} inesistente", "Diagram {path} does not exist"))?;
            let to = new_path.unwrap_or_else(|| path.clone());
            if let Err(e) = free_diagram_path(s, &to, Some(&path)) {
                s.diagrams.insert(path, d);
                return Err(e);
            }
            d.name = name;
            s.diagrams.insert(to, d);
        }
        DiagramOp::DeleteDiagram { path } => {
            s.diagrams.remove(&path).ok_or_else(|| crate::tr!("Diagramma {path} inesistente", "Diagram {path} does not exist"))?;
        }
        DiagramOp::SetShow { path, show } => diagram(s, &path)?.show = show,
        DiagramOp::SetEntityColumns { path, table: t, columns } => {
            let d = diagram(s, &path)?;
            d.entities.iter_mut().find(|e| e.table == t).ok_or_else(|| crate::tr!("{t} non è nel diagramma", "{t} is not in the diagram"))?.columns = columns;
        }
        DiagramOp::AddArea { path, area } => {
            let d = diagram(s, &path)?;
            check_area(&area, d)?;
            if d.areas.iter().any(|a| a.name == area.name) {
                return Err(crate::tr!("L'area {} esiste già", "The area {} already exists", area.name));
            }
            d.areas.push(area);
        }
        DiagramOp::UpdateArea { path, name, area } => {
            let d = diagram(s, &path)?;
            check_area(&area, d)?;
            if area.name != name && d.areas.iter().any(|a| a.name == area.name) {
                return Err(crate::tr!("L'area {} esiste già", "The area {} already exists", area.name));
            }
            *d.areas.iter_mut().find(|a| a.name == name).ok_or_else(|| crate::tr!("Area {name} inesistente", "Area {name} does not exist"))? = area;
        }
        DiagramOp::RemoveArea { path, name } => {
            let d = diagram(s, &path)?;
            let i = d.areas.iter().position(|a| a.name == name).ok_or_else(|| crate::tr!("Area {name} inesistente", "Area {name} does not exist"))?;
            d.areas.remove(i);
        }
        DiagramOp::UpdateNote { path, index, note } => {
            *diagram(s, &path)?.notes.get_mut(index as usize).ok_or(crate::lang::pick("Nota inesistente", "The note does not exist"))? = note;
        }
        DiagramOp::RemoveNote { path, index } => {
            let d = diagram(s, &path)?;
            if index as usize >= d.notes.len() {
                return Err(crate::lang::pick("Nota inesistente", "The note does not exist").into());
            }
            d.notes.remove(index as usize);
        }
        DiagramOp::AddEntities { path, entities } => {
            let d = diagram(s, &path)?;
            for e in entities {
                if d.entities.iter().any(|x| x.table == e.table) {
                    return Err(crate::tr!("{} è già nel diagramma", "{} is already in the diagram", e.table));
                }
                d.entities.push(e);
            }
        }
        DiagramOp::MoveEntities { path, moves } => {
            let d = diagram(s, &path)?;
            for (t, x, y) in moves {
                let e = d.entities.iter_mut().find(|e| e.table == t).ok_or_else(|| crate::tr!("{t} non è nel diagramma", "{t} is not in the diagram"))?;
                (e.x, e.y) = (x, y);
            }
        }
        DiagramOp::AutoLayout { path } => {
            let tables = s.tables.clone();
            let d = diagram(s, &path)?;
            let on: BTreeMap<String, &Table> = d.entities.iter().filter_map(|e| tables.values().find(|t| t.name.to_string() == e.table).map(|t| (e.table.clone(), t))).collect();
            // Rank = longest FK chain to a table on the diagram; capped so cycles end.
            let mut rank: BTreeMap<String, usize> = d.entities.iter().map(|e| (e.table.clone(), 0)).collect();
            for _ in 0..d.entities.len() {
                let mut changed = false;
                for (k, t) in &on {
                    let r = t.foreign_keys.iter().filter_map(|f| rank.get(&f.ref_table.to_string()).filter(|_| f.ref_table.to_string() != *k)).map(|r| r + 1).max().unwrap_or(0).min(d.entities.len());
                    if rank[k] < r {
                        rank.insert(k.clone(), r);
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
            let mut next_y: BTreeMap<usize, i32> = BTreeMap::new();
            for e in &mut d.entities {
                let r = rank[&e.table];
                let rows = e.columns.as_ref().map_or_else(|| on.get(&e.table).map_or(4, |t| t.columns.len()), Vec::len) as i32;
                let y = next_y.entry(r).or_insert(0);
                (e.x, e.y) = (r as i32 * 320, *y);
                // Header and rows, plus a gap that survives a column or two added later.
                *y += 100 + rows * 22;
            }
        }
        DiagramOp::SetEntityColor { path, table: t, color } => {
            let d = diagram(s, &path)?;
            d.entities.iter_mut().find(|e| e.table == t).ok_or_else(|| crate::tr!("{t} non è nel diagramma", "{t} is not in the diagram"))?.color = color;
        }
        DiagramOp::RemoveEntities { path, tables } => {
            let d = diagram(s, &path)?;
            d.entities.retain(|e| !tables.contains(&e.table));
            // An area keeps only tables that are still on the diagram.
            d.areas.iter_mut().for_each(|a| a.tables.retain(|t| !tables.contains(t)));
        }
        DiagramOp::AddNote { path, note } => diagram(s, &path)?.notes.push(note),
    }
    Ok(())
}
