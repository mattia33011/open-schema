//! PostgreSQL's `GRANT` on tables and views.

use super::pg::{quote_ident, quote_qname};
use crate::compare::grants::PUBLIC;
use crate::model::QName;
use pg_query::protobuf::{GrantTargetType, ObjectType, RoleSpecType};
use pg_query::NodeEnum;
use std::collections::BTreeSet;

/// What `ALL PRIVILEGES` means on a table. `MAINTAIN` (Postgres 17+) is left out of the compare:
/// granting it fails on older servers, and it cannot be told apart from `ALL` there.
const ALL: [&str; 7] = ["DELETE", "INSERT", "REFERENCES", "SELECT", "TRIGGER", "TRUNCATE", "UPDATE"];

/// Privileges and grantees of a plain `GRANT … ON [TABLE] <one relation> TO …`; `None` for anything
/// else (REVOKE, column privileges, `WITH GRANT OPTION`, schemas, functions…), which stays as written.
pub(super) fn parse(sql: &str) -> Option<(BTreeSet<String>, Vec<String>)> {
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

pub(super) fn statement(q: &QName, privs: &BTreeSet<String>, grantee: &str) -> String {
    let who = if grantee == PUBLIC { PUBLIC.to_string() } else { quote_ident(grantee) };
    format!("GRANT {} ON TABLE {} TO {who}", privs.iter().cloned().collect::<Vec<_>>().join(", "), quote_qname(q))
}
