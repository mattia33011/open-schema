//! GRANTs on tables and views (SPEC §5.3), compared as sets of (role, privilege): the statements of
//! one object are merged per role and written back one `GRANT` per role, privileges sorted and
//! `ALL` spelled out, so the Project and the database compare whatever way they were written.

use crate::model::{Opaque, QName};
use crate::sql::CompareLanguage;
use std::collections::{BTreeMap, BTreeSet};

/// The grantee written for `PUBLIC`.
pub const PUBLIC: &str = "PUBLIC";

/// Role → privileges of one object's GRANT statements (the ones the language does not read are skipped).
pub fn privileges(lang: &dyn CompareLanguage, stmts: &[&Opaque]) -> BTreeMap<String, BTreeSet<String>> {
    let mut m: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for o in stmts {
        if let Some((privs, grantees)) = lang.read_grant(&o.sql) {
            for g in grantees {
                m.entry(g).or_default().extend(privs.iter().cloned());
            }
        }
    }
    m
}

/// The GRANT statements of a schema in canonical form, roles passed through `role`.
pub fn normalize_all(lang: &dyn CompareLanguage, grants: &[&Opaque], role: &dyn Fn(&str) -> String) -> Vec<Opaque> {
    let mut by_object: BTreeMap<QName, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
    let mut out = vec![];
    for o in grants {
        match (&o.name, lang.read_grant(&o.sql)) {
            (Some(q), Some((privs, grantees))) => {
                for g in grantees {
                    let g = if g == PUBLIC { g } else { role(&g) };
                    by_object.entry(q.clone()).or_default().entry(g).or_default().extend(privs.iter().cloned());
                }
            }
            _ => out.push(Opaque { annotations: vec![], source: None, ..(*o).clone() }),
        }
    }
    for (q, roles) in by_object {
        for (g, privs) in roles {
            out.push(Opaque { kind: "grant".into(), name: Some(q.clone()), sql: lang.write_grant(&q, &privs, &g), annotations: vec![], source: None });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::Language;
    use crate::sql::postgres::Postgres;

    fn g(sql: &str) -> Opaque {
        Opaque { kind: "grant".into(), name: Some(QName::new("store", "order")), sql: sql.into(), annotations: vec![], source: None }
    }

    #[test]
    fn statements_merge_per_role() {
        let a = g("GRANT select ON store.\"order\" TO app_reader");
        let b = g("GRANT INSERT, SELECT ON TABLE store.\"order\" TO app_reader, PUBLIC");
        let c = g("GRANT ALL ON store.\"order\" TO \"Owner\"");
        let out = normalize_all(&Postgres, &[&a, &b, &c], &|r| if r == "app_reader" { "reader".into() } else { r.into() });
        let sql: Vec<&str> = out.iter().map(|o| o.sql.as_str()).collect();
        assert_eq!(
            sql,
            [
                "GRANT DELETE, INSERT, REFERENCES, SELECT, TRIGGER, TRUNCATE, UPDATE ON TABLE store.\"order\" TO \"Owner\"",
                "GRANT INSERT, SELECT ON TABLE store.\"order\" TO PUBLIC",
                "GRANT INSERT, SELECT ON TABLE store.\"order\" TO reader",
            ]
        );
        // Canonical output reads back the same.
        let again = normalize_all(&Postgres, &out.iter().collect::<Vec<_>>(), &|r| r.into());
        assert_eq!(again, out);
        assert_eq!(privileges(&Postgres, &[&a, &b]).get("app_reader").unwrap().len(), 2);
    }

    #[test]
    fn other_statements_stay_as_written() {
        for sql in [
            "REVOKE SELECT ON store.\"order\" FROM x",
            "GRANT SELECT (id) ON store.\"order\" TO x",
            "GRANT SELECT ON store.\"order\" TO x WITH GRANT OPTION",
            "GRANT USAGE ON SCHEMA store TO x",
            "GRANT SELECT ON ALL TABLES IN SCHEMA store TO x",
            "GRANT SELECT ON a, b TO x",
            "GRANT SELECT ON a TO CURRENT_USER",
            "not sql",
            "SELECT 1; SELECT 2",
        ] {
            assert!(Postgres.read_grant(sql).is_none(), "{sql}");
            let o = g(sql);
            assert_eq!(normalize_all(&Postgres, &[&o], &|r| r.into())[0].sql, sql);
        }
    }
}
