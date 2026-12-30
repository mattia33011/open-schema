//! Names, types and expressions of SQLite as text. Names are the same whatever the case of their letters.

use super::read::{Cursor, index_parts};
use super::tokens::{Token, Use, is_plain_name, statements, write};

pub fn quote(name: &str) -> String {
    if is_plain_name(name) { name.to_string() } else { format!("\"{}\"", name.replace('"', "\"\"")) }
}

pub fn quote_list(names: &[String]) -> String {
    names.iter().map(|n| quote(n)).collect::<Vec<_>>().join(", ")
}

/// A name without the quotes SQLite takes: `"a"`, `` `a` ``, `[a]` and `'a'`.
pub fn unquote(text: &str) -> String {
    match text.chars().next() {
        Some('[') => text[1..text.len() - 1].to_string(),
        Some(q @ ('"' | '`' | '\'')) => text[1..text.len() - 1].replace(&format!("{q}{q}"), &q.to_string()),
        _ => text.to_string(),
    }
}

/// The tokens of what is between `before` and `after`, if it does not close what `before` opens.
fn inside<'a>(sql: &'a str, before: &str, after: &str) -> Result<Vec<Token<'a>>, String> {
    let mut all = statements(sql)?;
    let (start, end) = (before.len(), sql.len() - after.len());
    let one = all.pop().filter(|_| all.is_empty()).ok_or(crate::lang::pick("più di una istruzione", "more than one statement"))?;
    let tokens: Vec<Token> = one.into_iter().filter(|t| t.start >= start && t.start < end).collect();
    let mut depth = 0;
    let closed = tokens.iter().any(|t| {
        depth += (t.text == "(") as i32 - (t.text == ")") as i32;
        depth < 0
    });
    if closed || depth != 0 { Err(crate::lang::pick("parentesi non bilanciate", "unbalanced parentheses").into()) } else { Ok(tokens) }
}

const CHECK: &str = "CREATE TABLE t (c CHECK (";

/// Reads an expression and gives its tokens to `f`.
pub fn with_expr<T>(e: &str, f: impl FnOnce(Vec<Token>) -> T) -> Result<T, String> {
    let sql = format!("{CHECK}{e}\n))");
    Ok(f(inside(&sql, CHECK, "\n))")?))
}

pub fn normalize_expr(e: &str) -> Result<String, String> {
    with_expr(e, |t| write(&t))
}

/// A column may have no type.
pub fn normalize_type(t: &str) -> Result<String, String> {
    let before = "CREATE TABLE t (c ";
    let sql = format!("{before}{t}\n)");
    let tokens = inside(&sql, before, "\n)")?;
    let mut c = Cursor::new(&tokens);
    let read = write(c.data_type());
    if c.done() { Ok(read) } else { Err(crate::tr!("{t:?} non è un tipo", "{t:?} is not a type")) }
}

/// Whether a token is the name of the column, not of the table before a `.`.
fn is_column(tokens: &[Token], i: usize, column: &str) -> bool {
    tokens[i].used == Use::Name && tokens.get(i + 1).is_none_or(|n| n.text != ".") && unquote(tokens[i].text).eq_ignore_ascii_case(column)
}

fn renamed(tokens: &[Token], old: &str, new: &str) -> String {
    let new = quote(new);
    let one = |i: usize| if is_column(tokens, i, old) { tokens[i].with(&new) } else { tokens[i] };
    write(&(0..tokens.len()).map(one).collect::<Vec<_>>())
}

pub fn rename_column_in_expr(expr: &str, old: &str, new: &str) -> Result<String, String> {
    with_expr(expr, |t| renamed(&t, old, new))
}

pub fn expr_uses_column(expr: &str, column: &str) -> bool {
    with_expr(expr, |t| (0..t.len()).any(|i| is_column(&t, i, column))).unwrap_or(false)
}

/// The names in an expression that may be columns.
pub fn names_in(tokens: &[Token]) -> Vec<String> {
    (0..tokens.len()).filter(|&i| tokens[i].used == Use::Name && tokens.get(i + 1).is_none_or(|n| n.text != ".")).map(|i| unquote(tokens[i].text)).collect()
}

/// Reads the statement of an index and gives its parts to `f`.
pub fn with_index<T>(definition: &str, f: impl FnOnce(super::read::IndexParts) -> T) -> Result<T, String> {
    let all = statements(definition)?;
    let [one] = all.as_slice() else { return Err(crate::lang::pick("indice non valido", "invalid index").into()) };
    index_parts(one).map(f)
}

pub fn rename_column_in_index(definition: &str, old: &str, new: &str) -> Result<String, String> {
    with_index(definition, |p| p.definition(&p.table, &renamed(&p.rest, old, new)))
}

pub fn rename_table_in_index(definition: &str, table: &str) -> Result<String, String> {
    with_index(definition, |p| p.definition(table, &write(&p.rest)))
}

pub fn index_uses_column(definition: &str, column: &str) -> bool {
    with_index(definition, |p| (0..p.rest.len()).any(|i| is_column(&p.rest, i, column))).unwrap_or(false)
}
