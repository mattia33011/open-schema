//! The only place that knows the parser: a text as statements made of tokens, with what each token is there for.
//! Texts are written again from the tokens, never by the parser's own printer.

use crate::sql::read::line_of;
use syntaqlite::ParseOutcome;
use syntaqlite::parse::{ParserConfig, TokenType, Tokenizer};

/// What a token stands for where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Use {
    /// A keyword or an operator.
    Word,
    /// The name of a table, a column, an index…
    Name,
    Function,
    Type,
    /// A literal, and the few names the parser does not say more about, such as a collation.
    Value,
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub text: &'a str,
    pub used: Use,
    /// Where it starts in the whole text.
    pub start: usize,
}

impl<'a> Token<'a> {
    /// The same token with another text.
    pub fn with<'b>(self, text: &'b str) -> Token<'b>
    where
        'a: 'b,
    {
        Token { text, ..self }
    }

    pub fn is(&self, word: &str) -> bool {
        self.text.eq_ignore_ascii_case(word)
    }

    pub fn end(&self) -> usize {
        self.start + self.text.len()
    }
}

/// The tokens of every statement of a text, without the final `;`. An error says the line.
pub fn statements(text: &str) -> Result<Vec<Vec<Token<'_>>>, String> {
    // The parser is in C: for it the text would end there.
    if let Some(at) = text.find('\0') {
        return Err(at_line(text, at, crate::lang::pick("carattere NUL", "NUL character")));
    }
    let parser = syntaqlite::Parser::with_config(&ParserConfig::default().with_collect_tokens(true));
    let mut session = parser.parse(text);
    let mut out = vec![];
    loop {
        match session.next() {
            ParseOutcome::Done => return Ok(out),
            ParseOutcome::Err(e) => {
                let base = e.statement_base();
                let at = e.offset().map_or(base.as_doc_offset(), |o| o.to_doc(base));
                return Err(at_line(text, at.as_usize(), e.message()));
            }
            ParseOutcome::Ok(s) => {
                let token = |t: syntaqlite::parse::ParserToken| {
                    let start = t.offset().to_doc(s.statement_base()).as_usize();
                    let flags = t.flags();
                    let used = match t.token_type() {
                        _ if flags.used_as_function() => Use::Function,
                        _ if flags.used_as_type() => Use::Type,
                        _ if flags.used_as_identifier() => Use::Name,
                        TokenType::Id | TokenType::String | TokenType::Blob | TokenType::Integer | TokenType::Float | TokenType::Qnumber | TokenType::Variable => Use::Value,
                        _ => Use::Word,
                    };
                    Token { text: &text[start..start + t.length().as_usize()], used, start }
                };
                let mut tokens: Vec<_> = s.tokens().map(token).collect();
                tokens.pop_if(|t| t.text == ";");
                if !tokens.is_empty() {
                    out.push(tokens);
                }
            }
        }
    }
}

fn at_line(text: &str, at: usize, message: &str) -> String {
    let line = line_of(text, at);
    crate::tr!("riga {line}: {message}", "line {line}: {message}")
}

/// The `--` comments of a text, each with where it starts.
pub fn comments(text: &str) -> Vec<(usize, &str)> {
    let (mut at, mut out) = (0, vec![]);
    let tokenizer = Tokenizer::new();
    for t in tokenizer.tokenize(text) {
        if t.text().starts_with("--") {
            out.push((at, t.text()));
        }
        at += t.text().len();
    }
    out
}

/// Whether the text is one name as it is, with no need of quotes.
pub fn is_plain_name(name: &str) -> bool {
    let word = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    // As an expression, `true` without quotes is a number.
    let value = name.eq_ignore_ascii_case("true") || name.eq_ignore_ascii_case("false");
    word && !value && Tokenizer::new().tokenize(name).map(|t| t.token_type()).eq([TokenType::Id])
}

/// Whether an expression is one literal or name, or a number with its sign.
pub fn is_one_value(text: &str) -> bool {
    use TokenType::*;
    let kinds: Vec<_> = Tokenizer::new().tokenize(text).map(|t| t.token_type()).collect();
    match kinds[..] {
        [one] => one != Variable,
        [Minus | Plus, number] => matches!(number, Integer | Float | Qnumber),
        _ => false,
    }
}

/// Tokens with canonical spaces and upper case keywords.
pub fn write(tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut in_type = false;
    for (i, t) in tokens.iter().enumerate() {
        let before = i.checked_sub(1).map(|p| tokens[p]);
        in_type = match before {
            Some(p) if p.used == Use::Type => t.text == "(",
            _ => in_type && before.is_some_and(|p| p.text != ")"),
        };
        if let Some(p) = before {
            let calls = matches!(p.used, Use::Function | Use::Type) || p.is("CAST") || p.is("RAISE");
            let sign = matches!(p.text, "-" | "+" | "~") && !i.checked_sub(2).is_some_and(|o| ends_value(&tokens[o])) && !matches!(t.text, "-" | "+");
            let tight = matches!(t.text, "," | ")" | ".") || matches!(p.text, "(" | ".") || (t.text == "(" && calls) || sign || (in_type && p.text == ",");
            if !tight {
                out.push(' ');
            }
        }
        if t.used == Use::Word { out.push_str(&t.text.to_ascii_uppercase()) } else { out.push_str(t.text) }
    }
    out
}

/// Whether a sign after this token is an operation between two values.
pub fn ends_value(t: &Token) -> bool {
    t.used != Use::Word || t.text == ")" || ["NULL", "END", "CURRENT_TIMESTAMP", "CURRENT_DATE", "CURRENT_TIME"].iter().any(|w| t.is(w))
}
