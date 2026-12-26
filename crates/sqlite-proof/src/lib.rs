//! Proof for issue 81: `syntaqlite` builds and reads `SQLite` on every system.

use syntaqlite::nodes::Stmt;
use syntaqlite::parse::{CommentKind, ParsedStatement, ParserConfig};
use syntaqlite::{ParseOutcome, Parser};

/// A comment, with its position in the file.
#[derive(Debug, PartialEq, Eq)]
pub struct Comment {
    /// Byte offset from the start of the file.
    pub offset: usize,
    /// Line, from 1.
    pub line: usize,
    /// The text, `--` included.
    pub text: String,
    /// `--` rather than `/* */`.
    pub is_line: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SyntaxError {
    /// Line of the token that was not expected, from 1; of the statement if there is none.
    pub line: usize,
    pub message: String,
}

pub fn parser() -> Parser {
    Parser::with_config(
        &ParserConfig::default()
            .with_collect_tokens(true)
            .with_collect_node_extents(true),
    )
}

/// Line of a byte offset, from 1.
pub fn line_of(sql: &str, offset: usize) -> usize {
    1 + sql.as_bytes()[..offset.min(sql.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Calls `visit` on each statement with its syntax tree; stops at the first syntax error.
pub fn read(
    sql: &str,
    mut visit: impl FnMut(&ParsedStatement<'_>, &Stmt<'_>),
) -> Result<Vec<Comment>, SyntaxError> {
    let parser = parser();
    let mut session = parser.parse(sql);
    let mut comments = Vec::new();
    loop {
        match session.next() {
            ParseOutcome::Ok(statement) => {
                let base = statement.statement_base().as_doc_offset().as_u32() as usize;
                comments.extend(statement.comments().map(|c| {
                    let offset = base + c.offset().as_u32() as usize;
                    Comment {
                        offset,
                        line: line_of(sql, offset),
                        text: c.text().to_string(),
                        is_line: c.kind() == CommentKind::Line,
                    }
                }));
                if let Some(root) = statement.root() {
                    visit(&statement, &root);
                }
            }
            ParseOutcome::Err(error) => {
                let base = error.statement_base().as_doc_offset().as_u32() as usize;
                let offset = base + error.offset().map_or(0, |o| o.as_u32() as usize);
                return Err(SyntaxError {
                    line: line_of(sql, offset),
                    message: error.message().to_string(),
                });
            }
            ParseOutcome::Done => return Ok(comments),
        }
    }
}
