//! What the rows already there say about a change, counted before anything runs: the ones that break it, and the
//! values that the new type of a column would write another way. Nothing is ever made up to fit.

use super::names::{normalize_expr, quote, quote_list, with_index};
use super::plan::no_default;
use super::rebuild::{can_check, has_rowid, rowid_column};
use super::tokens::{write, Token};
use super::Sqlite;
use crate::compare::Part;
use crate::model::*;
use crate::sql::{CompareLanguage, Language};

/// Rows of a table that a change concerns.
pub struct Found {
    pub part: Part,
    /// The change cannot be made with them; otherwise their values change.
    pub blocks: bool,
    /// A condition on the table, with the names of today.
    pub filter: String,
    /// It has `{n}` for the number.
    pub message: String,
}

/// How SQLite turns the values it is given.
#[derive(Clone, Copy, PartialEq)]
enum Affinity {
    Integer,
    Text,
    Real,
    Numeric,
    /// As they are.
    None,
}

fn is_strict(t: &Table) -> bool {
    t.native_options.iter().any(|o| o.eq_ignore_ascii_case("STRICT"))
}

/// The rules of SQLite, in its order.
fn affinity(t: &Table, c: &Column) -> Affinity {
    let name = c.data_type.to_ascii_uppercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    match () {
        _ if has(&["INT"]) => Affinity::Integer,
        _ if has(&["CHAR", "CLOB", "TEXT"]) => Affinity::Text,
        _ if has(&["BLOB"]) || name.is_empty() || (is_strict(t) && name == "ANY") => Affinity::None,
        _ if has(&["REAL", "FLOA", "DOUB"]) => Affinity::Real,
        _ => Affinity::Numeric,
    }
}

fn column<'a>(t: &'a Table, name: &str) -> Option<&'a Column> {
    t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

fn key(t: &Table) -> &[String] {
    t.constraints.iter().find_map(|c| if let ConstraintKind::PrimaryKey { columns } = &c.kind { Some(columns.as_slice()) } else { None }).unwrap_or_default()
}

/// Whether a column refuses `NULL`, or makes up a value for it.
fn takes_no_null(t: &Table, c: &Column) -> bool {
    c.not_null || (key(t).contains(&c.name) && (!has_rowid(t) || is_strict(t) || rowid_column(t) == Some(&c.name)))
}

/// Text that is a number, for SQLite.
fn is_number(c: &str) -> String {
    format!("typeof({c}) = 'text' AND CAST({c} AS TEXT) = CAST({c} AS NUMERIC)")
}

/// The values that are not the same once they are in a column of this kind.
fn changed(c: &str, to: Affinity) -> Option<String> {
    let number = is_number(c);
    let text_of = |kind: &str| format!("CAST({c} AS TEXT) <> CAST(CAST({c} AS {kind}) AS TEXT)");
    Some(match to {
        Affinity::None => return None,
        Affinity::Text => format!("typeof({c}) = 'real' AND CAST(CAST({c} AS TEXT) AS REAL) <> {c}"),
        Affinity::Integer | Affinity::Numeric => format!("{number} AND {}", text_of("NUMERIC")),
        // `5` becomes `5.0`, the same number; an integer too long for a real does not.
        Affinity::Real => format!(
            "({number} AND (({} AND {}) OR CAST({c} AS NUMERIC) <> CAST({c} AS REAL))) OR (typeof({c}) = 'integer' AND {c} <> CAST({c} AS REAL))",
            text_of("NUMERIC"),
            text_of("REAL")
        ),
    })
}

/// The values that a `STRICT` table, or the `rowid`, refuses.
fn refused(c: &str, to: Affinity) -> Option<String> {
    let number = is_number(c);
    Some(match to {
        Affinity::Integer => format!(
            "{c} IS NOT NULL AND NOT (typeof({c}) = 'integer' OR (typeof({c}) = 'real' AND {c} = CAST({c} AS INTEGER)) OR ({number} AND CAST({c} AS NUMERIC) = CAST(CAST({c} AS NUMERIC) AS INTEGER)))"
        ),
        Affinity::Real => format!("typeof({c}) = 'blob' OR (typeof({c}) = 'text' AND NOT ({number}))"),
        Affinity::Text => format!("typeof({c}) = 'blob'"),
        _ => return None,
    })
}

