//! SQLite file → statements. The parser says whether the text is valid; here its tokens become the model. What
//! the model does not cover stays the text it was.

use super::names::{names_in, quote, unquote};
use super::tokens::{Token, Use, comments, ends_value, statements, write};
use crate::lang::pick;
use crate::model::*;
use crate::sql::read::{Item, Stmt, issue, line_of, object_name};
use std::collections::BTreeSet;

/// The only schema of a SQLite Project: the name SQLite gives to the main database.
pub const MAIN: &str = "main";
/// Native option of a primary key, written inside its parentheses.
pub const AUTOINCREMENT: &str = "AUTOINCREMENT";
/// The annotation that holds the comment of a table or a column, one line each.
pub const COMMENT: &str = "@comment";

pub fn parse(text: &str) -> Result<(Vec<Stmt>, Vec<Issue>), String> {
    let text = crate::project::without_mark(text);
    let all = statements(text)?;
    let mut issues = vec![];
    // Annotations go to the statement they are in, or else to the one that follows.
    let mut notes: Vec<Vec<Note>> = vec![vec![]; all.len()];
    for (at, raw) in comments(text) {
        // A carriage return alone ends no comment here, but it would in the file that is written.
        let raw = raw.trim_end_matches('\r').replace('\r', " ");
        let body = raw.trim_start_matches('-').trim_start().to_string();
        if !body.starts_with('@') {
            continue; // plain comments are not kept
        }
        let mut warn = |message| issues.push(issue(Severity::Warning, "bad-annotation", message, line_of(text, at)));
        if Annotation::new(body.as_str()).key().is_none() {
            warn(crate::tr!("Annotazione malformata: {raw}", "Malformed annotation: {raw}"));
        }
        let to = all.iter().position(|s| s.last().is_some_and(|t| t.end() > at)).unwrap_or_else(|| {
            warn(crate::tr!("Annotazione senza oggetto dopo l'ultima istruzione: {raw}", "Annotation without an object after the last statement: {raw}"));
            all.len().wrapping_sub(1)
        });
        if let Some(n) = notes.get_mut(to) {
            n.push(Note { at, body });
        }
    }
    let mut out = vec![];
    for (tokens, notes) in all.iter().zip(notes) {
        let (start, end) = (tokens[0].start, tokens[tokens.len() - 1].end());
        let (inner, leading): (Vec<Note>, Vec<Note>) = notes.into_iter().partition(|n| n.at > start && n.at < end);
        let (item, reason) = classify(tokens, &leading, &inner);
        let line = line_of(text, start);
        if let Some(reason) = reason {
            issues.push(issue(Severity::Info, "opaque-statement", crate::tr!("Istruzione conservata come testo: {reason}", "Statement kept as text: {reason}"), line));
        }
        // A table takes its annotations itself: some of them are its comment.
        let annotations = if matches!(item, Item::Table(_)) { vec![] } else { leading.iter().map(|n| Annotation::new(n.body.as_str())).collect() };
        out.push(Stmt { item, sql: text[start..end].to_string(), annotations, line });
    }
    Ok((out, issues))
}

/// An annotation, with where its comment starts.
#[derive(Clone)]
struct Note {
    at: usize,
    body: String,
}

/// The comment that some annotations hold, and the others.
fn comment_and_rest<'a>(notes: impl Iterator<Item = &'a Note>) -> (Option<String>, Vec<Annotation>) {
    let (mut lines, mut rest) = (vec![], vec![]);
    for n in notes {
        match n.body.strip_prefix(COMMENT) {
            Some("") => lines.push(""),
            Some(line) if line.starts_with([' ', '\t']) => lines.push(&line[1..]),
            _ => rest.push(Annotation::new(n.body.as_str())),
        }
    }
    (Some(lines.join("\n")).filter(|c| !c.is_empty()), rest)
}

