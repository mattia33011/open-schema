//! The language side of a dialect: everything about its SQL that needs no database.

use super::read::Stmt;
use crate::compare::{ItemKey, Part};
use crate::dialect::Dialect;
use crate::model::*;
use crate::plan::{Plan, PlanOptions, Renames};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The domains of a schema, by name, with the type each is made of in the end.
#[derive(Default)]
pub struct Domains {
    bases: BTreeMap<String, String>,
    /// The types of the parameters of the functions that the tables call.
    pub functions: BTreeMap<String, Vec<Option<String>>>,
    /// The types of the columns, by `schema.table.column`, for the functions that name one.
    pub columns: BTreeMap<String, String>,
}

impl Domains {
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::ops::Deref for Domains {
    type Target = BTreeMap<String, String>;

    fn deref(&self) -> &Self::Target {
        &self.bases
    }
}

impl FromIterator<(String, String)> for Domains {
    fn from_iter<I: IntoIterator<Item = (String, String)>>(i: I) -> Self {
        Self { bases: i.into_iter().collect(), ..Self::default() }
    }
}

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

/// What lint needs from a statement kept as text.
#[derive(Default)]
pub struct TextFacts {
    pub relations: BTreeSet<QName>,
    /// Tables it attaches as partitions: their keys are the parent's.
    pub attached: Vec<QName>,
    /// `CREATE DOMAIN x AS <base>`: the base type.
    pub domain_base: Option<String>,
}

/// The types a schema has beyond the ones of its database.
#[derive(Default)]
pub struct UserTypes {
    /// Its own types; every table and view is also a row type.
    pub names: BTreeSet<QName>,
    /// Domains, with the type each is made of.
    pub domains: BTreeMap<QName, String>,
    pub extensions: BTreeSet<String>,
}

/// What lint says of a type.
pub struct TypeIssue {
    pub message: String,
    pub fix: Option<String>,
    /// The type may exist after all: never more than a warning.
    pub guess: bool,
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