/// The rows whose values, all together, are in another row too. `NULL` is never the same as another.
fn repeated(t: &Table, values: &[String], only: Option<&str>) -> String {
    let all = values.join(", ");
    let (first, also) = only.map(|w| (format!(" WHERE {w}"), format!(" AND ({w})"))).unwrap_or_default();
    format!("({all}) IN (SELECT {all} FROM {}{first} GROUP BY {all} HAVING count(*) > 1){also}", quote(&t.name.name))
}

/// The values of an index, and which rows it has.
fn index_values(definition: &str) -> Option<(Vec<String>, Option<String>)> {
    with_index(definition, |p| {
        let (mut depth, mut start, mut end, mut values) = (0, 1, 0, vec![]);
        let value = |t: &[Token]| write(&t[..t.len() - usize::from(t.last().is_some_and(|t| t.is("ASC") || t.is("DESC")))]);
        for (i, t) in p.rest.iter().enumerate() {
            depth += i32::from(t.text == "(") - i32::from(t.text == ")");
            if (depth == 1 && t.text == ",") || depth == 0 {
                values.push(value(&p.rest[start..i]));
                (start, end) = (i + 1, i);
            }
            if depth == 0 {
                break;
            }
        }
        let after = &p.rest[end + 1..];
        (values, after.first().is_some_and(|t| t.is("WHERE")).then(|| write(&after[1..])))
    })
    .ok()
}

