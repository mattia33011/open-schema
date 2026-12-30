//! What SQLite says of a schema when it is compared and checked. The database gives texts back as they were
//! given, except for the names it changes itself: those come back in quotes, whether they need them or not.

use super::names::{quote, unquote, with_expr, with_index};
use super::tokens::{Token, Use, statements, write};
use super::write::{write_opaque, write_table};
use super::Sqlite;
use crate::model::*;
use crate::plan::{Plan, PlanOptions, Renames};
use crate::sql::language::{CompareLanguage, Domains, ScriptLanguage, TextFacts};
use std::collections::{BTreeMap, BTreeSet};

/// The tokens with every name and function written in one way.
fn plain(tokens: &[Token]) -> String {
    let texts: Vec<String> = tokens
        .iter()
        .map(|t| match t.used {
            Use::Name => quote(&unquote(t.text)),
            Use::Function => t.text.to_ascii_lowercase(),
            Use::Type => t.text.to_ascii_uppercase(),
            _ => t.text.to_string(),
        })
        .collect();
    write(&tokens.iter().zip(&texts).map(|(t, text)| t.with(text)).collect::<Vec<_>>())
}

fn plain_expr(e: &mut String) {
    if let Ok(p) = with_expr(e, |t| plain(&t)) {
        *e = p;
    }
}

/// The only statement of a text.
fn one(sql: &str) -> Option<Vec<Token<'_>>> {
    let mut all = statements(sql).ok()?;
    all.pop().filter(|_| all.is_empty())
}

/// Where the names of tables are: after `FROM`, `JOIN`, `INTO`, `UPDATE`, a comma between them, and the `ON` of a
/// trigger.
fn tables(tokens: &[Token]) -> Vec<usize> {
    let word = |i: usize, w: &str| tokens.get(i).is_some_and(|t| t.used == Use::Word && t.is(w));
    let mut trigger = tokens.iter().take(3).any(|t| t.is("TRIGGER"));
    let (mut out, mut next) = (vec![], false);
    // For each open parenthesis, whether a comma goes to another table.
    let mut list = vec![false];
    for (i, t) in tokens.iter().enumerate() {
        if t.used != Use::Word {
            // The name of the database comes first.
            if next && !word(i + 1, ".") {
                next = false;
                if t.used == Use::Name {
                    out.push(i);
                }
            }
            continue;
        }
        let last = list.len() - 1;
        match t.text.to_ascii_uppercase().as_str() {
            "(" => list.push(next),
            ")" => {
                list.truncate(last.max(1));
                next = false;
            }
            "FROM" if i > 0 && word(i - 1, "DISTINCT") => {}
            "FROM" | "JOIN" => (list[last], next) = (true, true),
            "INTO" | "UPDATE" => next = true,
            "," => next = list[last],
            "ON" => next = std::mem::take(&mut trigger),
            // `UPDATE OR IGNORE t`
            "." | "OR" | "ROLLBACK" | "ABORT" | "REPLACE" | "FAIL" | "IGNORE" => {}
            "WHERE" | "GROUP" | "HAVING" | "ORDER" | "LIMIT" | "WINDOW" | "SELECT" | "SET" | "VALUES" | "UNION" | "EXCEPT" | "INTERSECT" | "RETURNING" | "BEGIN" | ";" => (list[last], next) = (false, false),
            _ => next = false,
        }
    }
    out
}

/// Whether a token is the name of the table, also before a `.`.
fn names_table(tokens: &[Token], i: usize, table: &QName) -> bool {
    let is_name = tokens[i].used == Use::Name && unquote(tokens[i].text).eq_ignore_ascii_case(&table.name);
    is_name && (tokens.get(i + 1).is_some_and(|n| n.text == ".") || tables(tokens).contains(&i))
}

/// Whether a statement has this name, of anything.
pub fn uses_name(sql: &str, name: &str) -> bool {
    one(sql).is_some_and(|t| t.iter().any(|t| t.used == Use::Name && unquote(t.text).eq_ignore_ascii_case(name)))
}

impl CompareLanguage for Sqlite {
    fn key_is_not_null(&self) -> bool {
        false
    }

    /// As `name_parts` makes them.
    fn may_be_unnamed(&self, name: &str) -> bool {
        name.trim_end_matches(|c: char| c.is_ascii_digit()).rsplit_once('_').is_some_and(|(_, label)| ["pkey", "key", "check", "fkey"].contains(&label))
    }

    fn leaves_out_comments(&self, sql: &str) -> bool {
        !super::tokens::comments(sql).is_empty()
    }

    fn is_plain_index(&self, index: &Index) -> bool {
        let names = |t: &[Token]| t.iter().filter(|t| t.used == Use::Name).count();
        let only = |t: &[Token]| t.iter().all(|t| t.used == Use::Name || matches!(t.text, "(" | ")" | ","));
        !index.unique && with_index(&index.definition, |p| only(&p.rest) && names(&p.rest) == index.columns.len()).unwrap_or(false)
    }

