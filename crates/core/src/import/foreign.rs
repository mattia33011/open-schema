//! DDL from other dialects (MySQL, MariaDB, SQL Server, SQLite) converted to Postgres Schema SQL
//! (SPEC §3.5). `sqlparser` reads the source; the mapping below writes Postgres text, which must
//! then be accepted by the real Postgres parser (`pg_query`) through the normal reader.

use super::Level;
use crate::model::{QName, Table};
use crate::sql::pg::{literal, quote_ident, quote_qname};
use crate::sql::rewrite::canonical_expr;
use serde::{Deserialize, Serialize};
use sqlparser::ast::{
    AlterTableOperation, ColumnDef, ColumnOption, CommentDef, CreateIndex, CreateTable, Expr, ForeignKeyConstraint, IndexColumn, ObjectName, ObjectNamePart,
    ReferentialAction, SqlOption, Statement, TableConstraint,
};
use sqlparser::dialect::{Dialect, MsSqlDialect, MySqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer, Whitespace};
use std::collections::BTreeSet;

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceDialect {
    Mysql,
    Mariadb,
    Mssql,
    Sqlite,
}

impl SourceDialect {
    fn parser(self) -> Box<dyn Dialect> {
        match self {
            Self::Mysql | Self::Mariadb => Box::new(MySqlDialect {}),
            Self::Mssql => Box::new(MsSqlDialect {}),
            Self::Sqlite => Box::new(SQLiteDialect {}),
        }
    }
}

/// How source names become Postgres names. Both on by default: Postgres folds unquoted names to
/// lowercase, so `ProductId` would otherwise need quotes in every query.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameStyle {
    pub lowercase: bool,
    /// `ProductId` → `product_id`, `HTTPServer` → `http_server`, `My Type` → `my_type`.
    pub snake_case: bool,
}

impl Default for NameStyle {
    fn default() -> Self {
        Self { lowercase: true, snake_case: true }
    }
}

impl NameStyle {
    pub fn apply(self, name: &str) -> String {
        let mut out = String::new();
        if self.snake_case {
            let chars: Vec<char> = name.chars().collect();
            for (i, &c) in chars.iter().enumerate() {
                // Spaces and hyphens are word breaks too: `My Type` → `my_type`.
                if c.is_whitespace() || c == '-' {
                    if !out.ends_with('_') && !out.is_empty() {
                        out.push('_');
                    }
                    continue;
                }
                if c.is_uppercase() && i > 0 {
                    let prev = chars[i - 1];
                    let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
                    if prev != '_' && !prev.is_whitespace() && prev != '-' && (prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower)) {
                        out.push('_');
                    }
                }
                out.push(c);
            }
        } else {
            out.push_str(name);
        }
        if self.lowercase { out.to_lowercase() } else { out }
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvNote {
    pub level: Level,
    pub message: String,
}

/// A replacement the user can accept for something that has no direct translation.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alternative {
    pub message: String,
    /// Postgres statements to add if accepted.
    pub sql: String,
}

/// One source statement and what it became.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvertedStatement {
    /// 1-based lines of the statement in the source.
    pub line: u32,
    pub end_line: u32,
    /// Postgres Schema SQL, empty when nothing was produced.
    pub postgres: String,
    /// Worst note: `info` when the conversion is exact.
    pub level: Level,
    pub notes: Vec<ConvNote>,
    pub alternatives: Vec<Alternative>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conversion {
    pub dialect: SourceDialect,
    pub statements: Vec<ConvertedStatement>,
    /// The tables the accepted statements define, as the model reads them.
    pub tables: Vec<Table>,
}

/// Guesses the dialect from tell-tale syntax; MySQL when nothing stands out.
pub fn detect(sql: &str) -> SourceDialect {
    let up = sql.to_ascii_uppercase();
    let has = |s: &str| up.contains(s);
    if sql.contains('[') && (has("NVARCHAR") || has("IDENTITY(") || has("\nGO") || has("[DBO]") || has("CLUSTERED")) || has("NVARCHAR(MAX)") {
        SourceDialect::Mssql
    } else if has("AUTOINCREMENT") || has("WITHOUT ROWID") || has("PRAGMA ") {
        SourceDialect::Sqlite
    } else if has("MARIADB") || has("ENGINE=ARIA") {
        SourceDialect::Mariadb
    } else {
        SourceDialect::Mysql
    }
}

/// Statement being converted: Postgres text and notes.
struct Out {
    sql: Vec<String>,
    notes: Vec<ConvNote>,
    alternatives: Vec<Alternative>,
}

impl Out {
    fn note(&mut self, level: Level, message: impl Into<String>) {
        self.notes.push(ConvNote { level, message: message.into() });
    }
}

/// Converts a whole script. Each statement is parsed on its own, so one bad statement does not
/// stop the rest. Tables go to `schema` (MySQL databases and SQL Server's `dbo` become it).
pub fn convert(source: &str, dialect: SourceDialect, schema: &str, style: NameStyle) -> Conversion {
    let text = without_go(source);
    let mut cx = Cx { dialect, style, known: BTreeSet::new(), schema: schema.to_string(), names: BTreeSet::new() };
    let mut statements = vec![];
    for (line, end_line, chunk) in split(&text, dialect) {
        let mut out = Out { sql: vec![], notes: vec![], alternatives: vec![] };
        let chunk = if dialect == SourceDialect::Mssql { without_clustered(&chunk) } else { chunk };
        match Parser::parse_sql(&*dialect.parser(), &chunk) {
            Ok(parsed) => {
                for st in parsed {
                    cx.statement(&st, &mut out);
                }
            }
            Err(_) if is_routine(&chunk) => out.note(Level::Lost, routine()),
            Err(_) if is_session(&chunk) => out.note(Level::Info, crate::lang::pick("istruzione non di schema ignorata", "statement that is not about the schema, ignored")),
            Err(e) => out.note(Level::Lost, crate::tr!("istruzione non riconosciuta: {e}", "statement not recognized: {e}")),
        }
        let mut postgres = out.sql.join("\n\n");
        if !postgres.is_empty() {
            // The real Postgres parser has the last word.
            if let Err(e) = crate::sql::parse_file(&postgres) {
                out.note(Level::Lost, crate::tr!("risultato non valido per Postgres: {e}", "result not valid for Postgres: {e}"));
                postgres.clear();
            }
        }
        let level = out.notes.iter().map(|n| n.level).max().unwrap_or(Level::Info);
        statements.push(ConvertedStatement { line, end_line, postgres, level, notes: out.notes, alternatives: out.alternatives });
    }
    let parsed: Vec<_> = statements.iter().filter(|s| !s.postgres.is_empty()).filter_map(|s| crate::sql::parse_file(&s.postgres).ok()).flat_map(|(s, _)| s).collect();
    let (model, _) = crate::sql::assemble(vec![("import.sql".into(), parsed)]);
    Conversion { dialect, statements, tables: model.tables.into_values().collect() }
}

fn routine() -> &'static str {
    crate::lang::pick("trigger o routine: va riscritta in PL/pgSQL", "trigger or routine: it must be rewritten in PL/pgSQL")
}

/// Session settings that some dialects' parsers do not know (`PRAGMA`, `SET … ON`).
fn is_session(chunk: &str) -> bool {
    let first = chunk.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
    matches!(first.as_str(), "PRAGMA" | "SET" | "USE" | "PRINT" | "EXEC" | "EXECUTE")
}

