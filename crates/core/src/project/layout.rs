//! Where each object lives on disk (SPEC §2.1).

use crate::model::{QName, Schema};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// File-name-safe form of an identifier: ASCII letters, digits, `_` and `-` are kept, everything
/// else becomes `%XX` (UTF-8 bytes). A leading `_` is encoded too, so object files can never collide
/// with reserved names like `_schema.sql`.
pub fn encode(name: &str) -> String {
    let mut out = String::new();
    for (i, b) in name.bytes().enumerate() {
        let keep = b.is_ascii_alphanumeric() || b == b'-' || (b == b'_' && i > 0);
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    // Windows device names (`nul`, `con`, `com1`…) cannot be file names, with or without extension.
    let stem = out.split('.').next().unwrap_or("").to_ascii_lowercase();
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit());
    if device {
        out = format!("%{:02X}{}", out.as_bytes()[0], &out[1..]);
    }
    if out.is_empty() { "%".into() } else { out }
}

pub fn decode(file: &str) -> Option<String> {
    let bytes = file.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = file.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn dir(schema: &str) -> String {
    format!("schema/{}", encode(schema))
}

/// Canonical path of a table file.
pub fn table_path(q: &QName) -> String {
    format!("{}/{}.sql", dir(&q.schema), encode(&q.name))
}

/// Paths are compared case-insensitively (macOS, Windows); a later object that collides gets `~2`.
struct Paths {
    taken: HashMap<String, String>, // lowercase → actual
}

impl Paths {
    fn claim(&mut self, path: String, owner: &str) -> String {
        let key = path.to_lowercase();
        match self.taken.get(&key) {
            None => {
                self.taken.insert(key, owner.to_string());
                path
            }
            Some(o) if o == owner => path,
            Some(_) => {
                let stem = path.trim_end_matches(".sql");
                let mut n = 2;
                loop {
                    let candidate = format!("{stem}~{n}.sql");
                    // Every statement of an object goes to the same file.
                    if self.taken.entry(candidate.to_lowercase()).or_insert_with(|| owner.to_string()) == owner {
                        return candidate;
                    }
                    n += 1;
                }
            }
        }
    }
}

/// Statement rank within one object: `CREATE` first, then other changes (`ALTER`, `GRANT`…), then
/// `COMMENT`. Annotations before the statement are skipped.
pub fn stmt_rank(block: &str) -> u8 {
    let first = block.lines().find(|l| !l.trim_start().starts_with("--")).unwrap_or("").trim_start().to_uppercase();
    let words: Vec<&str> = first.split_whitespace().take(3).collect();
    let dependent = |w: &str| matches!(w, "INDEX" | "UNIQUE" | "TRIGGER" | "RULE" | "POLICY" | "STATISTICS" | "CONSTRAINT");
    if words.first() == Some(&"CREATE") && !words.get(1).is_some_and(|w| dependent(w)) && !(words.get(1) == Some(&"OR") && words.get(2).is_some_and(|w| *w == "REPLACE") && first.contains(" TRIGGER ")) {
        0
    } else if first.starts_with("COMMENT ") {
        2
    } else {
        1
    }
}

/// Every Schema SQL file of the project with its canonical content. Paths in `blocked` (files that
/// are currently invalid) are never produced: an object whose canonical path is blocked stays in the
/// file it was read from, so saving can never drop it.
pub fn render_schema(schema: &Schema, blocked: &BTreeSet<String>) -> BTreeMap<String, String> {
    let Ok(lang) = schema.dialect.language() else {
        // Nothing can be read or added in a dialect without a language.
        debug_assert!(schema.tables.is_empty() && schema.opaque.is_empty());
        return BTreeMap::new();
    };
    let mut paths = Paths { taken: blocked.iter().map(|b| (b.to_lowercase(), "\0blocked".to_string())).collect() };
    let mut files: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut table_files: HashMap<QName, String> = HashMap::new();

    for (q, t) in &schema.tables {
        let canonical = table_path(q);
        let path = match schema.table_sources.get(q) {
            Some(src) if blocked.contains(&canonical) && !blocked.contains(src) => src.clone(),
            _ => paths.claim(canonical, &format!("table:{q}")),
        };
        files.entry(path.clone()).or_default().push(lang.write_table(t));
        table_files.insert(q.clone(), path);
    }
    let views: BTreeSet<&QName> = schema.opaque.iter().filter(|o| o.kind == "view").filter_map(|o| o.name.as_ref()).collect();
    for o in &schema.opaque {
        let canonical = match (o.kind.as_str(), &o.name) {
            ("view", Some(q)) => Some((format!("{}/views/{}.sql", dir(&q.schema), encode(&q.name)), format!("view:{q}"))),
            ("function", Some(q)) => Some((format!("{}/functions/{}.sql", dir(&q.schema), encode(&q.name)), format!("function:{q}"))),
            ("type", Some(q)) => Some((format!("{}/types/{}.sql", dir(&q.schema), encode(&q.name)), format!("type:{q}"))),
            ("schema", Some(q)) => Some((format!("{}/_schema.sql", dir(&q.name)), format!("schema:{}", q.name))),
            ("sequence", Some(q)) => Some((format!("{}/_schema.sql", dir(&q.schema)), format!("schema:{}", q.schema))),
            ("extension", _) => Some(("schema/_extensions.sql".to_string(), "extensions".to_string())),
            ("trigger" | "grant", Some(q)) => table_files.get(q).map(|p| (p.clone(), format!("table:{q}"))),
            // The parts of a table kept as text, that are compared one by one.
            ("rule", Some(q)) if !table_files.contains_key(q) && views.contains(q) => Some((format!("{}/views/{}.sql", dir(&q.schema), encode(&q.name)), format!("view:{q}"))),
            ("policy" | "row-security" | "rule" | "statistics", Some(q)) => Some((table_files.get(q).cloned().unwrap_or_else(|| table_path(q)), format!("table:{q}"))),
            ("table" | "table-part", Some(q)) => Some((table_path(q), format!("table:{q}"))),
            _ => None,
        };
        let path = match (canonical, o.source.as_ref().filter(|src| !blocked.contains(*src))) {
            (Some((p, _)), Some(src)) if blocked.contains(&p) => src.clone(),
            (Some((p, owner)), _) => paths.claim(p, &owner),
            (None, Some(src)) => src.clone(),
            (None, None) => paths.claim("schema/_other.sql".to_string(), "other"),
        };
        files.entry(path).or_default().push(lang.write_opaque(o));
    }
    // Within a file: creations, then changes, then comments (stable, so dependency order is kept).
    for parts in files.values_mut() {
        parts.sort_by_key(|p| stmt_rank(p));
    }
    files.into_iter().map(|(p, parts)| (p, parts.join("\n"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_rank_create_alter_comment() {
        assert_eq!(stmt_rank("-- @flag x\nCREATE MATERIALIZED VIEW v AS SELECT 1"), 0);
        assert_eq!(stmt_rank("CREATE UNIQUE INDEX i ON v (x)"), 1);
        assert_eq!(stmt_rank("CREATE TRIGGER t BEFORE UPDATE ON x"), 1);
        assert_eq!(stmt_rank("CREATE OR REPLACE TRIGGER t BEFORE UPDATE ON x"), 1);
        assert_eq!(stmt_rank("ALTER TABLE v OWNER TO x"), 1);
        assert_eq!(stmt_rank("COMMENT ON VIEW v IS 'x'"), 2);
    }

    #[test]
    fn names_encode_reversibly_and_safely() {
        for n in ["orders", "Order Items", "a/b\\c:d", "_schema", "àè", "%", "..", "x.y"] {
            let e = encode(n);
            assert!(e.chars().all(|c| c.is_ascii_alphanumeric() || "-_%".contains(c)), "{e}");
            assert!(!e.starts_with('_'));
            assert_eq!(decode(&e).as_deref(), Some(n));
        }
    }

    #[test]
    fn case_collisions_get_a_suffix() {
        let mut p = Paths { taken: HashMap::new() };
        assert_eq!(p.claim("schema/public/User.sql".into(), "a"), "schema/public/User.sql");
        assert_eq!(p.claim("schema/public/user.sql".into(), "b"), "schema/public/user~2.sql");
        assert_eq!(p.claim("schema/public/User.sql".into(), "a"), "schema/public/User.sql");
    }
}