/// What the rows of `was` say about `t`. Both schemas have the names of today.
pub fn found(now: &Schema, to: &Schema, was: &Table, t: &Table) -> Vec<Found> {
    let mut out = vec![];
    let mut add = |part: &Part, blocks: bool, filter: String, message: String| out.push(Found { part: part.clone(), blocks, filter, message });
    let (table, n) = (&t.name.name, "{n}");
    // Read the same way before and after: only then a condition says today what it will say.
    let same = |(a, x): (&Table, &Column), (b, y): (&Table, &Column)| affinity(a, x) == affinity(b, y) && x.collation == y.collation && x.generated == y.generated;
    let stays = |c: &Column| column(was, &c.name).is_some_and(|old| same((was, old), (t, c)));

    for c in t.columns.iter().filter(|c| c.generated.is_none()) {
        let (part, name, kind) = (&Part::Column { name: c.name.clone() }, quote(&c.name), affinity(t, c));
        let is_rowid = rowid_column(t) == Some(&c.name);
        let Some(old) = column(was, &c.name) else {
            if c.not_null && no_default(c) && !is_rowid {
                add(part, true, "1".into(), crate::tr!("{n} righe di {table} senza un valore per la nuova colonna {name}", "{n} rows of {table} without a value for the new column {name}"));
            }
            continue;
        };
        if takes_no_null(t, c) && !takes_no_null(was, old) {
            add(part, true, format!("{name} IS NULL"), crate::tr!("{n} righe di {table} con NULL in {name}", "{n} rows of {table} with NULL in {name}"));
        }
        if !c.data_type.eq_ignore_ascii_case(&old.data_type) || is_strict(t) != is_strict(was) || is_rowid != (rowid_column(was) == Some(&c.name)) {
            let refused = if is_strict(t) && c.data_type.eq_ignore_ascii_case("BLOB") {
                Some(format!("typeof({name}) NOT IN ('null', 'blob')"))
            } else {
                refused(&name, kind).filter(|_| is_strict(t) || is_rowid)
            };
            if let Some(filter) = refused {
                add(part, true, filter, crate::tr!("{n} righe di {table} con un valore in {name} che non è {}", "{n} rows of {table} with a value in {name} that is not {}", c.data_type));
            }
        }
        if affinity(was, old) != kind
            && let Some(filter) = changed(&name, kind)
        {
            add(part, false, filter, crate::tr!("{n} righe di {table} con un valore in {name} che cambia, scritto come {}", "{n} rows of {table} with a value in {name} that changes, written as {}", c.data_type));
        }
    }

    // Of a column that is calculated now, or was, the values of today say nothing.
    let known = |columns: &[String]| columns.iter().all(|c| matches!((column(was, c), column(t, c)), (Some(a), Some(b)) if a.generated == b.generated));
    for c in &t.constraints {
        let part = &Part::Constraint { name: c.name.clone() };
        match &c.kind {
            ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } => {
                let collation = |t: &Table, c: &String| column(t, c).and_then(|c| c.collation.clone()).unwrap_or_else(|| "BINARY".into());
                let had = was.constraints.iter().any(|x| match &x.kind {
                    ConstraintKind::PrimaryKey { columns: old } | ConstraintKind::Unique { columns: old, .. } => old == columns && old.iter().all(|c| collation(was, c) == collation(t, c)),
                    ConstraintKind::Check { .. } => false,
                });
                if !had && known(columns) {
                    let values: Vec<String> = columns.iter().map(|c| format!("{} COLLATE {}", quote(c), collation(t, c))).collect();
                    add(part, true, repeated(was, &values, None), crate::tr!("{n} righe di {table} con valori ripetuti in {}", "{n} rows of {table} with repeated values in {}", quote_list(columns)));
                }
            }
            ConstraintKind::Check { expr } => {
                let plain = |e: &str| normalize_expr(e).unwrap_or_else(|_| e.into());
                let had = was.constraints.iter().any(|x| matches!(&x.kind, ConstraintKind::Check { expr: old } if plain(old) == plain(expr)));
                if !had && t.columns.iter().filter(|c| Sqlite.expr_uses_column(expr, &c.name)).all(stays) {
                    add(part, true, format!("NOT ({expr})"), crate::tr!("{n} righe di {table} contro il vincolo {}", "{n} rows of {table} against the constraint {}", c.name));
                }
            }
        }
    }
    for i in t.indexes.iter().filter(|i| i.unique && !was.indexes.iter().any(|x| Sqlite.comparable_statement(&x.definition) == Sqlite.comparable_statement(&i.definition))) {
        let there = t.columns.iter().filter(|c| Sqlite.index_uses_column(&i.definition, &c.name)).all(stays);
        if let Some((values, only)) = index_values(&i.definition).filter(|_| there) {
            add(&Part::Index { name: i.name.clone() }, true, repeated(was, &values, only.as_deref()), crate::tr!("{n} righe di {table} con valori ripetuti nell’indice {}", "{n} rows of {table} with repeated values in the index {}", i.name));
        }
    }

    for f in t.foreign_keys.iter().filter(|_| can_check(t, to)) {
        let had = was.foreign_keys.iter().any(|x| x.columns == f.columns && Sqlite.same_name(&x.ref_table, &f.ref_table) && x.ref_columns == f.ref_columns);
        if had || !f.columns.iter().all(|c| column(t, c).is_some_and(stays)) {
            continue;
        }
        let find = |s: &'_ Schema| s.tables.values().find(|p| Sqlite.same_name(&p.name, &f.ref_table)).cloned();
        let mut filter = f.columns.iter().map(|c| format!("{} IS NOT NULL", quote(c))).collect::<Vec<_>>().join(" AND ");
        // Without the other table every row refers to nothing.
        if let (Some(old), Some(parent)) = (find(now), find(to)) {
            let columns = if f.ref_columns.is_empty() { key(&parent) } else { &f.ref_columns };
            let stays = |c: &String| matches!((column(&old, c), column(&parent, c)), (Some(a), Some(b)) if same((&old, a), (&parent, b)));
            if !columns.iter().all(stays) {
                continue;
            }
            // The type and the collation of the other table decide, as in the foreign key.
            let equal = columns.iter().zip(&f.columns).map(|(p, c)| format!("p.{} = +{}.{}", quote(p), quote(table), quote(c))).collect::<Vec<_>>().join(" AND ");
            filter += &format!(" AND NOT EXISTS (SELECT 1 FROM {} AS p WHERE {equal})", quote(&old.name.name));
        }
        add(&Part::ForeignKey { name: f.name.clone() }, true, filter, crate::tr!("{n} righe di {table} senza una riga corrispondente in {}", "{n} rows of {table} without a matching row in {}", f.ref_table.name));
    }
    out
}