    fn rename_index(&self, definition: &str, name: &str) -> Result<String, String> {
        with_index(definition, |mut p| {
            p.name = name.to_string();
            p.definition(&p.table, &write(&p.rest))
        })
    }

    fn rename_tables(&self, sql: &str, renamed: &BTreeMap<QName, QName>) -> String {
        // Not one name after the other: a table may take the name another one had.
        let rename = |tokens: &[Token]| {
            let new = |i: usize| renamed.iter().find(|(from, _)| names_table(tokens, i, from)).map(|(_, to)| quote(&to.name));
            let texts: Vec<Option<String>> = (0..tokens.len()).map(new).collect();
            write(&tokens.iter().zip(&texts).map(|(t, new)| new.as_ref().map_or(*t, |n| t.with(n))).collect::<Vec<_>>())
        };
        if renamed.is_empty() { sql.to_string() } else { one(sql).map_or_else(|| sql.to_string(), |t| rename(&t) + ";") }
    }

    fn rename_table_in_trigger(&self, definition: &str, from: &QName, to: &QName) -> Result<String, String> {
        let tokens = one(definition).ok_or(crate::lang::pick("più di una istruzione", "more than one statement"))?;
        let new = quote(&to.name);
        Ok(write(&(0..tokens.len()).map(|i| if names_table(&tokens, i, from) { tokens[i].with(&new) } else { tokens[i] }).collect::<Vec<_>>()))
    }

    fn comparable_statement(&self, sql: &str) -> String {
        let Some(tokens) = one(sql) else { return sql.trim().to_string() };
        // SQLite does not keep these words, nor its own name for the database.
        let sees = |i: usize, words: &[&str]| words.iter().enumerate().all(|(n, w)| tokens.get(i + n).is_some_and(|t| t.is(w)));
        let start = (0..tokens.len().min(5)).find(|&i| sees(i, &["IF", "NOT", "EXISTS"]));
        let mut kept = tokens.clone();
        if let Some(i) = start {
            kept.drain(i..i + 3);
        }
        if let Some(i) = (1..kept.len().min(5)).find(|&i| kept[i].text == "." && kept[i - 1].is(super::read::MAIN)) {
            kept.drain(i - 1..=i);
        }
        plain(&kept)
    }

    fn comparable_object(&self, sql: &str, _: &Domains) -> String {
        self.comparable_statement(sql)
    }

    fn comparable_table(&self, t: &Table, _: &Domains) -> Table {
        let mut t = t.clone();
        for c in &mut t.columns {
            c.data_type.make_ascii_uppercase();
            c.collation.iter_mut().for_each(|x| x.make_ascii_uppercase());
            c.default.iter_mut().chain(c.generated.iter_mut().map(|g| &mut g.expr)).for_each(plain_expr);
        }
        for c in &mut t.constraints {
            if let ConstraintKind::Check { expr } = &mut c.kind {
                plain_expr(expr);
            }
        }
        t.indexes.iter_mut().for_each(|i| i.definition = self.comparable_statement(&i.definition));
        t
    }

    /// In the order SQLite needs: a view may name one that comes later, a trigger needs what it is on.
    fn full_script(&self, schema: &Schema) -> Vec<String> {
        let (mut tables, mut indexes) = (vec![], vec![]);
        for t in schema.tables.values() {
            let mut t = t.clone();
            crate::compare::strip_table(&mut t);
            indexes.extend(std::mem::take(&mut t.indexes).into_iter().map(|i| i.definition + ";"));
            tables.push(write_table(&t).trim_end().to_string());
        }
        let text = |o: &Opaque| write_opaque(&Opaque { annotations: vec![], ..o.clone() }).trim_end().to_string();
        let of = |kinds: &'static [&'static str]| schema.opaque.iter().filter(|o| kinds.contains(&o.kind.as_str())).map(text);
        let rest = schema.opaque.iter().filter(|o| !["table", "table-part", "view", "trigger"].contains(&o.kind.as_str())).map(text);
        tables.into_iter().chain(of(&["table"])).chain(indexes).chain(of(&["table-part"])).chain(rest).chain(of(&["view"])).chain(of(&["trigger"])).collect()
    }
}

impl ScriptLanguage for Sqlite {
    fn leave_out(&self, from: &Schema, to: &mut Schema, project: &Schema, renames: &Renames, version: Option<&str>) -> Vec<(String, String)> {
        super::plan::leave_out(from, to, project, renames, version)
    }

    /// SQLite has no roles, and always one transaction. What it cannot do was left out.
    fn migrate(&self, from: &Schema, to: &Schema, renames: &Renames, _: &PlanOptions, version: Option<&str>, _: &dyn Fn(&str) -> String) -> Plan {
        super::plan::migrate(from, to, renames, version)
    }
}

/// The tables a view or a trigger names.
pub fn facts(sql: &str) -> TextFacts {
    let relations: BTreeSet<QName> = one(sql).map(|t| tables(&t).into_iter().map(|i| QName::new(super::read::MAIN, unquote(t[i].text))).collect()).unwrap_or_default();
    TextFacts { relations, ..TextFacts::default() }
}