/// The statement in the model and, for a table or an index that stays text, the reason.
fn classify(tokens: &[Token], leading: &[Note], inner: &[Note]) -> (Item, Option<String>) {
    let mut c = Cursor::new(tokens);
    let text = |kind: &str, name: Option<String>| Item::Opaque { kind: kind.into(), name: name.map(|n| QName::new(MAIN, n)) };
    if !c.eat("CREATE") {
        let reason = c.eat("ALTER").then(|| pick("tipo di istruzione non modellato", "kind of statement not modelled").to_string());
        return (text("other", None), reason);
    }
    // What is temporary is not in the file of the database.
    let elsewhere = c.eat("TEMP") || c.eat("TEMPORARY");
    let (unique, is_virtual) = (c.eat("UNIQUE"), c.eat("VIRTUAL"));
    let kind = c.next().map_or(String::new(), |t| t.text.to_ascii_lowercase());
    let name = c.object_name().ok().filter(|_| !elsewhere);
    match (kind.as_str(), name) {
        ("index", _) => match index_parts(tokens) {
            Ok(p) => {
                let index = Index { name: p.name.clone(), unique, columns: p.columns(), definition: p.definition(&p.table, &write(&p.rest)), comment: None, annotations: vec![] };
                (Item::Index { table: QName::new(MAIN, p.table), index, implicit: false }, None)
            }
            Err(e) => (text("other", None), Some(e)),
        },
        ("table", Some(name)) if is_virtual => (text("table", Some(name)), None),
        ("table", Some(name)) => match table(&name, &mut c, leading, inner) {
            Ok(t) => (Item::Table(t), None),
            Err(e) => (text("table", Some(name)), Some(e)),
        },
        ("table", None) => (text("other", None), Some(pick("tabella temporanea o di un altro database", "temporary table, or of another database").into())),
        ("view", Some(name)) => (text("view", Some(name)), None),
        // A trigger goes with its table. Its body may have an `ON` too, but later.
        ("trigger", Some(_)) => {
            while c.next().is_some_and(|t| !(t.used == Use::Word && t.is("ON"))) {}
            (text("trigger", c.name().ok()), None)
        }
        _ => (text("other", None), None),
    }
}

/// The name of a view or a trigger, from its statement.
pub fn made_name(sql: &str) -> Option<String> {
    let all = super::tokens::statements(sql).ok()?;
    let mut c = Cursor::new(all.first()?);
    while !(c.next()?.is("CREATE")) {}
    c.eat("TEMP");
    c.next()?;
    c.object_name().ok()
}

/// Goes through the tokens of a statement that the parser found valid.
pub struct Cursor<'a, 't> {
    tokens: &'t [Token<'a>],
    at: usize,
}

impl<'a, 't> Cursor<'a, 't> {
    pub fn new(tokens: &'t [Token<'a>]) -> Self {
        Self { tokens, at: 0 }
    }

    pub fn done(&self) -> bool {
        self.at >= self.tokens.len()
    }

    fn peek(&self) -> Option<&'t Token<'a>> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<&'t Token<'a>> {
        self.at += 1;
        self.tokens.get(self.at - 1)
    }

    /// Whether the next words are these.
    fn sees(&self, words: &str) -> bool {
        words.split(' ').enumerate().all(|(i, w)| self.tokens.get(self.at + i).is_some_and(|t| t.is(w)))
    }

    fn eat(&mut self, words: &str) -> bool {
        let found = self.sees(words);
        if found {
            self.at += words.split(' ').count();
        }
        found
    }

    fn name(&mut self) -> Result<String, String> {
        self.next().map(|t| unquote(t.text)).ok_or_else(not_modelled)
    }

    /// `[IF NOT EXISTS] [main.]name`: an error for another database.
    fn object_name(&mut self) -> Result<String, String> {
        self.eat("IF NOT EXISTS");
        let first = self.name()?;
        if !self.eat(".") {
            return Ok(first);
        }
        if first.eq_ignore_ascii_case(MAIN) { self.name() } else { Err(pick("oggetto di un altro database", "object of another database").into()) }
    }

    /// What is inside the parentheses that open here.
    fn parens(&mut self) -> Result<&'t [Token<'a>], String> {
        let start = self.at + 1;
        let mut depth = 0;
        while let Some(t) = self.next() {
            depth += (t.text == "(") as i32 - (t.text == ")") as i32;
            if depth == 0 {
                return Ok(self.tokens.get(start..self.at - 1).unwrap_or_default());
            }
        }
        Err(not_modelled())
    }

    /// The type of a column, which may have none. `GENERATED ALWAYS` after it is not part of it.
    pub fn data_type(&mut self) -> &'t [Token<'a>] {
        let start = self.at;
        while self.peek().is_some_and(|t| t.used == Use::Type) && !self.sees("GENERATED ALWAYS") {
            self.at += 1;
        }
        if self.at > start && self.sees("(") {
            let _ = self.parens();
        }
        &self.tokens[start..self.at.min(self.tokens.len())]
    }

    fn conflict(&mut self) -> Option<String> {
        self.eat("ON CONFLICT").then(|| format!("ON CONFLICT {}", self.next().map_or("", |t| t.text).to_ascii_uppercase()))
    }

    /// Plain column names in parentheses, and whether `AUTOINCREMENT` follows them. An order or a collation
    /// is not in the model.
    fn columns(&mut self) -> Result<(Vec<String>, bool), String> {
        let mut items = self.parens()?;
        let auto = items.last().is_some_and(|t| t.used == Use::Word && t.is(AUTOINCREMENT));
        if auto {
            items = &items[..items.len() - 1];
        }
        let one = |item: &[Token]| match item {
            [name] => Ok(unquote(name.text)),
            [name, asc] if asc.is("ASC") => Ok(unquote(name.text)),
            _ => Err(not_modelled()),
        };
        Ok((items.split(|t| t.text == ",").map(one).collect::<Result<_, _>>()?, auto))
    }
}