    /// Whether two names are of the same object.
    fn same_name(&self, a: &QName, b: &QName) -> bool {
        a == b
    }
    /// What the database would refuse in tables and objects that read well: one message each.
    fn refused(&self, _tables: &BTreeMap<QName, Table>, _texts: &[Opaque]) -> BTreeSet<String> {
        BTreeSet::new()
    }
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
    /// What a statement kept as text names. Asked at every edit: the answer is kept.
    fn facts(&self, _sql: &str) -> Arc<TextFacts> {
        Arc::default()
    }
    /// Privileges and roles of a `GRANT` that Compare manages; `None` for any other statement.
    fn read_grant(&self, _sql: &str) -> Option<(BTreeSet<String>, Vec<String>)> {
        None
    }
}

/// What comparing a schema with a database, checking it and writing it whole need, beyond its files. The
/// answers given here are those of a database that has no such thing: no sequences, owners or privileges,
/// and that gives texts back as they were.
pub trait CompareLanguage: Language {
    /// What lint says of a name that is too long; `what` it names, if it is a table or a column.
    fn long_name(&self, _name: &str, _what: Option<&str>) -> Option<String> {
        None
    }
    /// A plain name that must be quoted only because the language reserves it.
    fn is_reserved(&self, _name: &str) -> bool {
        false
    }
    /// What is wrong with the type of a column.
    fn type_issue(&self, _data_type: &str, _user: &UserTypes) -> Option<TypeIssue> {
        None
    }
    /// Types of one family can be joined by a foreign key.
    fn type_family(&self, _data_type: &str, _user: &UserTypes) -> String {
        String::new()
    }
    /// `COMMENT ON`, for the table or one of its columns.
    fn write_comment(&self, _table: &QName, _column: Option<&str>, _comment: &str) -> String {
        String::new()
    }
    fn write_owner(&self, _table: &QName, _owner: &str) -> String {
        String::new()
    }
    /// The statement that gives a sequence to the column that owns it.
    fn write_sequence_owner(&self, _sequence: &QName, _column: &str) -> String {
        String::new()
    }
    /// A `GRANT` with these privileges to one role ([`crate::compare::grants::PUBLIC`] for everyone).
    fn write_grant(&self, _object: &QName, _privileges: &BTreeSet<String>, _role: &str) -> String {
        String::new()
    }
    /// Whether an index is just its columns: not unique, no condition, order or expression.
    fn is_plain_index(&self, index: &Index) -> bool;
    /// The trigger with every mention of the table `from` changed to `to`.
    fn rename_table_in_trigger(&self, definition: &str, from: &QName, to: &QName) -> Result<String, String>;
    /// The part of its table that a statement kept as text is, as a policy; `None` for any other.
    fn table_part(&self, _o: &Opaque) -> Option<Part> {
        None
    }
    /// The comment of an index, or of a constraint, of the table.
    fn write_part_comment(&self, _table: &QName, _index: bool, _name: &str, _comment: &str) -> String {
        String::new()
    }
    /// Whether the statement is the comment of an object kept as text.
    fn is_comment(&self, _o: &Opaque) -> bool {
        false
    }
    /// Such a part as compared; `s` is the schema it belongs to.
    fn comparable_table_part(&self, _o: &Opaque, _s: &Schema, _domains: &Domains) -> Option<String> {
        None
    }
    /// The statement with the roles it names changed by `role`; `None` when it stays as it is.
    fn table_part_roles(&self, _sql: &str, _role: &dyn Fn(&str) -> String) -> Option<String> {
        None
    }
    /// The statement after a column of its table has a new name.
    fn rename_column_in_table_part(&self, _sql: &str, _from: &str, _to: &str) -> Option<String> {
        None
    }
    /// Whether the database writes the object again in its own words instead of keeping the text it was given.
    fn rewrites(&self, _kind: &str, _sql: &str) -> bool {
        false
    }
    /// A statement as compared: how it is laid out does not count.
    fn comparable_statement(&self, sql: &str) -> String;
    /// The domains of a schema, which the comparison needs to know a cast that says nothing.
    fn domains(&self, _s: &Schema) -> Domains {
        Domains::new()
    }
    /// Leaves out what is a difference only when both sides, prepared, say it.
    fn settle_both(&self, _project: &mut Schema, _db: &mut Schema, _base: [&mut Schema; 2]) {}
    /// Writes as one what a schema says in more statements than it needs, before it is compared.
    fn settle(&self, _s: &mut Schema) {}
    /// A type, a function or another object as compared.
    fn comparable_object(&self, sql: &str, domains: &Domains) -> String;
    /// The table with the texts of its parts as compared: what the database writes in its own words when
    /// it gives them back does not count. Such a text is a key, not to be shown or run.
    fn comparable_table(&self, t: &Table, domains: &Domains) -> Table;
    /// The columns of the primary key of a table kept as text, from its statements.
    fn text_primary_key(&self, _stmts: &[&Opaque]) -> Vec<String> {
        vec![]
    }
    /// The key of a table kept as text, from its statements. `primary_key` gives the columns of the primary key
    /// of another table. `None`: its statements are compared one by one.
    fn comparable_text_table(&self, _stmts: &[&Opaque], _primary_key: &dyn Fn(&QName) -> Vec<String>, _domains: &Domains) -> Option<String> {
        None
    }
    /// A sequence with every option written out. `owner`: the column that a statement apart gives it to.
    fn read_sequence(&self, _stmts: &[&Opaque], _owner: Option<&String>) -> Option<Sequence> {
        None
    }
    /// The role that an `OWNER TO` gives an object kept as text to.
    fn read_role(&self, _o: &Opaque) -> Option<String> {
        None
    }
    /// The sequence and the column (`None` for no one) of a statement that only says who owns it.
    fn read_sequence_owner(&self, _o: &Opaque) -> Option<(QName, Option<String>)> {
        None
    }
    /// Whether the type is only a short form for an integer column with a sequence of its own.
    fn is_serial(&self, _data_type: &str) -> bool {
        false
    }
    /// A column of the database in that short form, with its sequence. `owner` gives the column that owns a sequence.
    fn as_serial(&self, _table: &QName, _c: &Column, _owner: &dyn Fn(&QName) -> Option<String>) -> Option<(Column, QName)> {
        None
    }
    /// Whether the sequence is the one that short form makes.
    fn is_serial_sequence(&self, _o: &Opaque, _data_type: &str) -> bool {
        false
    }
    /// The whole schema as an ordered list of statements, each ending with `;`.
    fn full_script(&self, schema: &Schema) -> Vec<String>;
    /// An index with the place of its data, as the definition without it and that place.
    fn index_place(&self, _definition: &str) -> Option<(String, String)> {
        None
    }
    /// Whether a constraint read with this name may have none in the database, which cannot give it one.
    fn may_be_unnamed(&self, _name: &str) -> bool {
        false
    }
    /// The same index under another name.
    fn rename_index(&self, definition: &str, name: &str) -> Result<String, String>;
    /// An object kept as text, with every mention of the renamed tables changed.
    fn rename_tables(&self, sql: &str, renamed: &BTreeMap<QName, QName>) -> String;
    /// How many comments the text that made a table has, which reading it from the database leaves out.
    fn left_out_comments(&self, _sql: &str) -> u32 {
        0
    }
    /// Whether the columns of a primary key are `NOT NULL` even when the text does not say it.
    fn key_is_not_null(&self) -> bool {
        true
    }
}

/// What writing the scripts that change a database needs, beyond comparing it.
pub trait ScriptLanguage: CompareLanguage {
    /// The key of a function in [`Schema::function_rights`]: its name and the types of its parameters.
    fn function_signature(&self, _sql: &str) -> Option<String> {
        None
    }
    /// The columns of `from` whose change cannot run because something that stays uses them, with the reason.
    fn held_columns(&self, _from: &Schema, _to: &Schema, _renames: &Renames, _version: Option<&str>) -> Vec<(QName, String, String)> {
        vec![]
    }
    /// Gives `to` the words of the Project for what reads a column that takes a type the old one does not compare
    /// with: the words of the database may name the old one. `unchanged` tells what is the same on both sides.
    fn follow_types(&self, _from: &Schema, _to: &mut Schema, _project: &Schema, _renames: &Renames, _unchanged: &dyn Fn(&ItemKey) -> bool) {}
    /// Takes out of `to` what the database cannot do as it is, and says why for each item. `project` tells what
    /// was not chosen, or was left out before.
    fn leave_out(&self, _from: &Schema, _to: &mut Schema, _project: &Schema, _renames: &Renames, _version: Option<&str>) -> Vec<(String, String)> {
        vec![]
    }
    /// Statements that bring `from` (the database, logical roles) to `to`; `roles` maps logical roles
    /// to the database's. `renames` are done first, so data stays. `version` is the one the database
    /// gives; when it is not known the statements must work on every supported version.
    fn migrate(&self, from: &Schema, to: &Schema, renames: &Renames, o: &PlanOptions, version: Option<&str>, roles: &dyn Fn(&str) -> String) -> Plan;
    /// The table that a statement without a name is about.
    fn about_tables(&self, _sql: &str) -> Vec<QName> {
        vec![]
    }
}

/// What writing migration files needs, beyond the scripts.
pub trait MigrationLanguage: ScriptLanguage {
    /// Relations the query of a view reads, as `schema.name`.
    fn view_deps(&self, sql: &str) -> BTreeSet<String>;
    /// For each object, given with its statements, the others that must be there when it is created, by position.
    fn named_by(&self, objects: &[Vec<&str>]) -> BTreeMap<usize, BTreeSet<usize>>;
    /// What drops the object made by these statements, and whether each loses data.
    fn drop_object(&self, kind: &str, name: &QName, stmts: &[&Opaque]) -> Option<Vec<(String, bool)>>;
    /// The `DROP` of a view, function or trigger, fine also where the object is not there.
    fn if_exists(&self, drop: &str) -> String;
    /// The statement, run only where the view exists.
    fn if_view_exists(&self, view: &QName, sql: &str) -> String;
    /// What lets a function name what does not exist yet, until the end of the transaction.
    fn no_body_check(&self) -> &'static str;
    /// The setting of a whole script as one transaction needs it; `None` for any other statement.
    fn local_setting(&self, sql: &str) -> Option<&'static str>;
    /// Why `outside` cannot run after the transaction with `tx`: something in it needs an index of `outside`.
    fn outside_conflict(&self, tx: &[String], outside: &[String]) -> Option<String>;
}

impl Dialect {
    /// The language of the dialect, or the error to show when this version does not read it yet.
    pub fn language(self) -> Result<&'static dyn Language, String> {
        match self {
            Dialect::Postgres => Ok(&super::postgres::Postgres),
            Dialect::Sqlite => Ok(&super::sqlite::Sqlite),
            d => Err(d.not_read()),
        }
    }

    /// The same for comparing schemas and checking them.
    pub fn compare_language(self) -> Result<&'static dyn CompareLanguage, String> {
        match self {
            Dialect::Postgres => Ok(&super::postgres::Postgres),
            Dialect::Sqlite => Ok(&super::sqlite::Sqlite),
            d => Err(d.not_read()),
        }
    }

    /// The same for writing the scripts that change a database.
    pub fn script_language(self) -> Result<&'static dyn ScriptLanguage, String> {
        match self {
            Dialect::Postgres => Ok(&super::postgres::Postgres),
            Dialect::Sqlite => Ok(&super::sqlite::Sqlite),
            d => Err(d.not_read()),
        }
    }
    /// The same for writing migration files.
    /// `None`: all is in versioned files, because the database does not replace a view or a trigger in place.
    pub fn migration_language(self) -> Result<Option<&'static dyn MigrationLanguage>, String> {
        match self {
            Dialect::Postgres => Ok(Some(&super::postgres::Postgres)),
            Dialect::Sqlite => Ok(None),
            d => Err(d.not_read()),
        }
    }
}
