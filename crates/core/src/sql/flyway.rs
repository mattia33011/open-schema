//! What a Flyway migration needs from PostgreSQL's statements.

use super::pg::{literal, quote_qname};
use crate::model::QName;

/// So that a function may name what does not exist yet.
const NO_BODY_CHECK: &str = "SET check_function_bodies = false;";
/// Transaction-local: Flyway runs each migration in one, and the setting must not leak to the next.
pub(super) const NO_BODY_CHECK_LOCAL: &str = "SET LOCAL check_function_bodies = false;";

/// The setting of a whole script as a migration needs it.
pub(super) fn local_setting(sql: &str) -> Option<&'static str> {
    (sql == NO_BODY_CHECK).then_some(NO_BODY_CHECK_LOCAL)
}

/// The statement, run only where the view exists.
pub(super) fn if_view_exists(view: &QName, sql: &str) -> String {
    format!("DO $open_schema$ BEGIN\n  IF to_regclass({}) IS NOT NULL THEN\n    {sql}\n  END IF;\nEND $open_schema$;", literal(&quote_qname(view)))
}

/// `DROP [MATERIALIZED] VIEW|FUNCTION|PROCEDURE|TRIGGER <rest>` as written by the plan.
pub(super) fn if_exists(sql: &str) -> String {
    let words = if sql.starts_with("DROP MATERIALIZED ") { 3 } else { 2 };
    let p: Vec<&str> = sql.splitn(words + 1, ' ').collect();
    if p.len() <= words || p[words].is_empty() || p[words].starts_with("IF EXISTS ") {
        return sql.to_string();
    }
    format!("{} IF EXISTS {}", p[..words].join(" "), p[words])
}

/// The outside file runs after the transaction one: nothing in the latter may need an index of the former.
pub(super) fn outside_conflict(tx: &[String], outside: &[String]) -> Option<String> {
    let words = |sql: &str| sql.to_lowercase().split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>();
    for idx in outside.iter().filter_map(|o| words(o).iter().position(|w| w == "concurrently").and_then(|i| words(o).get(i + 1).cloned())) {
        for t in tx.iter().map(|t| words(t)) {
            let at = |pat: &[&str]| t.windows(pat.len() + 1).any(|w| w[..pat.len()] == *pat && w[pat.len()] == idx);
            if at(&["using", "index"]) || at(&["add", "constraint"]) || at(&["create", "index"]) || at(&["create", "unique", "index"]) {
                return Some(format!("a statement uses the index {idx}, which is created after the transaction (CONCURRENTLY): split it into two migrations"));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_conflict_patterns() {
        let out = vec!["CREATE INDEX CONCURRENTLY ix ON s.t (a);".to_string()];
        for sql in ["ALTER TABLE s.u ADD CONSTRAINT c UNIQUE USING INDEX ix;", "ALTER TABLE s.u ADD CONSTRAINT ix UNIQUE (a);", "CREATE INDEX ix ON s.u (a);", "CREATE UNIQUE INDEX ix ON s.u (a);"] {
            assert!(outside_conflict(&[sql.to_string()], &out).is_some(), "{sql}");
        }
        for sql in ["DROP INDEX s.ix;", "ALTER TABLE s.u ADD COLUMN ix int;", "CREATE INDEX other ON s.u (a);", "USING INDEX other"] {
            assert!(outside_conflict(&[sql.to_string()], &out).is_none(), "{sql}");
        }
        assert!(outside_conflict(&["CREATE INDEX ix ON s.u (a);".into()], &["SELECT 1;".into(), "CREATE INDEX CONCURRENTLY".into()]).is_none());
    }

    #[test]
    fn if_exists_is_idempotent_and_never_panics() {
        assert_eq!(if_exists("DROP VIEW s.v"), "DROP VIEW IF EXISTS s.v");
        assert_eq!(if_exists("DROP MATERIALIZED VIEW s.v"), "DROP MATERIALIZED VIEW IF EXISTS s.v");
        assert_eq!(if_exists("DROP TRIGGER t ON s.x"), "DROP TRIGGER IF EXISTS t ON s.x");
        for s in ["DROP VIEW IF EXISTS s.v", "DROP MATERIALIZED VIEW IF EXISTS s.v", "DROP VIEW", "DROP VIEW ", "DROP MATERIALIZED VIEW", "DROP", ""] {
            assert_eq!(if_exists(s), s);
            assert_eq!(if_exists(&if_exists(s)), if_exists(s));
        }
    }
}