fn not_modelled() -> String {
    pick("vincolo con opzioni che il modello non ha", "constraint with options that the model does not have").into()
}

/// The parts of a `CREATE INDEX`.
pub struct IndexParts<'a> {
    unique: bool,
    pub name: String,
    pub table: String,
    /// From the parenthesis that opens its columns.
    pub rest: Vec<Token<'a>>,
}

impl IndexParts<'_> {
    pub fn definition(&self, table: &str, rest: &str) -> String {
        format!("CREATE {}INDEX {} ON {} {rest}", if self.unique { "UNIQUE " } else { "" }, quote(&self.name), quote(table))
    }

    /// The elements that are a column, whatever their order.
    fn columns(&self) -> Vec<String> {
        let mut depth = 0;
        let mut out = vec![];
        for (i, t) in self.rest.iter().enumerate() {
            let next = self.rest.get(i + 1);
            let ends = next.is_some_and(|n| matches!(n.text, "," | ")") || ["COLLATE", "ASC", "DESC"].iter().any(|w| n.is(w)));
            if depth == 1 && t.used == Use::Name && matches!(self.rest[i - 1].text, "(" | ",") && ends {
                out.push(unquote(t.text));
            }
            depth += (t.text == "(") as i32 - (t.text == ")") as i32;
            if depth == 0 {
                break;
            }
        }
        out
    }
}

pub fn index_parts<'a>(tokens: &[Token<'a>]) -> Result<IndexParts<'a>, String> {
    let mut c = Cursor::new(tokens);
    c.eat("CREATE");
    let unique = c.eat("UNIQUE");
    if !c.eat("INDEX") {
        return Err(pick("indice non valido", "invalid index").into());
    }
    let name = c.object_name()?;
    c.eat("ON");
    let table = c.name()?;
    let rest = tokens[c.at..].to_vec();
    Ok(IndexParts { unique, name, table, rest })
}

/// The tokens without the name of their own table before a column: it would stay the old one after a rename.
fn unqualified<'a>(tokens: &[Token<'a>], table: &str) -> Vec<Token<'a>> {
    let dot = |i: usize| tokens.get(i).is_some_and(|t| t.text == ".");
    let own = |i: usize| dot(i + 1) && !(i > 0 && dot(i - 1)) && unquote(tokens[i].text).eq_ignore_ascii_case(table);
    let extra = |i: usize| own(i) || (i > 0 && dot(i) && own(i - 1));
    (0..tokens.len()).filter(|&i| !extra(i)).map(|i| tokens[i]).collect()
}

/// A constraint of a table, named once they are all known.
struct Part {
    name: Option<String>,
    /// What a name PostgreSQL would give is made of. For a check, the names it mentions.
    columns: Vec<String>,
    kind: PartKind,
    annotations: Vec<Annotation>,
    options: Vec<String>,
}

enum PartKind {
    Constraint(ConstraintKind),
    ForeignKey(ForeignKey),
}

fn table(name: &str, c: &mut Cursor, leading: &[Note], inner: &[Note]) -> Result<Table, String> {
    if !c.sees("(") {
        return Err(pick("tabella creata da una query", "table created from a query").into());
    }
    let mut t = Table::new(QName::new(MAIN, name));
    let body = c.parens()?;
    for o in c.tokens[c.at..].split(|t| t.text == ",") {
        t.native_options.push(write(o).to_ascii_uppercase());
    }
    t.native_options.retain(|o| !o.is_empty());
    t.native_options.sort();
    t.native_options.dedup();

    let mut b = Cursor::new(body);
    let mut parts: Vec<Part> = vec![];
    let mut read = 0; // the inner annotations given to an element so far
    while let Some(first) = b.peek() {
        if b.eat(",") {
            continue;
        }
        let until = inner.iter().take_while(|n| n.at < first.start).count();
        let own = &inner[read..until];
        read = until;
        if ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"].iter().any(|w| first.used == Use::Word && first.is(w)) {
            let given = b.eat("CONSTRAINT").then(|| b.name()).transpose()?;
            let mut p = constraint(&mut b, name, None)?.ok_or_else(not_modelled)?;
            p.name = given;
            p.annotations = own.iter().map(|n| Annotation::new(n.body.as_str())).collect();
            parts.push(p);
        } else {
            let mut col = column(&mut b, name, &mut parts)?;
            (col.comment, col.annotations) = comment_and_rest(own.iter());
            t.columns.push(col);
        }
    }
    (t.comment, t.annotations) = comment_and_rest(leading.iter().chain(&inner[read..]));
    name_parts(&mut t, parts)?;
    Ok(t)
}