/// `CREATE [OR REPLACE] [DEFINER=…] TRIGGER/PROCEDURE/FUNCTION/EVENT`.
fn is_routine(chunk: &str) -> bool {
    let up = chunk.to_ascii_uppercase();
    let head: Vec<&str> = up.split_whitespace().take(6).collect();
    head.first() == Some(&"CREATE") && head.iter().any(|w| matches!(*w, "TRIGGER" | "PROCEDURE" | "FUNCTION" | "EVENT"))
}

/// SQL Server's batch separator is not SQL: a line holding only `GO` ends a statement.
fn without_go(s: &str) -> String {
    s.lines().map(|l| if l.trim().eq_ignore_ascii_case("go") { ";" } else { l }).collect::<Vec<_>>().join("\n")
}

/// `CLUSTERED` / `NONCLUSTERED` are SQL Server storage choices that Postgres has no use for, and
/// `sqlparser` does not accept them on `CREATE INDEX`.
fn without_clustered(chunk: &str) -> String {
    let Ok(tokens) = Tokenizer::new(&MsSqlDialect {}, chunk).tokenize() else { return chunk.to_string() };
    tokens
        .iter()
        .filter(|t| !matches!(t, Token::Word(w) if w.quote_style.is_none() && (w.value.eq_ignore_ascii_case("clustered") || w.value.eq_ignore_ascii_case("nonclustered"))))
        .map(|t| t.to_string())
        .collect()
}

/// Splits a script into statements: (first line, last line, text). MySQL `DELIMITER` blocks are
/// cut on their own delimiter; elsewhere the dialect's tokenizer splits on top-level `;`, keeping
/// strings, comments and `BEGIN … END` bodies of CREATE statements whole.
fn split(text: &str, dialect: SourceDialect) -> Vec<(u32, u32, String)> {
    let mut out = vec![];
    // Lines of DELIMITER blocks are blanked in `normal`, so its line numbers stay the source's.
    let mut normal = vec![];
    let mut delim: Option<String> = None;
    let mut block: Option<(u32, String)> = None;
    for (i, line) in text.lines().enumerate() {
        let n = i as u32 + 1;
        let t = line.trim();
        if t.get(..10).is_some_and(|p| p.eq_ignore_ascii_case("delimiter ")) {
            let d = t[10..].trim().to_string();
            delim = (d != ";").then_some(d);
            normal.push("");
            continue;
        }
        match &delim {
            Some(d) => {
                let (start, buf) = block.get_or_insert((n, String::new()));
                buf.push_str(line);
                buf.push('\n');
                if t.ends_with(d.as_str()) {
                    let body = buf.trim_end().trim_end_matches(d.as_str()).trim().to_string();
                    if !body.is_empty() {
                        out.push((*start, n, body));
                    }
                    block = None;
                }
                normal.push("");
            }
            None => normal.push(line),
        }
    }
    out.extend(split_tokens(&normal.join("\n"), dialect));
    out.sort_by_key(|(l, _, _)| *l);
    out
}

fn split_tokens(text: &str, dialect: SourceDialect) -> Vec<(u32, u32, String)> {
    let d = dialect.parser();
    let tokens = match Tokenizer::new(&*d, text).tokenize_with_location() {
        Ok(t) => t,
        Err(_) => return vec![(1, text.lines().count().max(1) as u32, text.to_string())],
    };
    let word = |t: &Token, w: &str| matches!(t, Token::Word(x) if x.quote_style.is_none() && x.value.eq_ignore_ascii_case(w));
    let mut out = vec![];
    let mut cur = String::new();
    let mut first: Option<u32> = None;
    let mut creating = false;
    let mut depth = 0u32;
    let mut last = 1;
    for (i, t) in tokens.iter().enumerate() {
        match &t.token {
            Token::SemiColon if depth == 0 => {
                if let Some(f) = first.take() {
                    out.push((f, last, std::mem::take(&mut cur)));
                }
                cur.clear();
                creating = false;
            }
            Token::Whitespace(_) => cur.push_str(&t.token.to_string()),
            tok => {
                if first.is_none() {
                    first = Some(t.span.start.line as u32);
                    creating = word(tok, "create");
                    cur.clear();
                }
                if creating && (word(tok, "begin") || word(tok, "case")) {
                    depth += 1;
                } else if creating && word(tok, "end") {
                    // `END IF` / `END LOOP` close blocks that were not counted.
                    let next = tokens[i + 1..].iter().find(|t| !matches!(t.token, Token::Whitespace(_)));
                    if !next.is_some_and(|n| ["if", "loop", "while", "repeat"].iter().any(|w| word(&n.token, w))) {
                        depth = depth.saturating_sub(1);
                    }
                }
                last = t.span.end.line as u32;
                cur.push_str(&tok.to_string());
            }
        }
    }
    if let Some(f) = first {
        out.push((f, last, cur));
    }
    out
}

struct Cx {
    dialect: SourceDialect,
    style: NameStyle,
    /// Table and column names seen so far, lowercase, as written in the source.
    known: BTreeSet<String>,
    schema: String,
    /// Names used so far: indexes, primary keys and UNIQUE share one namespace per schema
    /// (they are relations); CHECK and FK names only need to be unique per table (`table|name`).
    names: BTreeSet<String>,
}

/// Mapped column type.
struct Ty {
    sql: String,
    /// CHECK replacing an ENUM or SET.
    check: Option<String>,
    boolean: bool,
    /// A MySQL SET, now `text[]`: its string defaults (`'a,b'`) become arrays.
    set: bool,
}

fn ident(style: NameStyle, i: &sqlparser::ast::Ident) -> String {
    style.apply(&i.value)
}

fn parts(style: NameStyle, n: &ObjectName) -> Vec<String> {
    n.0.iter()
        .map(|p| match p {
            ObjectNamePart::Identifier(i) => ident(style, i),
            other => other.to_string(),
        })
        .collect()
}

impl Cx {
    /// Source table names to Postgres: the last part is the table; a SQL Server schema other than
    /// `dbo` is kept, anything else goes to the target schema.
    fn table_name(&self, n: &ObjectName) -> QName {
        let p = parts(self.style, n);
        let table = p.last().cloned().unwrap_or_default();
        let schema = match (self.dialect, p.len()) {
            (SourceDialect::Mssql, l) if l >= 2 && !p[l - 2].eq_ignore_ascii_case("dbo") => p[l - 2].clone(),
            _ => self.schema.clone(),
        };
        QName::new(schema, table)
    }

