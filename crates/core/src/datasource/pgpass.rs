//! `~/.pgpass` lines as libpq reads them: `host:port:database:user:password`, `*` matches anything,
//! `\:` and `\\` escape, `#` lines are comments, the first matching line wins. Pure: the caller
//! decides which file to read (tests never read the user's).

/// Splits a line into its fields, unescaping `\:` and `\\`.
fn fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().unwrap().push(n);
                }
            }
            // The password is the rest of the line: only the first four `:` separate fields.
            ':' if out.len() < 5 => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

pub fn lookup(text: &str, host: &str, port: u16, db: &str, user: &str) -> Option<String> {
    let port = port.to_string();
    text.lines().filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty()).find_map(|l| {
        let f = fields(l.trim_end_matches('\r'));
        if f.len() != 5 {
            return None;
        }
        let ok = |pat: &str, v: &str| pat == "*" || pat == v;
        (ok(&f[0], host) && ok(&f[1], &port) && ok(&f[2], db) && ok(&f[3], user)).then(|| f[4].clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_matching_line_wins() {
        let t = "# comment\n\nother:5432:shop:app:no\ndb:5432:shop:app:yes\n*:*:*:*:fallback\n";
        assert_eq!(lookup(t, "db", 5432, "shop", "app").as_deref(), Some("yes"));
        assert_eq!(lookup(t, "db", 5433, "shop", "app").as_deref(), Some("fallback"));
        assert_eq!(lookup("db:5432:shop:app:x", "db", 5432, "shop", "other"), None);
    }

    #[test]
    fn escapes_and_colons_in_password() {
        let t = "db\\:1:5432:shop:app:pa\\:ss\\\\w:rd\r\n";
        assert_eq!(lookup(t, "db:1", 5432, "shop", "app").as_deref(), Some("pa:ss\\w:rd"));
    }

    #[test]
    fn malformed_lines_are_skipped() {
        assert_eq!(lookup("db:5432:shop\n*:*:*:*:ok", "db", 5432, "shop", "app").as_deref(), Some("ok"));
        assert_eq!(lookup("trailing\\", "x", 1, "y", "z"), None);
    }
}