fn column(b: &mut Cursor, table: &str, parts: &mut Vec<Part>) -> Result<Column, String> {
    let name = b.name()?;
    let data_type = write(b.data_type());
    let mut col = Column { not_null_name: None, name, data_type, not_null: false, default: None, identity: None, generated: None, collation: None, comment: None, native_options: vec![], annotations: vec![] };
    let own = parts.len();
    while b.peek().is_some_and(|t| t.text != ",") {
        let given = b.eat("CONSTRAINT").then(|| b.name()).transpose()?;
        if let Some(mut p) = constraint(b, table, Some(&col))? {
            p.name = given;
            parts.push(p);
            continue;
        }
        // The model has no place for the name of what follows, nor for a second one of the same.
        let once = if b.eat("NOT NULL") {
            let first = !std::mem::replace(&mut col.not_null, true);
            col.native_options.extend(b.conflict());
            first
        } else if b.eat("NULL") {
            b.conflict().is_none()
        } else if b.eat("DEFAULT") {
            let expr = if b.sees("(") {
                write(b.parens()?)
            } else {
                let start = b.at;
                b.at += if b.sees("-") || b.sees("+") { 2 } else { 1 };
                match b.tokens.get(start..b.at).ok_or_else(not_modelled)? {
                    // A keyword that is not a value is a text without its quotes.
                    [t] if !ends_value(t) => t.text.to_string(),
                    value => write(value),
                }
            };
            col.default.replace(expr).is_none()
        } else if b.eat("COLLATE") {
            col.collation.replace(quote(&b.name()?)).is_none()
        } else if b.eat("GENERATED ALWAYS AS") || b.eat("AS") {
            let expr = write(&unqualified(b.parens()?, table));
            let stored = b.eat("STORED");
            b.eat("VIRTUAL");
            col.generated.replace(Generated { expr, stored }).is_none()
        } else if let Some(Part { kind: PartKind::ForeignKey(fk), .. }) = parts[own..].last_mut() {
            deferrable(b, fk)?
        } else {
            false
        };
        if !once || given.is_some() {
            return Err(not_modelled());
        }
    }
    Ok(col)
}

/// `[NOT] DEFERRABLE [INITIALLY …]`, if it is there. SQLite never defers what is `NOT DEFERRABLE`.
fn deferrable(b: &mut Cursor, fk: &mut ForeignKey) -> Result<bool, String> {
    let not = b.eat("NOT DEFERRABLE");
    if !not && !b.eat("DEFERRABLE") {
        return Ok(false);
    }
    let deferred = b.eat("INITIALLY DEFERRED");
    b.eat("INITIALLY IMMEDIATE");
    fk.deferrable = !not;
    fk.initially_deferred = deferred && !not;
    Ok(true)
}

/// A key, a check or a foreign key, of the table or of `column`. `None` when something else comes.
fn constraint(b: &mut Cursor, table: &str, column: Option<&Column>) -> Result<Option<Part>, String> {
    let own = || column.map(|c| c.name.clone()).into_iter().collect::<Vec<_>>();
    let mut options = vec![];
    let (columns, kind) = if b.eat("PRIMARY KEY") {
        let (columns, mut auto) = if column.is_none() { b.columns()? } else { (own(), false) };
        // `INTEGER PRIMARY KEY DESC` is not the same as the key written apart: it does not name the rowid.
        if column.is_some() && !b.eat("ASC") && b.sees("DESC") {
            return Err(not_modelled());
        }
        let conflict = b.conflict();
        auto |= b.eat(AUTOINCREMENT);
        options.extend(auto.then(|| AUTOINCREMENT.to_string()).into_iter().chain(conflict));
        (vec![], ConstraintKind::PrimaryKey { columns })
    } else if b.eat("UNIQUE") {
        let columns = if column.is_none() { b.columns()?.0 } else { own() };
        options.extend(b.conflict());
        (columns.clone(), ConstraintKind::Unique { columns, nulls_not_distinct: false })
    } else if b.eat("CHECK") {
        let tokens = unqualified(b.parens()?, table);
        options.extend(b.conflict());
        (names_in(&tokens), ConstraintKind::Check { expr: write(&tokens) })
    } else if b.sees("FOREIGN KEY") || b.sees("REFERENCES") {
        let columns = if b.eat("FOREIGN KEY") { b.columns()?.0 } else { own() };
        let fk = foreign_key(b, columns.clone())?;
        return Ok(Some(Part { name: None, columns, kind: PartKind::ForeignKey(fk), annotations: vec![], options }));
    } else {
        return Ok(None);
    };
    Ok(Some(Part { name: None, columns, kind: PartKind::Constraint(kind), annotations: vec![], options }))
}

