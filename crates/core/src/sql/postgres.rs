//! PostgreSQL's [`Language`]: the functions of the modules beside this one.

use super::language::Language;
use super::read::{Item, Stmt};
use super::{pg, rewrite, write};
use crate::model::*;

pub struct Postgres;

impl Language for Postgres {
    fn parse(&self, text: &str) -> Result<(Vec<Stmt>, Vec<Issue>), String> {
        super::parse_file(text)
    }

    fn assemble(&self, files: Vec<(String, Vec<Stmt>)>) -> (Schema, Vec<Issue>) {
        super::assemble(files)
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

    fn write_foreign_key(&self, table: &QName, fk: &ForeignKey) -> String {
        write::fk_statement(table, fk)
    }

    fn new_index(&self, table: &QName, name: &str, columns: &[String], unique: bool) -> Result<Index, String> {
        let sql = format!("CREATE {}INDEX {} ON {} ({})", if unique { "UNIQUE " } else { "" }, pg::quote_ident(name), pg::quote_qname(table), pg::quote_list(columns));
        match self.parse(&sql)?.0.into_iter().next().map(|s| s.item) {
            Some(Item::Index { index, .. }) => Ok(index),
            _ => Err(crate::lang::pick("indice non valido", "invalid index").into()),
        }
    }

    fn check_name(&self, name: &str) -> Result<(), String> {
        if name.is_empty() || name.len() > 63 || name.contains('\0') {
            Err(crate::tr!("Nome non valido: {name:?} (1-63 byte)", "Invalid name: {name:?} (1-63 bytes)"))
        } else {
            Ok(())
        }
    }

    fn quote(&self, name: &str) -> String {
        pg::quote_ident(name)
    }

    fn normalize_type(&self, t: &str) -> Result<String, String> {
        rewrite::canonical_type(t)
    }

    fn normalize_expr(&self, e: &str) -> Result<String, String> {
        rewrite::canonical_expr(e)
    }

    fn rename_column_in_expr(&self, expr: &str, old: &str, new: &str) -> Result<String, String> {
        rewrite::rename_column_in_expr(expr, old, new)
    }

    fn rename_column_in_index(&self, definition: &str, old: &str, new: &str) -> Result<String, String> {
        rewrite::rename_in_index(definition, None, Some((old, new)))
    }

    fn rename_table_in_index(&self, definition: &str, table: &QName) -> Result<String, String> {
        rewrite::rename_in_index(definition, Some(table), None)
    }

    fn expr_uses_column(&self, expr: &str, column: &str) -> bool {
        rewrite::expr_uses_column(expr, column)
    }

    fn index_uses_column(&self, definition: &str, column: &str) -> bool {
        rewrite::index_uses_column(definition, column)
    }
}
