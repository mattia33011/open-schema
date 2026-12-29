//! Canonical SQLite files: one statement for the table with everything in it, then its indexes.

use super::names::{quote, quote_list};
use super::read::{AUTOINCREMENT, COMMENT};
use super::tokens::is_one_value;
use crate::model::*;
use crate::sql::write::{action, annotations, native_options, terminate};
use std::fmt::Write;

/// The comment as `-- @comment` lines, one for each of its own, then the other annotations.
fn notes(out: &mut String, comment: Option<&String>, anns: &[Annotation], indent: &str) {
    for line in comment.filter(|c| !c.is_empty()).into_iter().flat_map(|c| c.split('\n')) {
        let space = if line.is_empty() { "" } else { " " };
        let _ = writeln!(out, "{indent}-- {COMMENT}{space}{line}");
    }
    annotations(out, anns, indent);
}

/// SQLite takes a default without parentheses only when it is one value, a number with its sign included.
fn default_clause(d: &str) -> String {
    if is_one_value(d) { d.to_string() } else { format!("({d})") }
}

pub fn column_line(c: &Column) -> String {
    let mut s = quote(&c.name);
    if !c.data_type.is_empty() {
        let _ = write!(s, " {}", c.data_type);
    }
    if let Some(coll) = &c.collation {
        let _ = write!(s, " COLLATE {coll}");
    }
    if let Some(g) = &c.generated {
        let _ = write!(s, " GENERATED ALWAYS AS ({}) {}", g.expr, if g.stored { "STORED" } else { "VIRTUAL" });
    }
    if let Some(d) = &c.default {
        let _ = write!(s, " DEFAULT {}", default_clause(d));
    }
    if c.not_null {
        s.push_str(" NOT NULL");
    }
    s + &native_options(&c.native_options)
}

pub fn constraint_line(c: &Constraint) -> String {
    let (inside, after): (Vec<String>, Vec<String>) = c.native_options.iter().cloned().partition(|o| o == AUTOINCREMENT);
    let body = match &c.kind {
        ConstraintKind::PrimaryKey { columns } => format!("PRIMARY KEY ({}{})", quote_list(columns), native_options(&inside)),
        ConstraintKind::Unique { columns, .. } => format!("UNIQUE ({})", quote_list(columns)),
        ConstraintKind::Check { expr } => format!("CHECK ({expr})"),
    };
    format!("CONSTRAINT {} {body}{}", quote(&c.name), native_options(&after))
}

pub fn foreign_key_line(fk: &ForeignKey) -> String {
    let mut s = format!("CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {}", quote(&fk.name), quote_list(&fk.columns), quote(&fk.ref_table.name));
    if !fk.ref_columns.is_empty() {
        let _ = write!(s, " ({})", quote_list(&fk.ref_columns));
    }
    if fk.match_full {
        s.push_str(" MATCH FULL");
    }
    for (event, a) in [("DELETE", fk.on_delete), ("UPDATE", fk.on_update)] {
        if let Some(a) = action(a) {
            let _ = write!(s, " ON {event} {a}");
        }
    }
    if fk.deferrable {
        s.push_str(if fk.initially_deferred { " DEFERRABLE INITIALLY DEFERRED" } else { " DEFERRABLE" });
    }
    s
}

pub fn write_table(t: &Table) -> String {
    let mut out = String::new();
    notes(&mut out, t.comment.as_ref(), &t.annotations, "");
    let columns = t.columns.iter().map(|c| (c.comment.as_ref(), &c.annotations, column_line(c)));
    let constraints = t.constraints.iter().map(|c| (None, &c.annotations, constraint_line(c)));
    let keys = t.foreign_keys.iter().map(|f| (None, &f.annotations, foreign_key_line(f)));
    let lines = columns.chain(constraints).chain(keys).map(|(comment, anns, line)| {
        let mut l = String::new();
        notes(&mut l, comment, anns, "  ");
        l + "  " + &line
    });
    let options = if t.native_options.is_empty() { String::new() } else { format!(" {}", t.native_options.join(", ")) };
    let _ = writeln!(out, "CREATE TABLE {} (\n{}\n){options};", quote(&t.name.name), lines.collect::<Vec<_>>().join(",\n"));
    for ix in &t.indexes {
        out.push('\n');
        annotations(&mut out, &ix.annotations, "");
        let _ = writeln!(out, "{};", ix.definition);
    }
    out
}

/// Kept as written: unlike PostgreSQL's, SQLite gives these texts back as they were.
pub fn write_opaque(o: &Opaque) -> String {
    let mut s = String::new();
    annotations(&mut s, &o.annotations, "");
    s + &terminate(&o.sql) + "\n"
}
