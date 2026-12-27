//! The language side of a dialect: everything about its SQL that needs no database.

use super::read::Stmt;
use crate::dialect::Dialect;
use crate::model::*;

/// How a dialect reads and writes its schema files. Types and expressions go in and out as text of
/// the dialect itself.
pub trait Language: Sync {
    /// The statements of one file, and what is wrong in it. An error means the file is not valid.
    fn parse(&self, text: &str) -> Result<(Vec<Stmt>, Vec<Issue>), String>;

    /// The statements of every file (path, statements) as one [`Schema`], which carries this dialect.
    fn assemble(&self, files: Vec<(String, Vec<Stmt>)>) -> (Schema, Vec<Issue>);

    /// One text on its own; `file` is the path its issues and objects name.
    fn read(&self, file: &str, text: &str) -> Result<(Schema, Vec<Issue>), String> {
        Ok(self.assemble(vec![(file.to_string(), self.parse(text)?.0)]))
    }

    /// The whole canonical file content for one table.
    fn write_table(&self, t: &Table) -> String;
    /// An object kept as text, with its annotations.
    fn write_opaque(&self, o: &Opaque) -> String;
    fn write_column(&self, c: &Column) -> String;
    fn write_constraint(&self, c: &Constraint) -> String;
    /// The foreign key of `table`, without the trailing `;`.
    fn write_foreign_key(&self, table: &QName, fk: &ForeignKey) -> String;
    /// An index on plain columns, as reading its statement would give it.
    fn new_index(&self, table: &QName, name: &str, columns: &[String], unique: bool) -> Result<Index, String>;

    /// Whether an object may have this name: the error says what is allowed.
    fn check_name(&self, name: &str) -> Result<(), String>;
    /// The name, quoted only when it needs to be.
    fn quote(&self, name: &str) -> String;
    /// The canonical spelling of a type. An error means it is not a type.
    fn normalize_type(&self, t: &str) -> Result<String, String>;
    /// The canonical text of an expression (default, check). An error means it is not one.
    fn normalize_expr(&self, e: &str) -> Result<String, String>;

    fn rename_column_in_expr(&self, expr: &str, old: &str, new: &str) -> Result<String, String>;
    fn rename_column_in_index(&self, definition: &str, old: &str, new: &str) -> Result<String, String>;
    /// The definition of an index whose table is now called `table`.
    fn rename_table_in_index(&self, definition: &str, table: &QName) -> Result<String, String>;
    fn expr_uses_column(&self, expr: &str, column: &str) -> bool;
    fn index_uses_column(&self, definition: &str, column: &str) -> bool;
}

impl Dialect {
    /// The language of the dialect, or the error to show when this version does not read it yet.
    pub fn language(self) -> Result<&'static dyn Language, String> {
        match self {
            Dialect::Postgres => Ok(&super::postgres::Postgres),
            d => Err(crate::tr!("il dialetto {d} non è ancora letto", "dialect {d} is not read yet")),
        }
    }
}
