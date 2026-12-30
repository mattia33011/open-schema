//! SQLite's [`Language`]: files are read with `syntaqlite` and written from the model.

mod check;
mod compare;
mod names;
mod plan;
mod read;
mod data;
mod rebuild;
mod tokens;
mod write;

use super::assemble::err;
use super::read::{Item, Stmt};
use super::language::TextFacts;
use super::Language;
use crate::dialect::Dialect;
use crate::model::*;
use read::spell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub struct Sqlite;

impl Language for Sqlite {
    fn parse(&self, text: &str) -> Result<(Vec<Stmt>, Vec<Issue>), String> {
        read::parse(text)
    }

    /// Names are the same whatever the case of their letters: a reference takes the spelling of what it names.
    fn assemble(&self, files: Vec<(String, Vec<Stmt>)>) -> (Schema, Vec<Issue>) {
        let mut schema = Schema { dialect: Dialect::Sqlite, ..Schema::default() };
        let (mut issues, mut indexes, mut taken) = (vec![], vec![], BTreeSet::new());
        for (file, stmts) in files {
            for Stmt { item, sql, annotations, line } in stmts {
                let mut text = |kind: &str, name, annotations| schema.opaque.push(Opaque { kind: kind.into(), name, sql: sql.clone(), annotations, source: Some(file.clone()) });
                match item {
                    Item::Table(t) if taken.insert(t.name.name.to_ascii_lowercase()) => {
                        schema.table_sources.insert(t.name.clone(), file.clone());
                        schema.tables.insert(t.name.clone(), t);
                    }
                    Item::Table(t) => {
                        issues.push(err(&file, line, "duplicate-name", crate::tr!("Tabella {} definita più volte", "Table {} defined more than once", t.name)));
                        // Its text has the annotations inside it, not the ones above.
                        text("table", Some(t.name), t.annotations);
                    }
                    Item::Index { table, index, .. } => indexes.push((file.clone(), line, sql, table, Index { annotations, ..index })),
                    Item::Opaque { kind, name } => text(&kind, name, annotations),
                    _ => unreachable!("not read from SQLite files"),
                }
            }
        }
        let tables: Vec<String> = schema.tables.keys().map(|q| q.name.clone()).collect();
        let columns: BTreeMap<QName, Vec<String>> = schema.tables.iter().map(|(q, t)| (q.clone(), t.columns.iter().map(|c| c.name.clone()).collect())).collect();
        for fk in schema.tables.values_mut().flat_map(|t| &mut t.foreign_keys) {
            spell(&mut fk.ref_table.name, &tables);
            let of = columns.get(&fk.ref_table).map_or(&[][..], Vec::as_slice);
            fk.ref_columns.iter_mut().for_each(|c| spell(c, of));
        }
        let texts: Vec<String> = schema.opaque.iter().filter(|o| o.kind == "table").filter_map(|o| Some(o.name.as_ref()?.name.clone())).collect();
        for o in schema.opaque.iter_mut().filter(|o| o.kind == "trigger") {
            o.name.iter_mut().for_each(|q| spell(&mut q.name, &tables));
        }
        let mut taken = BTreeSet::new();
        for (file, line, sql, mut table, mut index) in indexes {
            spell(&mut table.name, &tables);
            let (kind, name) = match schema.tables.get_mut(&table) {
                Some(t) if taken.insert(index.name.to_ascii_lowercase()) => {
                    index.columns.iter_mut().for_each(|c| spell(c, &columns[&table]));
                    index.definition = names::rename_table_in_index(&index.definition, &table.name).unwrap_or(index.definition);
                    t.indexes.push(index);
                    continue;
                }
                Some(_) => {
                    issues.push(err(&file, line, "duplicate-name", crate::tr!("Nome {} già usato in {}", "Name {} already used in {}", index.name, table)));
                    ("other", None)
                }
                None => {
                    spell(&mut table.name, &texts);
                    if texts.contains(&table.name) {
                        ("table-part", Some(table))
                    } else {
                        issues.push(err(&file, line, "missing-reference", crate::tr!("Riferimento a un oggetto inesistente: {who}", "Reference to an object that does not exist: {who}", who = table)));
                        ("other", None)
                    }
                }
            };
            schema.opaque.push(Opaque { kind: kind.into(), name, sql, annotations: index.annotations, source: Some(file) });
        }
        (schema, issues)
    }

    fn write_table(&self, t: &Table) -> String {
        write::write_table(t)
    }

    fn write_opaque(&self, o: &Opaque) -> String {
        write::write_opaque(o)
    }

    fn write_column(&self, c: &Column) -> String {
        write::column_line(c)
    }

    fn write_constraint(&self, c: &Constraint) -> String {
        write::constraint_line(c)
    }

    /// As it is inside its table: SQLite cannot add one later.
    fn write_foreign_key(&self, _table: &QName, fk: &ForeignKey) -> String {
        write::foreign_key_line(fk)
    }

    fn new_index(&self, table: &QName, name: &str, columns: &[String], unique: bool) -> Result<Index, String> {
        let sql = format!("CREATE {}INDEX {} ON {} ({})", if unique { "UNIQUE " } else { "" }, names::quote(name), names::quote(&table.name), names::quote_list(columns));
        match self.parse(&sql)?.0.pop().map(|s| s.item) {
            Some(Item::Index { index, .. }) => Ok(index),
            _ => Err(crate::lang::pick("indice non valido", "invalid index").into()),
        }
    }

    fn check_name(&self, name: &str) -> Result<(), String> {
        if name.is_empty() || name.contains('\0') { Err(crate::tr!("Nome non valido: {name:?}", "Invalid name: {name:?}")) } else { Ok(()) }
    }

    fn same_name(&self, a: &QName, b: &QName) -> bool {
        a.schema == b.schema && a.name.eq_ignore_ascii_case(&b.name)
    }

    fn refused(&self, tables: &BTreeMap<QName, Table>, texts: &[Opaque]) -> BTreeSet<String> {
        check::refused(tables, texts)
    }

    fn quote(&self, name: &str) -> String {
        names::quote(name)
    }

    fn normalize_type(&self, t: &str) -> Result<String, String> {
        names::normalize_type(t)
    }

    fn normalize_expr(&self, e: &str) -> Result<String, String> {
        names::normalize_expr(e)
    }

    fn rename_column_in_expr(&self, expr: &str, old: &str, new: &str) -> Result<String, String> {
        names::rename_column_in_expr(expr, old, new)
    }

    fn rename_column_in_index(&self, definition: &str, old: &str, new: &str) -> Result<String, String> {
        names::rename_column_in_index(definition, old, new)
    }

    fn rename_table_in_index(&self, definition: &str, table: &QName) -> Result<String, String> {
        names::rename_table_in_index(definition, &table.name)
    }

    fn expr_uses_column(&self, expr: &str, column: &str) -> bool {
        names::expr_uses_column(expr, column)
    }

    fn index_uses_column(&self, definition: &str, column: &str) -> bool {
        names::index_uses_column(definition, column)
    }

    fn facts(&self, sql: &str) -> Arc<TextFacts> {
        Arc::new(compare::facts(sql))
    }
}
