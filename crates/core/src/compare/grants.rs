//! GRANTs on tables and views (SPEC §5.3), compared as sets of (role, privilege): the statements of
//! one object are merged per role and written back one `GRANT` per role, privileges sorted and
//! `ALL` spelled out, so the Project and the database compare whatever way they were written.

use crate::model::{Opaque, QName};
use crate::sql::pg::{quote_ident, quote_qname};
use pg_query::protobuf::{GrantTargetType, ObjectType, RoleSpecType};
use pg_query::NodeEnum;
use std::collections::{BTreeMap, BTreeSet};

/// What `ALL PRIVILEGES` means on a table. `MAINTAIN` (Postgres 17+) is left out of the compare:
/// granting it fails on older servers, and it cannot be told apart from `ALL` there.
pub const ALL: [&str; 7] = ["DELETE", "INSERT", "REFERENCES", "SELECT", "TRIGGER", "TRUNCATE", "UPDATE"];

/// The grantee written for `PUBLIC`.
pub const PUBLIC: &str = "PUBLIC";

/// Privileges and grantees of a plain `GRANT … ON [TABLE] <one relation> TO …`; `None` for anything
/// else (REVOKE, column privileges, `WITH GRANT OPTION`, schemas, functions…), which stays as written.
pub fn parse(sql: &str) -> Option<(BTreeSet<String>, Vec<String>)> {
    let r = pg_query::parse(sql, 0).ok()?;
    let [stmt] = r.protobuf.stmts.as_slice() else { return None };
    let Some(NodeEnum::GrantStmt(g)) = stmt.stmt.as_ref().and_then(|n| n.node.as_ref()) else { return None };
    if !g.is_grant || g.grant_option || g.targtype != GrantTargetType::AclTargetObject as i32 || g.objtype != ObjectType::ObjectTable as i32 || g.objects.len() != 1 {
        return None;
    }
    let mut privs = BTreeSet::new();
    for p in &g.privileges {
        let Some(NodeEnum::AccessPriv(a)) = &p.node else { return None };
        if !a.cols.is_empty() {
            return None;
        }
        privs.insert(a.priv_name.to_uppercase());
    }
    let only_maintain = !privs.is_empty() && privs.iter().all(|p| p == "MAINTAIN");
    privs.remove("MAINTAIN");
    if only_maintain {
        return None;
    }
    if privs.is_empty() {
        privs.extend(ALL.map(String::from));
    }
    let mut grantees = vec![];
    for n in &g.grantees {
        let Some(NodeEnum::RoleSpec(r)) = &n.node else { return None };
        match RoleSpecType::try_from(r.roletype) {
            Ok(RoleSpecType::RolespecCstring) => grantees.push(r.rolename.clone()),
            Ok(RoleSpecType::RolespecPublic) => grantees.push(PUBLIC.to_string()),
            _ => return None,
        }
    }
    Some((privs, grantees))
}

pub fn statement(q: &QName, privs: &BTreeSet<String>, grantee: &str) -> String {
    let who = if grantee == PUBLIC { PUBLIC.to_string() } else { quote_ident(grantee) };
    format!("GRANT {} ON TABLE {} TO {who}", privs.iter().cloned().collect::<Vec<_>>().join(", "), quote_qname(q))
}

/// Role → privileges of one object's GRANT statements (statements `parse` does not take are skipped).
pub fn privileges(stmts: &[&Opaque]) -> BTreeMap<String, BTreeSet<String>> {
    let mut m: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for o in stmts {
        if let Some((privs, grantees)) = parse(&o.sql) {
            for g in grantees {
                m.entry(g).or_default().extend(privs.iter().cloned());
            }
        }
    }
    m
}

/// The GRANT statements of a schema in canonical form, roles passed through `role`.
pub fn normalize_all(grants: &[&Opaque], role: &dyn Fn(&str) -> String) -> Vec<Opaque> {
    let mut by_object: BTreeMap<QName, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
    let mut out = vec![];
    for o in grants {
        match (&o.name, parse(&o.sql)) {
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
            out.push(Opaque { kind: "grant".into(), name: Some(q.clone()), sql: statement(&q, &privs, &g), annotations: vec![], source: None });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(sql: &str) -> Opaque {
        Opaque { kind: "grant".into(), name: Some(QName::new("store", "order")), sql: sql.into(), annotations: vec![], source: None }
    }

    #[test]
    fn statements_merge_per_role() {
        let a = g("GRANT select ON store.\"order\" TO app_reader");
        let b = g("GRANT INSERT, SELECT ON TABLE store.\"order\" TO app_reader, PUBLIC");
        let c = g("GRANT ALL ON store.\"order\" TO \"Owner\"");
        let out = normalize_all(&[&a, &b, &c], &|r| if r == "app_reader" { "reader".into() } else { r.into() });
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
        let again = normalize_all(&out.iter().collect::<Vec<_>>(), &|r| r.into());
        assert_eq!(again, out);
        assert_eq!(privileges(&[&a, &b]).get("app_reader").unwrap().len(), 2);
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
            assert!(parse(sql).is_none(), "{sql}");
            let o = g(sql);
            assert_eq!(normalize_all(&[&o], &|r| r.into())[0].sql, sql);
        }
    }
}