fn foreign_key(b: &mut Cursor, columns: Vec<String>) -> Result<ForeignKey, String> {
    b.eat("REFERENCES");
    let ref_table = QName::new(MAIN, b.name()?);
    let ref_columns = if b.sees("(") { b.columns()?.0 } else { vec![] };
    let none = FkAction::NoAction;
    let mut fk = ForeignKey { name: String::new(), columns, ref_table, ref_columns, on_delete: none, on_update: none, match_full: false, deferrable: false, initially_deferred: false, not_valid: false, comment: None, annotations: vec![] };
    loop {
        if b.eat("MATCH") {
            fk.match_full = b.eat("FULL");
            if !fk.match_full && !b.eat("SIMPLE") {
                return Err(not_modelled());
            }
            continue;
        }
        let to = if b.eat("ON DELETE") {
            &mut fk.on_delete
        } else if b.eat("ON UPDATE") {
            &mut fk.on_update
        } else {
            break;
        };
        let actions = [("NO ACTION", none), ("RESTRICT", FkAction::Restrict), ("CASCADE", FkAction::Cascade), ("SET NULL", FkAction::SetNull), ("SET DEFAULT", FkAction::SetDefault)];
        *to = actions.into_iter().find(|(words, _)| b.eat(words)).ok_or_else(not_modelled)?.1;
    }
    deferrable(b, &mut fk)?;
    // `ON INSERT` is valid and does nothing.
    if b.sees("ON") { Err(not_modelled()) } else { Ok(fk) }
}

/// Gives a name to the constraints without one, as PostgreSQL would, and to every column its own spelling.
fn name_parts(t: &mut Table, parts: Vec<Part>) -> Result<(), String> {
    let names: Vec<String> = t.columns.iter().map(|c| c.name.clone()).collect();
    let spelled = |columns: &mut Vec<String>| columns.iter_mut().for_each(|c| spell(c, &names));
    let mut taken = BTreeSet::new();
    if !parts.iter().filter_map(|p| p.name.as_ref()).all(|n| taken.insert(n.to_ascii_lowercase())) {
        return Err(pick("due vincoli con lo stesso nome", "two constraints with the same name").into());
    }
    for mut p in parts {
        spelled(&mut p.columns);
        let label = match &p.kind {
            PartKind::Constraint(ConstraintKind::PrimaryKey { .. }) => "pkey",
            PartKind::Constraint(ConstraintKind::Unique { .. }) => "key",
            PartKind::Constraint(ConstraintKind::Check { .. }) => {
                p.columns.retain(|c| names.contains(c));
                p.columns.sort();
                p.columns.dedup();
                p.columns = if p.columns.len() == 1 { p.columns } else { vec![] };
                "check"
            }
            PartKind::ForeignKey(_) => "fkey",
        };
        let name = p.name.unwrap_or_else(|| {
            let labels = std::iter::once(label.to_string()).chain((1..).map(|n| format!("{label}{n}")));
            labels.map(|l| object_name(&t.name.name, &p.columns.join("_"), &l)).find(|n| taken.insert(n.to_ascii_lowercase())).unwrap_or_default()
        });
        match p.kind {
            PartKind::Constraint(mut kind) => {
                if let ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } = &mut kind {
                    spelled(columns);
                }
                t.constraints.push(Constraint { name, kind, native_options: p.options, comment: None, annotations: p.annotations });
            }
            PartKind::ForeignKey(mut fk) => {
                spelled(&mut fk.columns);
                t.foreign_keys.push(ForeignKey { name, annotations: p.annotations, ..fk });
            }
        }
    }
    Ok(())
}

/// Gives a name the spelling it has among `names`, if it is there.
pub fn spell(name: &mut String, names: &[String]) {
    if let Some(n) = names.iter().find(|n| n.eq_ignore_ascii_case(name)) {
        name.clone_from(n);
    }
}
