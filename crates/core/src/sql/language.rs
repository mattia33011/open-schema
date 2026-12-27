//! The language side of a dialect: everything about its SQL that needs no database.

use super::read::Stmt;
use crate::dialect::Dialect;
use crate::model::*;
use std::collections::BTreeSet;

/// What a `CREATE SEQUENCE` states, with the defaults written out.
#[derive(Debug)]
pub struct Sequence {
    pub persistence: String,
    pub data_type: String,
    pub increment: i128,
    pub min: i128,
    pub max: i128,
    pub start: i128,
    pub cache: i128,
    pub cycle: bool,
    pub owned_by: Option<String>,
    /// Whether the statement itself says who owns the sequence, `NONE` included.
    pub states_owner: bool,
    /// `MINVALUE` and `MAXVALUE` written, not the default ones.
    pub bounded: (bool, bool),
}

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
    /// `COMMENT ON`, for the table or one of its columns.
    fn write_comment(&self, table: &QName, column: Option<&str>, comment: &str) -> String;
    fn write_owner(&self, table: &QName, owner: &str) -> String;
    /// The statement that gives a sequence to the column that owns it.
    fn write_sequence_owner(&self, sequence: &QName, column: &str) -> String;
    /// A `GRANT` with these privileges to one role ([`crate::compare::grants::PUBLIC`] for everyone).
    fn write_grant(&self, object: &QName, privileges: &BTreeSet<String>, role: &str) -> String;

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
    /// The trigger with every mention of the table `from` changed to `to`.
    fn rename_table_in_trigger(&self, definition: &str, from: &QName, to: &QName) -> Result<String, String>;

    /// A statement as compared: how it is laid out does not count.
    fn comparable_statement(&self, sql: &str) -> String;
    /// The default of a column as compared: what the database adds when it gives it back does not count.
    fn comparable_default(&self, c: &Column) -> Option<String>;
    /// A sequence with every option written out. `owner`: the column that a statement apart gives it to.
    fn read_sequence(&self, stmts: &[&Opaque], owner: Option<&String>) -> Option<Sequence>;
    /// The sequence and the column (`None` for no one) of a statement that only says who owns it.
    fn read_sequence_owner(&self, o: &Opaque) -> Option<(QName, Option<String>)>;
    /// Privileges and roles of a `GRANT` that Compare manages; `None` for any other statement.
    fn read_grant(&self, sql: &str) -> Option<(BTreeSet<String>, Vec<String>)>;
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