    /// A free name for an index or constraint: `name`, or `<table>_<name>` when taken.
    /// A free name: `wanted` (or `fallback`), else `<table>_<name>`. `relation`: an index, primary
    /// key or UNIQUE (schema-wide names); otherwise a CHECK or FK (names per table).
    fn name(&mut self, out: &mut Out, table: &QName, wanted: Option<String>, fallback: String, relation: bool) -> String {
        let base = wanted.filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("primary")).unwrap_or(fallback);
        let key = |n: &str| if relation { n.to_lowercase() } else { format!("{}|{}", table, n.to_lowercase()) };
        let mut name = base.clone();
        if self.names.contains(&key(&name)) {
            name = format!("{}_{base}", table.name);
            out.note(Level::Warning, crate::tr!("nome {base} già usato: rinominato {name}", "name {base} already used: renamed to {name}"));
        }
        let mut n = 2;
        while self.names.contains(&key(&name)) {
            name = format!("{}_{base}_{n}", table.name);
            n += 1;
        }
        self.names.insert(key(&name));
        name
    }

    fn statement(&mut self, st: &Statement, out: &mut Out) {
        match st {
            Statement::CreateTable(ct) => self.create_table(ct, out),
            Statement::CreateIndex(ci) => self.create_index(ci, out),
            Statement::AlterTable(at) => {
                let q = self.table_name(&at.name);
                for op in &at.operations {
                    match op {
                        AlterTableOperation::AddConstraint { constraint, not_valid } => {
                            let mut body = vec![];
                            let mut after = vec![];
                            self.constraint(&q, constraint, &mut body, &mut after, out);
                            let nv = if *not_valid { " NOT VALID" } else { "" };
                            out.sql.extend(body.into_iter().map(|b| format!("ALTER TABLE {} ADD {}{nv};", quote_qname(&q), b.trim())));
                            out.sql.extend(after);
                        }
                        AlterTableOperation::AddColumn { column_def, .. } => {
                            self.known.insert(column_def.name.value.to_lowercase());
                            let mut checks = vec![];
                            let mut after = vec![];
                            match self.column(&q, column_def, &mut checks, &mut after, out) {
                                Some(c) => out.sql.push(format!("ALTER TABLE {} ADD COLUMN {};", quote_qname(&q), c.trim())),
                                None => continue,
                            }
                            out.sql.extend(checks.into_iter().map(|c| format!("ALTER TABLE {} ADD {};", quote_qname(&q), c.trim())));
                            out.sql.extend(after);
                        }
                        other => out.note(Level::Lost, crate::tr!("ALTER TABLE non convertito: {other}", "ALTER TABLE not converted: {other}")),
                    }
                }
            }
            Statement::Drop { .. } => out.note(Level::Info, "DROP ignorato: l'import aggiunge oggetti"),
            Statement::Set(_) | Statement::Use(_) | Statement::Insert(_) | Statement::LockTables { .. } | Statement::UnlockTables | Statement::StartTransaction { .. } | Statement::Commit { .. } => {
                out.note(Level::Info, crate::lang::pick("istruzione non di schema ignorata", "statement that is not about the schema, ignored"))
            }
            Statement::CreateDatabase { .. } | Statement::CreateSchema { .. } => out.note(Level::Info, crate::lang::pick("database o schema ignorato: le tabelle vanno nello schema scelto", "database or schema ignored: the tables go into the chosen schema")),
            Statement::CreateView(v) => match self.rewrite_statement(&st.to_string(), &self.table_name(&v.name).name, out) {
                Ok(sql) => {
                    out.note(Level::Warning, crate::lang::pick("vista tradotta parola per parola: verificarne la query", "view translated word for word: check its query"));
                    out.sql.push(format!("{sql};"));
                }
                Err(e) => out.note(Level::Lost, crate::tr!("vista non convertita: {e}", "view not converted: {e}")),
            },
            other if is_routine(&other.to_string()) => out.note(Level::Lost, routine()),
            other => {
                let kind = other.to_string().split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                out.note(Level::Lost, crate::tr!("{kind}: non convertibile automaticamente", "{kind}: cannot be converted automatically"));
            }
        }
    }

    fn create_table(&mut self, ct: &CreateTable, out: &mut Out) {
        let q = self.table_name(&ct.name);
        if ct.query.is_some() || ct.like.is_some() {
            out.note(Level::Lost, crate::lang::pick("CREATE TABLE … AS/LIKE non convertibile", "CREATE TABLE … AS/LIKE cannot be converted"));
            return;
        }
        for i in ct.name.0.iter().filter_map(|p| match p {
            ObjectNamePart::Identifier(i) => Some(i),
            _ => None,
        }).chain(ct.columns.iter().map(|c| &c.name)) {
            self.known.insert(i.value.to_lowercase());
        }
        let mut lines = vec![];
        let mut after = vec![];
        let mut checks = vec![];
        let mut seen = BTreeSet::new();
        if let Some(c) = ct.columns.iter().find(|c| !seen.insert(ident(self.style, &c.name))) {
            out.note(Level::Lost, crate::tr!("due colonne diventano {}: tabella non convertita", "two columns become {}: table not converted", ident(self.style, &c.name)));
            return;
        }
        let renamed: Vec<String> = ct.name.0.iter().filter_map(|p| match p {
            ObjectNamePart::Identifier(i) => Some(i),
            _ => None,
        }).chain(ct.columns.iter().map(|c| &c.name)).filter(|i| ident(self.style, i) != i.value).map(|i| format!("{} → {}", i.value, ident(self.style, i))).collect();
        if !renamed.is_empty() {
            out.note(Level::Info, crate::tr!("nomi convertiti: {}", "names converted: {}", renamed.join(", ")));
        }
        for c in &ct.columns {
            if let Some(l) = self.column(&q, c, &mut checks, &mut after, out) {
                lines.push(l);
            }
        }
        for tc in &ct.constraints {
            self.constraint(&q, tc, &mut lines, &mut after, out);
        }
        lines.extend(checks);
        let mut ignored = vec![];
        let opts = match &ct.table_options {
            sqlparser::ast::CreateTableOptions::Plain(o) | sqlparser::ast::CreateTableOptions::Options(o) | sqlparser::ast::CreateTableOptions::With(o) => o.as_slice(),
            _ => &[],
        };
        for o in opts {
            match o {
                SqlOption::Comment(c) => after.push(table_comment(&q, c)),
                other => {
                    if let SqlOption::KeyValue { key, value } = other
                        && key.to_string().to_ascii_uppercase().ends_with("COLLATE")
                        && ignores_case(&value.to_string())
                    {
                        // It counts for the text columns that do not state their own.
                        let own = |c: &ColumnDef| c.options.iter().any(|o| matches!(o.option, ColumnOption::Collation(_) | ColumnOption::CharacterSet(_)));
                        let text = |c: &ColumnDef| {
                            let ty = c.data_type.to_string().to_ascii_uppercase();
                            let base = ty.split('(').next().unwrap_or_default();
                            base.contains("CHAR") || base.contains("TEXT")
                        };
                        let columns: Vec<String> = ct.columns.iter().filter(|c| text(c) && !own(c)).map(|c| ident(self.style, &c.name)).collect();
                        if !columns.is_empty() {
                            collation_note(&columns.join(", "), &value.to_string(), out);
                        }
                    }
                    ignored.push(other.to_string());
                }
            }
        }
        if !ignored.is_empty() {
            out.note(Level::Info, crate::tr!("opzioni di tabella ignorate: {}", "table options ignored: {}", ignored.join(", ")));
        }
        if self.dialect == SourceDialect::Sqlite && ct.to_string().to_ascii_uppercase().contains("WITHOUT ROWID") {
            out.note(Level::Info, crate::lang::pick("WITHOUT ROWID ignorato", "WITHOUT ROWID ignored"));
        }
        out.sql.push(format!("CREATE TABLE {} (\n  {}\n);", quote_qname(&q), lines.join(",\n  ")));
        out.sql.extend(after);
    }

    /// One column; constraints it declares go to `checks` (table level) or `after` (FKs).
    fn column(&mut self, q: &QName, c: &ColumnDef, checks: &mut Vec<String>, after: &mut Vec<String>, out: &mut Out) -> Option<String> {
        let name = ident(self.style, &c.name);
        let ty = self.map_type(&name, &c.data_type.to_string(), out)?;
        let mut def = format!("{} {}", quote_ident(&name), ty.sql);
        let mut not_null = false;
        let mut default = None;
        let mut identity = false;
        let mut generated = None;
        if let Some(chk) = &ty.check {
            let cname = self.name(out, q, None, format!("{}_{name}_check", q.name), false);
            checks.push(format!("CONSTRAINT {} CHECK ({chk})", quote_ident(&cname)));
        }
        for o in &c.options {
            match &o.option {
                ColumnOption::Null => {}
                ColumnOption::NotNull => not_null = true,
                ColumnOption::Default(e) => match hexadecimal_default(e, &c.data_type.to_string(), &ty.sql).map_or_else(|| self.expr(e, ty.boolean, out), Ok) {
                    Ok(x) if x.eq_ignore_ascii_case("null") => {}
                    Ok(x) if x.starts_with("'0000-00-00") => out.note(Level::Warning, crate::tr!("{name}: la data zero di MySQL non esiste in Postgres: DEFAULT tolto", "{name}: MySQL's zero date does not exist in Postgres: DEFAULT removed")),
                    Ok(x) if ty.set && x.starts_with('\'') => {
                        let values: Vec<String> = x.trim_matches('\'').split(',').filter(|v| !v.is_empty()).map(literal).collect();
                        default = Some(format!("ARRAY[{}]::text[]", values.join(", ")));
                    }
                    Ok(x) => default = Some(x),
                    Err(err) => out.note(Level::Lost, crate::tr!("{name}: DEFAULT non convertito ({err})", "{name}: DEFAULT not converted ({err})")),
                },
                ColumnOption::PrimaryKey(_) => {
                    checks.push(format!("PRIMARY KEY ({})", quote_ident(&name)));
                    not_null = true;
                    if self.dialect == SourceDialect::Sqlite && ty.sql == "integer" && c.options.iter().all(|o| !matches!(o.option, ColumnOption::DialectSpecific(_))) {
                        out.note(Level::Warning, crate::tr!("{name}: INTEGER PRIMARY KEY in SQLite numera le righe da solo: aggiunto IDENTITY", "{name}: INTEGER PRIMARY KEY in SQLite numbers the rows by itself: IDENTITY added"));
                        identity = true;
                    }
                }
                ColumnOption::Unique(_) => {
                    let cname = self.name(out, q, o.name.as_ref().map(|i| ident(self.style, i)), format!("{}_{name}_key", q.name), true);
                    checks.push(format!("CONSTRAINT {} UNIQUE ({})", quote_ident(&cname), quote_ident(&name)));
                }
                ColumnOption::ForeignKey(fk) => {
                    let mut fk = fk.clone();
                    fk.columns = vec![c.name.clone()];
                    if let Some(s) = self.foreign_key(q, &fk, out) {
                        after.push(s);
                    }
                }
                ColumnOption::Check(chk) => match self.expr(&chk.expr, false, out) {
                    Ok(x) => checks.push(format!("CHECK ({x})")),
                    Err(e) => out.note(Level::Lost, crate::tr!("{name}: CHECK non convertito ({e})", "{name}: CHECK not converted ({e})")),
                },
                ColumnOption::DialectSpecific(tokens) if tokens.iter().any(|t| matches!(t, Token::Word(w) if w.value.eq_ignore_ascii_case("auto_increment") || w.value.eq_ignore_ascii_case("autoincrement"))) => identity = true,
                ColumnOption::Identity(kind) => {
                    identity = true;
                    let shown = kind.to_string();
                    if shown.contains('(') && !shown.contains("(1, 1)") && !shown.contains("(1,1)") {
                        out.note(Level::Warning, crate::tr!("{name}: {shown} → IDENTITY con inizio e passo predefiniti", "{name}: {shown} → IDENTITY with default start and step"));
                    }
                }
                ColumnOption::CharacterSet(cs) => out.note(Level::Info, crate::tr!("{name}: CHARACTER SET {cs} ignorato (Postgres usa la codifica del database)", "{name}: CHARACTER SET {cs} ignored (Postgres uses the database encoding)")),
                ColumnOption::Collation(co) => collation_note(&name, &co.to_string(), out),
                ColumnOption::Comment(text) => after.push(format!("COMMENT ON COLUMN {}.{} IS {};", quote_qname(q), quote_ident(&name), literal(text))),
                ColumnOption::OnUpdate(e) => {
                    out.note(Level::Lost, crate::tr!("{name}: ON UPDATE {e} non esiste in Postgres", "{name}: ON UPDATE {e} does not exist in Postgres"));
                    let f = format!("{}_{}_touch", q.name, name);
                    let fq = quote_qname(&QName::new(&q.schema, &f));
                    out.alternatives.push(Alternative {
                        message: crate::tr!("Aggiorna {name} con un trigger BEFORE UPDATE", "Update {name} with a BEFORE UPDATE trigger"),
                        sql: format!(
                            "CREATE FUNCTION {fq}() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n  NEW.{} := now();\n  RETURN NEW;\nEND\n$$;\n\nCREATE TRIGGER {} BEFORE UPDATE ON {} FOR EACH ROW EXECUTE FUNCTION {fq}();",
                            quote_ident(&name),
                            quote_ident(&f),
                            quote_qname(q)
                        ),
                    });
                }
                ColumnOption::Generated { generation_expr: Some(e), generation_expr_mode, .. } => match self.generation_expr(e, &name, out) {
                    Ok(x) => {
                        let stored = !matches!(generation_expr_mode, Some(sqlparser::ast::GeneratedExpressionMode::Virtual));
                        generated = Some(format!("GENERATED ALWAYS AS ({x}) {}", if stored { "STORED" } else { "VIRTUAL" }));
                    }
                    Err(err) => out.note(Level::Lost, crate::tr!("{name}: colonna generata non convertita ({err})", "{name}: generated column not converted ({err})")),
                },
                ColumnOption::Generated { .. } => identity = true,
                other => out.note(Level::Lost, crate::tr!("{name}: opzione {other} non convertita", "{name}: option {other} not converted")),
            }
        }
        if identity {
            if ty.sql.starts_with("integer") || ty.sql.starts_with("bigint") || ty.sql.starts_with("smallint") {
                def.push_str(" GENERATED BY DEFAULT AS IDENTITY");
                default = None;
            } else {
                out.note(Level::Lost, crate::tr!("{name}: IDENTITY su {} non possibile", "{name}: IDENTITY on {} is not possible", ty.sql));
            }
        }
        if let Some(g) = generated {
            def.push_str(&format!(" {g}"));
        } else if let Some(d) = default {
            def.push_str(&format!(" DEFAULT {d}"));
        }
        if not_null {
            def.push_str(" NOT NULL");
        }
        Some(def)
    }

    fn constraint(&mut self, q: &QName, tc: &TableConstraint, lines: &mut Vec<String>, after: &mut Vec<String>, out: &mut Out) {
        match tc {
            TableConstraint::PrimaryKey(pk) => {
                let Some(cols) = key_columns(self.style, &pk.columns, out) else { return };
                match pk.name.as_ref().map(|i| ident(self.style, i)).filter(|n| !n.eq_ignore_ascii_case("primary")) {
                    Some(n) => {
                        let n = self.name(out, q, Some(n), String::new(), true);
                        lines.push(format!("CONSTRAINT {} PRIMARY KEY ({cols})", quote_ident(&n)));
                    }
                    None => lines.push(format!("PRIMARY KEY ({cols})")),
                }
            }
            TableConstraint::Unique(u) => {
                let Some(cols) = key_columns(self.style, &u.columns, out) else { return };
                let wanted = u.name.as_ref().or(u.index_name.as_ref()).map(|i| ident(self.style, i));
                let n = self.name(out, q, wanted, format!("{}_{}_key", q.name, plain_cols(self.style, &u.columns)), true);
                lines.push(format!("CONSTRAINT {} UNIQUE ({cols})", quote_ident(&n)));
            }
            TableConstraint::ForeignKey(fk) => {
                if let Some(s) = self.foreign_key(q, fk, out) {
                    after.push(s);
                }
            }
            TableConstraint::Check(c) => match self.expr(&c.expr, false, out) {
                Ok(x) if is_json_valid(&x) => out.note(Level::Info, crate::lang::pick("CHECK json_valid tolto: jsonb è sempre JSON valido", "CHECK json_valid removed: jsonb is always valid JSON")),
                Ok(x) => {
                    let n = c.name.as_ref().map(|i| ident(self.style, i)).map(|n| self.name(out, q, Some(n), String::new(), false));
                    lines.push(match n {
                        Some(n) => format!("CONSTRAINT {} CHECK ({x})", quote_ident(&n)),
                        None => format!("CHECK ({x})"),
                    });
                }
                Err(e) => out.note(Level::Lost, crate::tr!("CHECK non convertito ({e})", "CHECK not converted ({e})")),
            },
            TableConstraint::Index(ix) => {
                let cols = self.index_columns(&ix.columns, out);
                let n = self.name(out, q, ix.name.as_ref().map(|i| ident(self.style, i)), format!("{}_{}_idx", q.name, plain_cols(self.style, &ix.columns)), true);
                let trailing = ix.index_options.iter().find_map(|o| match o {
                    sqlparser::ast::IndexOption::Using(t) => Some(t),
                    _ => None,
                });
                let using = ix.index_type.as_ref().or(trailing).map(|t| t.to_string().to_lowercase()).filter(|t| t != "btree").map(|t| format!(" USING {t}")).unwrap_or_default();
                after.push(format!("CREATE INDEX {} ON {}{using} ({cols});", quote_ident(&n), quote_qname(q)));
            }
            TableConstraint::FulltextOrSpatial(f) => {
                let n = f.opt_index_name.as_ref().map(|i| ident(self.style, i)).unwrap_or_else(|| format!("{}_fts", q.name));
                if f.fulltext {
                    out.note(Level::Lost, crate::tr!("FULLTEXT {n} non esiste in Postgres", "FULLTEXT {n} does not exist in Postgres"));
                    let doc = f.columns.iter().map(|c| format!("coalesce({}, '')", self.expr(&c.column.expr, false, out).unwrap_or_default())).collect::<Vec<_>>().join(" || ' ' || ");
                    out.alternatives.push(Alternative {
                        message: crate::tr!("Indice GIN su to_tsvector al posto di FULLTEXT {n}", "GIN index on to_tsvector in place of FULLTEXT {n}"),
                        sql: format!("CREATE INDEX {} ON {} USING gin (to_tsvector('simple', {doc}));", quote_ident(&n), quote_qname(q)),
                    });
                } else {
                    out.note(Level::Lost, crate::tr!("SPATIAL {n}: serve PostGIS, non convertito", "SPATIAL {n}: needs PostGIS, not converted"));
                }
            }
            other => out.note(Level::Lost, crate::tr!("vincolo non convertito: {other}", "constraint not converted: {other}")),
        }
    }

    fn foreign_key(&mut self, q: &QName, fk: &ForeignKeyConstraint, out: &mut Out) -> Option<String> {
        let target = self.table_name(&fk.foreign_table);
        let cols: Vec<String> = fk.columns.iter().map(|c| quote_ident(&ident(self.style, c))).collect();
        let refs: Vec<String> = fk.referred_columns.iter().map(|c| quote_ident(&ident(self.style, c))).collect();
        if refs.is_empty() {
            out.note(Level::Lost, crate::tr!("FK verso {target} senza colonne di riferimento: non convertita", "FK to {target} without referenced columns: not converted"));
            return None;
        }
        let n = self.name(out, q, fk.name.as_ref().map(|i| ident(self.style, i)), format!("{}_{}_fkey", q.name, fk.columns.iter().map(|i| ident(self.style, i)).collect::<Vec<_>>().join("_")), false);
        let mut s = format!("ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})", quote_qname(q), quote_ident(&n), cols.join(", "), quote_qname(&target), refs.join(", "));
        let action = |a: &ReferentialAction| match a {
            ReferentialAction::Cascade => "CASCADE",
            ReferentialAction::Restrict => "RESTRICT",
            ReferentialAction::SetNull => "SET NULL",
            ReferentialAction::SetDefault => "SET DEFAULT",
            ReferentialAction::NoAction => "NO ACTION",
        };
        if let Some(a) = &fk.on_delete {
            s.push_str(&format!(" ON DELETE {}", action(a)));
        }
        if let Some(a) = &fk.on_update {
            s.push_str(&format!(" ON UPDATE {}", action(a)));
        }
        Some(format!("{s};"))
    }

    fn create_index(&mut self, ci: &CreateIndex, out: &mut Out) {
        let q = self.table_name(&ci.table_name);
        let cols = self.index_columns(&ci.columns, out);
        let wanted = ci.name.as_ref().map(|n| parts(self.style, n).last().cloned().unwrap_or_default());
        let n = self.name(out, &q, wanted, format!("{}_{}_idx", q.name, plain_cols(self.style, &ci.columns)), true);
        let unique = if ci.unique { "UNIQUE " } else { "" };
        // MySQL writes `USING HASH` after the columns, as an index option.
        let trailing = ci.index_options.iter().find_map(|o| match o {
            sqlparser::ast::IndexOption::Using(t) => Some(t),
            _ => None,
        });
        let using = ci.using.as_ref().or(trailing).map(|t| t.to_string().to_lowercase()).filter(|t| t != "btree").map(|t| format!(" USING {t}")).unwrap_or_default();
        let include = if ci.include.is_empty() { String::new() } else { format!(" INCLUDE ({})", ci.include.iter().map(|i| quote_ident(&ident(self.style, i))).collect::<Vec<_>>().join(", ")) };
        let mut s = format!("CREATE {unique}INDEX {} ON {}{using} ({cols}){include}", quote_ident(&n), quote_qname(&q));
        if let Some(p) = &ci.predicate {
            match self.expr(p, false, out) {
                Ok(x) => s.push_str(&format!(" WHERE {x}")),
                Err(e) => {
                    out.note(Level::Lost, crate::tr!("condizione dell'indice non convertita ({e})", "index condition not converted ({e})"));
                    return;
                }
            }
        }
        if ci.index_options.iter().any(|o| !matches!(o, sqlparser::ast::IndexOption::Using(_))) || !ci.with.is_empty() {
            out.note(Level::Info, crate::lang::pick("opzioni dell'indice ignorate", "index options ignored"));
        }
        out.sql.push(format!("{s};"));
    }

    /// How a note names an indexed expression.
    fn shown(&self, e: &Expr) -> String {
        match e {
            Expr::Identifier(i) => ident(self.style, i),
            other => other.to_string(),
        }
    }

    /// Index columns; MySQL prefix lengths (`name(10)`) are dropped.
    fn index_columns(&self, cols: &[IndexColumn], out: &mut Out) -> String {
        cols.iter()
            .map(|c| {
                let mut dropped = vec![];
                let key = uncollated(&c.column.expr, &mut dropped);
                dropped.iter().for_each(|co| collation_note(&self.shown(key), co, out));
                let base = match key {
                    Expr::Identifier(i) => quote_ident(&ident(self.style, i)),
                    Expr::Function(f) if self.dialect != SourceDialect::Mssql && f.args.to_string().trim_matches(['(', ')']).parse::<u32>().is_ok() => {
                        let n = parts(self.style, &f.name).join(".");
                        out.note(Level::Warning, crate::tr!("lunghezza di prefisso su {n} ignorata: l'indice usa il valore intero", "prefix length on {n} ignored: the index uses the whole value"));
                        quote_ident(&n)
                    }
                    e => match self.expr(e, false, out) {
                        Ok(x) => format!("({x})"),
                        Err(_) => e.to_string(),
                    },
                };
                let order = c.column.options.to_string();
                let opclass = c.operator_class.as_ref().map(|o| format!(" {o}")).unwrap_or_default();
                format!("{base}{opclass}{}{}", if order.trim().is_empty() { "" } else { " " }, order.trim())
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// A source type in Postgres terms.
    fn map_type(&self, col: &str, src: &str, out: &mut Out) -> Option<Ty> {
        let up = src.to_ascii_uppercase();
        let (head, args) = match (up.find('('), up.rfind(')')) {
            (Some(a), Some(b)) if b > a => (up[..a].trim().to_string(), src[a + 1..b].to_string()),
            _ => (up.clone(), String::new()),
        };
        let base = head.split_whitespace().filter(|w| !matches!(*w, "UNSIGNED" | "SIGNED" | "ZEROFILL")).collect::<Vec<_>>().join(" ");
        let unsigned = up.contains("UNSIGNED");
        let nums: Vec<u32> = args.split(',').filter_map(|a| a.trim().parse().ok()).collect();
        let n = |d: &str| nums.first().map(|n| format!("{d}({n})")).unwrap_or_else(|| d.to_string());
        let approx = |out: &mut Out, msg: String| out.note(Level::Warning, format!("{col}: {msg}"));
        let mut ty = Ty { sql: String::new(), check: None, boolean: false, set: false };
        ty.sql = match base.as_str() {
            "TINYINT" if nums.first() == Some(&1) && self.dialect != SourceDialect::Mssql => {
                approx(out, crate::lang::pick("TINYINT(1) convertito in boolean", "TINYINT(1) converted to boolean").into());
                ty.boolean = true;
                "boolean".into()
            }
            "BIT" if self.dialect == SourceDialect::Mssql || nums.first().is_none_or(|n| *n == 1) => {
                ty.boolean = true;
                "boolean".into()
            }
            "BIT" => n("bit"),
            "TINYINT" => {
                if self.dialect != SourceDialect::Sqlite {
                    approx(out, crate::lang::pick("TINYINT convertito in smallint", "TINYINT converted to smallint").into());
                }
                "smallint".into()
            }
            "SMALLINT" | "INT2" if unsigned => "integer".into(),
            "SMALLINT" | "INT2" => "smallint".into(),
            "MEDIUMINT" if unsigned => "integer".into(),
            "MEDIUMINT" => {
                approx(out, crate::lang::pick("MEDIUMINT convertito in integer", "MEDIUMINT converted to integer").into());
                "integer".into()
            }
            "INT" | "INTEGER" | "INT4" if unsigned => {
                approx(out, crate::lang::pick("INT UNSIGNED convertito in bigint", "INT UNSIGNED converted to bigint").into());
                "bigint".into()
            }
            "INT" | "INTEGER" | "INT4" => "integer".into(),
            "BIGINT" | "INT8" if unsigned => {
                approx(out, crate::lang::pick("BIGINT UNSIGNED convertito in numeric(20)", "BIGINT UNSIGNED converted to numeric(20)").into());
                "numeric(20)".into()
            }
            "BIGINT" | "INT8" => "bigint".into(),
            "DECIMAL" | "NUMERIC" | "DEC" | "FIXED" => match nums.as_slice() {
                [p, s] => format!("numeric({p},{s})"),
                [p] => format!("numeric({p})"),
                _ => "numeric".into(),
            },
            "FLOAT" | "REAL" if self.dialect == SourceDialect::Sqlite => "double precision".into(),
            // SQL Server's FLOAT without precision is FLOAT(53); MySQL's REAL is DOUBLE.
            "FLOAT" if self.dialect == SourceDialect::Mssql && nums.first().is_none_or(|p| *p > 24) => "double precision".into(),
            "FLOAT" if nums.first().is_some_and(|p| *p > 24) => "double precision".into(),
            "REAL" if matches!(self.dialect, SourceDialect::Mysql | SourceDialect::Mariadb) => "double precision".into(),
            "FLOAT" | "REAL" | "FLOAT4" => "real".into(),
            "DOUBLE" | "DOUBLE PRECISION" | "FLOAT8" => "double precision".into(),
            "MONEY" | "SMALLMONEY" => {
                approx(out, crate::tr!("{base} convertito in numeric(19,4)", "{base} converted to numeric(19,4)"));
                "numeric(19,4)".into()
            }
            "CHAR" | "CHARACTER" | "NCHAR" if nums.first() == Some(&0) => {
                approx(out, crate::lang::pick("CHAR(0) non esiste in Postgres: char(1)", "CHAR(0) does not exist in Postgres: char(1)").into());
                "char(1)".into()
            }
            "CHAR" | "CHARACTER" | "NCHAR" => n("char"),
            "VARCHAR" | "CHARACTER VARYING" | "NVARCHAR" | "VARCHAR2" | "NVARCHAR2" if args.trim().eq_ignore_ascii_case("max") => "text".into(),
            "VARCHAR" | "CHARACTER VARYING" | "NVARCHAR" | "VARCHAR2" | "NVARCHAR2" => n("varchar"),
            "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "NTEXT" | "CLOB" | "STRING" => "text".into(),
            "ROWVERSION" => {
                approx(out, crate::lang::pick("ROWVERSION convertito in bytea: Postgres non lo aggiorna da solo", "ROWVERSION converted to bytea: Postgres does not update it by itself").into());
                "bytea".into()
            }
            "BINARY" | "VARBINARY" | "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" | "IMAGE" | "BYTEA" => "bytea".into(),
            "DATE" => "date".into(),
            "DATETIME" | "DATETIME2" | "SMALLDATETIME" => match nums.first() {
                Some(p) if *p <= 6 => format!("timestamp({p})"),
                _ => "timestamp".into(),
            },
            "TIMESTAMP" if self.dialect == SourceDialect::Mssql => {
                approx(out, crate::lang::pick("TIMESTAMP di SQL Server è un numero di versione: convertito in bytea", "TIMESTAMP in SQL Server is a version number: converted to bytea").into());
                "bytea".into()
            }
            "TIMESTAMP" => {
                approx(out, crate::lang::pick("TIMESTAMP convertito in timestamptz (MySQL lo salva in UTC)", "TIMESTAMP converted to timestamptz (MySQL stores it in UTC)").into());
                "timestamptz".into()
            }
            "DATETIMEOFFSET" => "timestamptz".into(),
            "TIME" => "time".into(),
            "YEAR" => {
                approx(out, crate::lang::pick("YEAR convertito in smallint", "YEAR converted to smallint").into());
                "smallint".into()
            }
            "UNIQUEIDENTIFIER" | "UUID" => "uuid".into(),
            "JSON" => "jsonb".into(),
            "XML" => "xml".into(),
            "BOOLEAN" | "BOOL" => {
                ty.boolean = true;
                "boolean".into()
            }
            "ENUM" | "SET" => {
                let values: Vec<String> = sqlparser_strings(&args);
                let list = values.iter().map(|v| literal(v)).collect::<Vec<_>>().join(", ");
                let c = quote_ident(col);
                if base == "ENUM" {
                    approx(out, crate::lang::pick("ENUM convertito in text con CHECK sui valori", "ENUM converted to text with a CHECK on the values").into());
                    ty.check = Some(format!("{c} IN ({list})"));
                    "text".into()
                } else {
                    approx(out, crate::lang::pick("SET convertito in text[] con CHECK sui valori", "SET converted to text[] with a CHECK on the values").into());
                    ty.check = Some(format!("{c} <@ ARRAY[{list}]::text[]"));
                    ty.set = true;
                    "text[]".into()
                }
            }
            "GEOMETRY" | "POINT" | "LINESTRING" | "POLYGON" | "GEOGRAPHY" | "HIERARCHYID" | "SQL_VARIANT" => {
                out.note(Level::Lost, crate::tr!("{col}: tipo {base} non convertibile", "{col}: type {base} cannot be converted"));
                return None;
            }
            "" if self.dialect == SourceDialect::Sqlite => {
                approx(out, crate::lang::pick("colonna SQLite senza tipo: text", "SQLite column without a type: text").into());
                "text".into()
            }
            other => match self.user_type(src) {
                // A plain name (`[My Type]`, `[dbo].[Phone]`, `inet6`): a type of the source
                // database or a user-defined one, which Postgres must have under that name.
                Some(name) => {
                    out.note(Level::Warning, crate::tr!("{col}: tipo {src} non noto, diventa {name}: deve esistere in Postgres (CREATE DOMAIN o TYPE)", "{col}: unknown type {src}, becomes {name}: it must exist in Postgres (CREATE DOMAIN or TYPE)"));
                    name
                }
                None => {
                    out.note(Level::Warning, crate::tr!("{col}: tipo {other} mantenuto com'è, da verificare", "{col}: type {other} kept as is, to be checked"));
                    src.to_lowercase()
                }
            },
        };
        Some(ty)
    }

    /// An unknown type that is only a name, possibly qualified and quoted: in the name style and
    /// quoted for Postgres; SQL Server's `dbo` goes to the target schema.
    fn user_type(&self, src: &str) -> Option<String> {
        let d = self.dialect.parser();
        let tokens = Tokenizer::new(&*d, src).tokenize().ok()?;
        let mut names = vec![];
        for t in tokens.iter().filter(|t| !matches!(t, Token::Whitespace(_))) {
            match t {
                Token::Word(w) => names.push(w.value.clone()),
                Token::Period => {}
                _ => return None,
            }
        }
        let quoted = |n: &str| quote_ident(&self.style.apply(n));
        match names.as_slice() {
            [n] => Some(quoted(n)),
            [s, n] if s.eq_ignore_ascii_case("dbo") => Some(format!("{}.{}", quote_ident(&self.schema), quoted(n))),
            [s, n] => Some(format!("{}.{}", quoted(s), quoted(n))),
            _ => None,
        }
    }

    /// An expression in Postgres terms: identifiers requoted, common functions renamed, then
    /// checked and normalized by the Postgres parser.
    fn expr(&self, e: &Expr, boolean: bool, out: &mut Out) -> Result<String, String> {
        let mut text = e.to_string();
        // MSSQL wraps defaults in parentheses: ((0)).
        while text.starts_with('(') && text.ends_with(')') && balanced(&text[1..text.len() - 1]) {
            text = text[1..text.len() - 1].to_string();
        }
        if boolean {
            match text.to_ascii_lowercase().as_str() {
                "0" | "'0'" | "b'0'" | "false" => return Ok("false".into()),
                "1" | "'1'" | "b'1'" | "true" => return Ok("true".into()),
                _ => {}
            }
        }
        let pg = self.rewrite_tokens(&text, &text, out)?;
        canonical_expr(&pg)
    }

    /// Generated columns need IMMUTABLE expressions; `concat()` is only STABLE in Postgres, so a
    /// top-level `CONCAT(a, b)` becomes `coalesce(a::text, '') || coalesce(b::text, '')`.
    fn generation_expr(&self, e: &Expr, col: &str, out: &mut Out) -> Result<String, String> {
        let concat_args = match e {
            Expr::Function(f) if parts(self.style, &f.name).last().is_some_and(|n| n.eq_ignore_ascii_case("concat")) => match &f.args {
                sqlparser::ast::FunctionArguments::List(list) => Some(&list.args),
                _ => None,
            },
            _ => None,
        };
        if let Some(list) = concat_args {
            let args: Result<Vec<String>, String> = list
                .iter()
                .map(|a| match a {
                    sqlparser::ast::FunctionArg::Unnamed(sqlparser::ast::FunctionArgExpr::Expr(x)) => self.expr(x, false, out).map(|x| format!("coalesce(({x})::text, '')")),
                    other => Err(crate::tr!("argomento non supportato: {other}", "argument not supported: {other}")),
                })
                .collect();
            out.note(Level::Warning, crate::tr!("{col}: CONCAT convertito in || (concat non è IMMUTABLE in Postgres)", "{col}: CONCAT converted to || (concat is not IMMUTABLE in Postgres)"));
            return canonical_expr(&args?.join(" || "));
        }
        let x = self.expr(e, false, out)?;
        if x.to_ascii_lowercase().contains("concat(") {
            out.note(Level::Warning, crate::tr!("{col}: concat non è IMMUTABLE in Postgres: la colonna generata va riscritta", "{col}: concat is not IMMUTABLE in Postgres: the generated column must be rewritten"));
        }
        Ok(x)
    }

    fn rewrite_statement(&self, text: &str, subject: &str, out: &mut Out) -> Result<String, String> {
        let pg = self.rewrite_tokens(text, subject, out)?;
        crate::sql::parse_file(&format!("{pg};")).map(|_| pg)
    }

    /// Whether this word is the character set MySQL and MariaDB accept in front of a text.
    fn is_charset_prefix(&self, w: &sqlparser::tokenizer::Word) -> bool {
        matches!(self.dialect, SourceDialect::Mysql | SourceDialect::Mariadb)
            && w.quote_style.is_none()
            && w.value.strip_prefix('_').map(str::to_ascii_lowercase).is_some_and(|c| CHARSETS.contains(&c.as_str()) || WIDE_CHARSETS.contains(&c.as_str()))
    }

    /// Source text in Postgres terms, token by token. Collations are left out, with a note about
    /// `subject`: Postgres does not have those of other databases.
    fn rewrite_tokens(&self, text: &str, subject: &str, notes: &mut Out) -> Result<String, String> {
        let d = self.dialect.parser();
        let tokens = Tokenizer::new(&*d, text).tokenize().map_err(|e| e.to_string())?;
        let significant = |from: usize| tokens[from..].iter().position(|t| !matches!(t, Token::Whitespace(_))).map(|p| p + from);
        let mut out = String::new();
        let mut i = 0;
        while i < tokens.len() {
            let t = &tokens[i];
            i += 1;
            let call = significant(i).filter(|&j| tokens[j] == Token::LParen);
            match t {
                Token::Word(w) if w.quote_style.is_none() && w.keyword == sqlparser::keywords::Keyword::COLLATE && significant(i).is_some_and(|j| is_name(&tokens[j])) => {
                    let j = significant(i).unwrap_or(i);
                    collation_note(subject, &tokens[j].to_string(), notes);
                    out.truncate(out.trim_end().len());
                    i = j + 1;
                }
                // Text, a number or bytes, depending on what is around it; in Postgres, a bit string.
                Token::HexStringLiteral(_) => return Err(t.to_string()),
                // MySQL's `_utf8mb4'x'`: the text alone.
                Token::Word(w) if self.is_charset_prefix(w) && significant(i).is_some_and(|j| matches!(tokens[j], Token::SingleQuotedString(_) | Token::DoubleQuotedString(_))) => {
                    let j = significant(i).unwrap_or(i);
                    if WIDE_CHARSETS.contains(&w.value[1..].to_ascii_lowercase().as_str()) {
                        return Err(format!("{w} {}", tokens[j]));
                    }
                    i = j;
                }
                Token::Word(w) if w.quote_style.is_some() => out.push_str(&quote_ident(&self.style.apply(&w.value))),
                Token::Word(w) if call.is_some() => {
                    // Functions without arguments whose Postgres form has no parentheses.
                    let bare = match w.value.to_ascii_lowercase().as_str() {
                        "getutcdate" | "sysutcdatetime" | "utc_timestamp" => Some("timezone('utc', now())"),
                        "curdate" => Some("current_date"),
                        _ => None,
                    };
                    let empty_call = call.and_then(|j| significant(j + 1)).filter(|&k| tokens[k] == Token::RParen);
                    match (bare, empty_call) {
                        (Some(b), Some(k)) => {
                            out.push_str(b);
                            i = k + 1;
                        }
                        _ => out.push_str(match w.value.to_ascii_lowercase().as_str() {
                            // `NOW(3)`: Postgres has no now(int), but CURRENT_TIMESTAMP(3) exists.
                            "getdate" | "sysdatetime" | "now" | "current_timestamp" | "localtimestamp" if empty_call.is_none() => "current_timestamp",
                            "getdate" | "sysdatetime" | "now" | "current_timestamp" | "localtimestamp" => "now",
                            "newid" | "uuid" | "newsequentialid" => "gen_random_uuid",
                            "isnull" | "ifnull" => "coalesce",
                            "len" | "char_length" => "length",
                            _ => &w.value,
                        }),
                    }
                }
                // A plain name, or a keyword that is also a declared name (`TimeZone`): same style
                // as the declared names it refers to.
                Token::Word(w) if w.keyword == sqlparser::keywords::Keyword::NoKeyword || self.known.contains(&w.value.to_lowercase()) => {
                    out.push_str(&self.style.apply(&w.value))
                }
                Token::Word(w) => out.push_str(&w.value),
                Token::NationalStringLiteral(s) | Token::DoubleQuotedString(s) | Token::SingleQuotedString(s) => out.push_str(&literal(s)),
                Token::Whitespace(Whitespace::SingleLineComment { .. } | Whitespace::MultiLineComment(_)) => out.push(' '),
                other => out.push_str(&other.to_string()),
            }
        }
        Ok(out)
    }
}

/// The character sets of MySQL and MariaDB that write ASCII as it is.
const CHARSETS: [&str; 37] = [
    "armscii8", "ascii", "big5", "binary", "cp1250", "cp1251", "cp1256", "cp1257", "cp850", "cp852", "cp866", "cp932", "dec8", "eucjpms", "euckr", "gb18030", "gb2312", "gbk", "geostd8",
    "greek", "hebrew", "hp8", "keybcs2", "koi8r", "koi8u", "latin1", "latin2", "latin5", "latin7", "macce", "macroman", "sjis", "tis620", "ujis", "utf8", "utf8mb3", "utf8mb4",
];

/// Those that read the bytes of `'ab'` as other characters.
const WIDE_CHARSETS: [&str; 5] = ["swe7", "ucs2", "utf16", "utf16le", "utf32"];

/// Whether text in this collation is the same in upper and lower case: `NOCASE` in SQLite, `…_ci` in
/// MySQL and MariaDB, `…_CI_…` in SQL Server.
fn ignores_case(collation: &str) -> bool {
    let name = collation.trim_matches(['\'', '"', '`', '[', ']']).to_ascii_lowercase();
    name == "nocase" || name.split('_').any(|part| part == "ci")
}

/// The default `0x41` or `X'41'` of a binary or whole-number column: there its meaning is known.
fn hexadecimal_default(e: &Expr, source: &str, target: &str) -> Option<String> {
    let digits = match e {
        Expr::Nested(e) => return hexadecimal_default(e, source, target),
        Expr::Value(v) => match &v.value {
            sqlparser::ast::Value::HexStringLiteral(d) if !d.is_empty() && d.bytes().all(|b| b.is_ascii_hexdigit()) => d,
            _ => return None,
        },
        _ => return None,
    };
    let max = match target {
        "bytea" => {
            let bytes = format!("{}{digits}", if digits.len() % 2 == 1 { "0" } else { "" });
            // `BINARY(4)` fills the value with zeros on the right.
            let size = source.to_ascii_uppercase().strip_prefix("BINARY(").and_then(|s| s.strip_suffix(')')?.parse::<usize>().ok()).unwrap_or(0);
            return Some(format!("'\\x{bytes:0<width$}'::bytea", width = size * 2));
        }
        "smallint" => i64::from(i16::MAX),
        "integer" => i64::from(i32::MAX),
        "bigint" => i64::MAX,
        _ => return None,
    };
    i64::from_str_radix(digits, 16).ok().filter(|n| *n <= max).map(|n| n.to_string())
}

/// Says that a collation is left out of `name`, a column or an expression: the result is not exact when
/// the collation ignores case.
fn collation_note(name: &str, collation: &str, out: &mut Out) {
    if ignores_case(collation) {
        out.note(Level::Warning, crate::tr!("{name}: COLLATE {collation} ignorato: non distingue maiuscole e minuscole, Postgres sì", "{name}: COLLATE {collation} ignored: it does not tell upper case from lower case, Postgres does"));
    } else {
        out.note(Level::Info, crate::tr!("{name}: COLLATE {collation} ignorato", "{name}: COLLATE {collation} ignored"));
    }
}

fn is_name(t: &Token) -> bool {
    matches!(t, Token::Word(_) | Token::SingleQuotedString(_) | Token::DoubleQuotedString(_))
}

/// An indexed expression without the collations around it, which go to `dropped`.
fn uncollated<'a>(e: &'a Expr, dropped: &mut Vec<String>) -> &'a Expr {
    match e {
        Expr::Collate { expr, collation } => {
            dropped.push(collation.to_string());
            uncollated(expr, dropped)
        }
        Expr::Nested(inner) => {
            let before = dropped.len();
            let bare = uncollated(inner, dropped);
            if dropped.len() > before { bare } else { e }
        }
        _ => e,
    }
}

fn balanced(s: &str) -> bool {
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    depth == 0
}

fn is_json_valid(x: &str) -> bool {
    x.to_ascii_lowercase().starts_with("json_valid(")
}

/// String literals in an ENUM/SET argument list.
fn sqlparser_strings(args: &str) -> Vec<String> {
    let tokens = Tokenizer::new(&MySqlDialect {}, args).tokenize().unwrap_or_default();
    tokens
        .into_iter()
        .filter_map(|t| match t {
            Token::SingleQuotedString(s) | Token::DoubleQuotedString(s) => Some(s),
            _ => None,
        })
        .collect()
}

/// PRIMARY KEY / UNIQUE columns: plain names (SQL Server's `ASC` has no meaning there).
fn key_columns(style: NameStyle, cols: &[IndexColumn], out: &mut Out) -> Option<String> {
    let names: Option<Vec<String>> = cols.iter().map(|c| {
        let mut dropped = vec![];
        let Expr::Identifier(i) = uncollated(&c.column.expr, &mut dropped) else { return None };
        dropped.iter().for_each(|co| collation_note(&ident(style, i), co, out));
        Some(quote_ident(&ident(style, i)))
    }).collect();
    if names.is_none() {
        out.note(Level::Lost, crate::lang::pick("chiave su espressioni o prefissi: usa un indice UNIQUE", "key on expressions or prefixes: use a UNIQUE index"));
    }
    names.map(|n| n.join(", "))
}

fn plain_cols(style: NameStyle, cols: &[IndexColumn]) -> String {
    cols.iter()
        .map(|c| match uncollated(&c.column.expr, &mut vec![]) {
            Expr::Identifier(i) => ident(style, i),
            Expr::Function(f) => parts(style, &f.name).join("_"),
            _ => "expr".into(),
        })
        .collect::<Vec<_>>()
        .join("_")
}

fn table_comment(q: &QName, c: &CommentDef) -> String {
    let text = match c {
        CommentDef::WithEq(s) | CommentDef::WithoutEq(s) => s,
    };
    format!("COMMENT ON TABLE {} IS {};", quote_qname(q), literal(text))
}
