//! What belongs to a table and is kept as text, one by one: its policies, its row level security, its rules,
//! those of a view included, and its statistics. They are compared as parts of the table. The plan drops first the ones that change, or that use what
//! changes, and creates them at the end.

use super::language::Domains;
use super::pg::{self, quote_ident, quote_qname};
use super::plan::{calls, st, Refs, Thing};
use super::{alike, order, rewrite};
use crate::compare::{rename_column_in, rename_table_in, ItemKey, Part};
use crate::model::*;
use crate::plan::{Phase, Renames, Step};
use pg_query::protobuf::{AlterTableStmt, AlterTableType, CreatePolicyStmt, CreateStatsStmt, ObjectType, RoleSpecType, RuleStmt};
use pg_query::{DeparseOptions, Node, NodeEnum};
use std::collections::BTreeSet;

pub(super) const POLICY: &str = "policy";
pub(super) const ROW_SECURITY: &str = "row-security";
pub(super) const RULE: &str = "rule";
pub(super) const STATISTICS: &str = "statistics";
pub(super) const KINDS: [&str; 4] = [POLICY, ROW_SECURITY, RULE, STATISTICS];

pub(super) fn node_of(sql: &str) -> Option<NodeEnum> {
    pg_query::parse(sql, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node
}

fn policy_of(sql: &str) -> Option<CreatePolicyStmt> {
    match node_of(sql)? {
        NodeEnum::CreatePolicyStmt(p) => Some(*p),
        _ => None,
    }
}

fn rule_of(sql: &str) -> Option<RuleStmt> {
    match node_of(sql)? {
        NodeEnum::RuleStmt(r) => Some(*r),
        _ => None,
    }
}

fn statistics_of(sql: &str) -> Option<CreateStatsStmt> {
    match node_of(sql)? {
        NodeEnum::CreateStatsStmt(s) => Some(s),
        _ => None,
    }
}

/// The name of the statistics, which have a schema of their own, and their table.
pub(super) fn statistics_names(s: &CreateStatsStmt) -> Option<(QName, QName)> {
    let [Node { node: Some(NodeEnum::RangeVar(table)) }] = s.relations.as_slice() else { return None };
    Some((pg::qname_of(&pg::strings(&s.defnames))?, pg::qname(table)))
}

/// The name of the statistics among the parts of their table.
pub(super) fn statistics_name(name: &QName, table: &QName) -> String {
    if name.schema == table.schema { name.name.clone() } else { name.to_string() }
}

/// What an `ALTER TABLE` that says only this turns on: `ENABLE`, `FORCE`.
fn row_security(a: &AlterTableStmt) -> Option<BTreeSet<&'static str>> {
    let word = |n: &Node| match &n.node {
        Some(NodeEnum::AlterTableCmd(c)) if c.subtype == AlterTableType::AtEnableRowSecurity as i32 => Some("ENABLE"),
        Some(NodeEnum::AlterTableCmd(c)) if c.subtype == AlterTableType::AtForceRowSecurity as i32 => Some("FORCE"),
        _ => None,
    };
    (a.objtype == ObjectType::ObjectTable as i32 && !a.cmds.is_empty()).then(|| a.cmds.iter().map(word).collect()).flatten()
}

/// The kind and the table of such a statement.
pub(super) fn kind_of(node: &NodeEnum) -> Option<(&'static str, Option<QName>)> {
    match node {
        NodeEnum::CreatePolicyStmt(p) => Some((POLICY, p.table.as_ref().map(pg::qname))),
        NodeEnum::AlterTableStmt(a) if row_security(a).is_some() => Some((ROW_SECURITY, a.relation.as_ref().map(pg::qname))),
        NodeEnum::AlterTableStmt(a) => super::trigger_states::kind_of(a),
        // `_RETURN` is the query of a view.
        NodeEnum::RuleStmt(r) if r.rulename != "_RETURN" => Some((RULE, r.relation.as_ref().map(pg::qname))),
        // PostgreSQL gives a name to the ones without: they cannot be told apart.
        NodeEnum::CreateStatsStmt(s) => Some((STATISTICS, Some(statistics_names(s)?.1))),
        _ => None,
    }
}

/// The part of its table that the statement is; `None` for any other.
pub(super) fn part_of(o: &Opaque) -> Option<Part> {
    let comment = || super::part_comments::part_name(&o.sql, o.name.as_ref()?);
    let name = match o.kind.as_str() {
        kind if KINDS.contains(&kind) && comment().is_some() => comment()?,
        POLICY => policy_of(&o.sql)?.policy_name,
        ROW_SECURITY => String::new(),
        RULE => rule_of(&o.sql).map(|r| r.rulename).or_else(|| super::trigger_states::rule(&o.sql))?,
        STATISTICS => {
            let (name, table) = statistics_names(&statistics_of(&o.sql)?)?;
            statistics_name(&name, &table)
        }
        _ => return None,
    };
    o.name.as_ref()?;
    Some(Part::TablePart { object: o.kind.clone(), name })
}

fn key_of(o: &Opaque) -> Option<ItemKey> {
    Some(ItemKey::new(o.name.clone()?, part_of(o)?))
}

/// As compared: what is left out is what PostgreSQL gives, and the expressions are compared as those of a check.
pub(super) fn key(o: &Opaque, s: &Schema, domains: &Domains) -> Option<String> {
    let q = o.name.as_ref()?;
    if let Some(state) = super::trigger_states::key(&o.sql).filter(|_| matches!(o.kind.as_str(), RULE | super::trigger_states::TRIGGER)) {
        return Some(state);
    }
    if let Some(comment) = super::part_comments::text(&o.sql) {
        return Some(comment);
    }
    if o.kind == ROW_SECURITY {
        let NodeEnum::AlterTableStmt(a) = node_of(&o.sql)? else { return None };
        // As two statements that say one each.
        return Some(row_security(&a)?.into_iter().collect::<Vec<_>>().join(";\n"));
    }
    match o.kind.as_str() {
        RULE => return Some(super::same::normalize_with(&o.sql, domains)),
        STATISTICS => return statistics_key(&o.sql, q, s, domains),
        _ => {}
    }
    let p = policy_of(&o.sql)?;
    let parts = [("using", &p.qual), ("check", &p.with_check)].into_iter().filter_map(|(name, e)| Some((name.into(), pg::deparse_expr(e.as_deref()?).ok()?))).collect();
    let written = expressions(parts, q, s, domains);
    let mut roles: Vec<String> = p.roles.iter().map(role_text).collect();
    roles.sort();
    let command = if p.cmd_name.is_empty() { "all" } else { &p.cmd_name };
    Some(format!("{} {command} {} {}", p.permissive, roles.join(","), written.join(" ")))
}

/// Expressions on the columns of a table, each after its name, as those of a check are compared.
fn expressions(parts: Vec<(String, String)>, q: &QName, s: &Schema, domains: &Domains) -> Vec<String> {
    let mut t = s.tables.get(q).cloned().unwrap_or_else(|| Table::new(q.clone()));
    t.indexes.clear();
    t.constraints = parts.into_iter().map(|(name, e)| Constraint { name, kind: ConstraintKind::Check { expr: own_columns(e, q) }, comment: None, annotations: vec![], native_options: vec![] }).collect();
    alike::table(&t, domains).constraints.iter().map(|c| match &c.kind {
        ConstraintKind::Check { expr } => format!("{} {expr}", c.name),
        _ => String::new(),
    }).collect()
}

/// The order of the columns does not count, nor do the kinds when they are all there.
fn statistics_key(sql: &str, q: &QName, schema: &Schema, domains: &Domains) -> Option<String> {
    let s = statistics_of(sql)?;
    let kinds: BTreeSet<String> = pg::strings(&s.stat_types).into_iter().collect();
    let kinds = if kinds.len() == 3 { String::new() } else { kinds.into_iter().collect::<Vec<_>>().join(",") };
    let (mut on, mut parts) = (vec![], vec![]);
    for n in &s.exprs {
        let Some(NodeEnum::StatsElem(e)) = &n.node else { return None };
        match &e.expr {
            Some(x) => parts.push((String::new(), pg::deparse_expr(x).ok()?)),
            None => on.push(quote_ident(&e.name)),
        }
    }
    on.extend(expressions(parts, q, schema, domains));
    on.sort();
    Some(format!("{kinds} {}", on.join(",")))
}

/// The columns of the table without its name before them, as PostgreSQL gives them back.
fn own_columns(expr: String, q: &QName) -> String {
    if expr.to_uppercase().contains("SELECT") {
        return expr; // there the name may be needed
    }
    let Some(NodeEnum::SelectStmt(mut s)) = node_of(&format!("SELECT {expr}")) else { return expr };
    let Some(NodeEnum::ResTarget(t)) = s.target_list.first_mut().and_then(|n| n.node.as_mut()) else { return expr };
    let Some(mut root) = t.val.as_deref().and_then(|n| n.node.clone()) else { return expr };
    // SAFETY: the pointers come from `nodes_mut` on `root`, which only this loop uses.
    for (n, _, _) in unsafe { root.nodes_mut() } {
        if let pg_query::NodeMut::ColumnRef(c) = n {
            let fields = unsafe { &mut (*c).fields };
            let names = pg::strings(fields);
            let of_table = match names.as_slice() {
                [table, _] => *table == q.name,
                [schema, table, _] => *schema == q.schema && *table == q.name,
                _ => false,
            };
            if of_table && names.len() == fields.len() {
                fields.drain(..fields.len() - 1);
            }
        }
    }
    pg::deparse_expr(&Node { node: Some(root) }).unwrap_or(expr)
}

fn role_text(n: &Node) -> String {
    match &n.node {
        Some(NodeEnum::RoleSpec(r)) => match RoleSpecType::try_from(r.roletype) {
            Ok(RoleSpecType::RolespecCstring) => quote_ident(&r.rolename),
            Ok(RoleSpecType::RolespecCurrentRole) => "CURRENT_ROLE".into(),
            Ok(RoleSpecType::RolespecCurrentUser) => "CURRENT_USER".into(),
            Ok(RoleSpecType::RolespecSessionUser) => "SESSION_USER".into(),
            _ => "PUBLIC".into(),
        },
        _ => String::new(),
    }
}

/// The policy with its roles changed by `role`. The text stays as it is when none does.
pub(super) fn with_roles(sql: &str, role: &dyn Fn(&str) -> String) -> Option<String> {
    let mut p = policy_of(sql)?;
    let mut changed = false;
    for n in &mut p.roles {
        if let Some(NodeEnum::RoleSpec(r)) = &mut n.node
            && r.roletype == RoleSpecType::RolespecCstring as i32
        {
            let new = role(&r.rolename);
            changed |= new != r.rolename;
            r.rolename = new;
        }
    }
    changed.then(|| NodeEnum::CreatePolicyStmt(Box::new(p)).deparse(DeparseOptions::default()).ok()).flatten()
}

/// The statement of the table after one of its columns has a new name.
pub(super) fn rename_column(sql: &str, from: &str, to: &str) -> Option<String> {
    if let Some(r) = rule_of(sql) {
        return rename_in_rule(sql, &r.relation?.relname, from, to);
    }
    if let Some(mut s) = statistics_of(sql) {
        for n in &mut s.exprs {
            let Some(NodeEnum::StatsElem(e)) = &mut n.node else { return None };
            if e.name == from {
                e.name = to.into();
            }
            if let Some(x) = &mut e.expr {
                **x = renamed_expr(x, from, to)?;
            }
        }
        return NodeEnum::CreateStatsStmt(s).deparse(DeparseOptions::default()).ok();
    }
    let mut p = policy_of(sql)?;
    for e in [&mut p.qual, &mut p.with_check].into_iter().flatten() {
        **e = renamed_expr(e, from, to)?;
    }
    NodeEnum::CreatePolicyStmt(Box::new(p)).deparse(DeparseOptions::default()).ok()
}

fn renamed_expr(e: &Node, from: &str, to: &str) -> Option<Node> {
    let new = rewrite::rename_column_in_expr(&pg::deparse_expr(e).ok()?, from, to).ok()?;
    let NodeEnum::SelectStmt(s) = node_of(&format!("SELECT {new}"))? else { return None };
    match s.target_list.into_iter().next()?.node? {
        NodeEnum::ResTarget(t) => t.val.map(|v| *v),
        _ => None,
    }
}

/// `NEW.column`, `OLD.column` and `table.column`: without one of these before it, a name may be of another table.
fn rename_in_rule(sql: &str, table: &str, from: &str, to: &str) -> Option<String> {
    let tokens = pg_query::scan_tokens(sql).ok()?;
    let name = |i: usize| {
        let raw = &sql[tokens[i].start as usize..tokens[i].end as usize];
        if raw.starts_with('"') { raw.trim_matches('"').replace("\"\"", "\"") } else { raw.to_lowercase() }
    };
    let mut out = sql.to_string();
    for i in (2..tokens.len()).rev() {
        let of_table = |n: String| n == "new" || n == "old" || n == table;
        // After `schema.table` there is a dot too, but the name is the one of the table.
        if name(i) == from && name(i - 1) == "." && of_table(name(i - 2)) {
            out.replace_range(tokens[i].start as usize..tokens[i].end as usize, &quote_ident(to));
        }
    }
    Some(out)
}

/// Whether PostgreSQL writes the statement again in its own words: a query gets the names of its tables, and what
/// a rule runs is written as a view is.
pub(super) fn rewrites(kind: &str, sql: &str) -> bool {
    if kind == RULE {
        return rule_of(sql).is_some_and(|r| r.where_clause.is_some() || !r.actions.is_empty());
    }
    policy_of(sql).is_some_and(|p| [&p.qual, &p.with_check].into_iter().flatten().any(|e| pg::deparse_expr(e).is_ok_and(|e| e.contains("SELECT "))))
}

/// What the steps of a plan take away or change, that a policy, a rule or statistics may use.
#[derive(Default)]
struct Touched {
    relations: Vec<QName>,
    /// With whether they go: the others change type.
    columns: Vec<(QName, String, bool)>,
    functions: Vec<QName>,
    types: Vec<QName>,
}

impl Touched {
    fn of(steps: &[Step]) -> Self {
        let mut out = Self::default();
        for s in steps.iter().filter(|s| s.sql.starts_with("DROP ") || s.sql.starts_with("ALTER TABLE ")) {
            match node_of(&s.sql) {
                Some(NodeEnum::DropStmt(d)) => {
                    let name = |n: &Node| match &n.node {
                        Some(NodeEnum::List(l)) => pg::qname_of(&pg::strings(&l.items)),
                        Some(NodeEnum::TypeName(t)) => pg::qname_of(&pg::strings(&t.names)),
                        Some(NodeEnum::ObjectWithArgs(o)) => pg::qname_of(&pg::strings(&o.objname)),
                        _ => None,
                    };
                    let names = d.objects.iter().filter_map(name);
                    match ObjectType::try_from(d.remove_type) {
                        Ok(ObjectType::ObjectTable | ObjectType::ObjectView | ObjectType::ObjectMatview) => out.relations.extend(names),
                        Ok(ObjectType::ObjectFunction | ObjectType::ObjectProcedure) => out.functions.extend(names),
                        Ok(ObjectType::ObjectType | ObjectType::ObjectDomain) => out.types.extend(names),
                        _ => {}
                    }
                }
                Some(NodeEnum::AlterTableStmt(a)) => {
                    let Some(q) = a.relation.as_ref().map(pg::qname) else { continue };
                    for c in a.cmds.iter().filter_map(|n| match &n.node {
                        Some(NodeEnum::AlterTableCmd(c)) => Some(c),
                        _ => None,
                    }) {
                        if let Ok(kind @ (AlterTableType::AtDropColumn | AlterTableType::AtAlterColumnType)) = AlterTableType::try_from(c.subtype) {
                            out.columns.push((q.clone(), c.name.clone(), kind == AlterTableType::AtDropColumn));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// `was` is the statement as the database has it, `now` after the renames of the plan.
    fn used_by(&self, was: &Opaque, now: &Opaque, renames: &Renames) -> bool {
        let (old, new) = (refs(&was.sql), refs(&now.sql));
        self.relations.iter().any(|q| new.relations.contains(q))
            || self.functions.iter().any(|q| calls(&now.sql, q))
            || self.types.iter().any(|q| order::names_type(&now.sql, q))
            || self.columns.iter().any(|(q, c, goes)| {
                let (table, column) = before(renames, q, c);
                match was.kind.as_str() {
                    // An `INSERT` without a list, a `*`, a row: any column of what it names may count.
                    RULE if rule_of(&was.sql).is_some_and(|r| !r.actions.is_empty()) => old.relations.contains(&table),
                    // PostgreSQL makes them again after a new type.
                    STATISTICS => *goes && old.uses(&Thing::Column(table, column)),
                    _ => old.uses(&Thing::Column(table, column)),
                }
            })
    }
}

fn refs(sql: &str) -> Refs {
    let mut r = Refs::default();
    r.add(sql);
    r
}

/// The names that a column had before the plan.
fn before(renames: &Renames, q: &QName, column: &str) -> (QName, String) {
    let table = renames.tables.iter().find(|(_, new)| new == q).map_or(q, |(old, _)| old);
    let column = renames.columns.iter().find(|(t, _, new)| t == q && new == column).map_or(column, |(_, old, _)| old);
    (table.clone(), column.to_string())
}

/// The schema without these parts, and them.
fn apart(s: &Schema) -> (Schema, Vec<Opaque>) {
    let mut s = s.clone();
    let (parts, rest) = std::mem::take(&mut s.opaque).into_iter().partition(|o| key_of(o).is_some());
    s.opaque = rest;
    (s, parts)
}

fn has_table(s: &Schema, q: &QName) -> bool {
    s.tables.contains_key(q) || object_with_parts(s, q).is_some()
}

/// The kind of a table kept as text, or of a view, which has rules too.
fn object_with_parts<'a>(s: &'a Schema, q: &QName) -> Option<&'a str> {
    s.opaque.iter().find(|o| crate::compare::has_parts(&o.kind) && o.name.as_ref() == Some(q)).map(|o| o.kind.as_str())
}

/// The statement that drops it.
fn drop_statement(o: &Opaque, name: &str, q: &QName) -> Option<String> {
    Some(match o.kind.as_str() {
        STATISTICS => format!("DROP STATISTICS {}", quote_qname(&statistics_names(&statistics_of(&o.sql)?)?.0)),
        kind => format!("DROP {} {} ON {}", kind.to_uppercase(), quote_ident(name), quote_qname(q)),
    })
}

fn why_destructive(kind: &str) -> &'static str {
    match kind {
        RULE => crate::lang::pick("Elimina la regola: le istruzioni sulla tabella fanno altro", "Drops the rule: the statements on the table do something else"),
        STATISTICS => crate::lang::pick("Elimina le statistiche: PostgreSQL può scegliere piani più lenti", "Drops the statistics: PostgreSQL may choose slower plans"),
        _ => crate::lang::pick("Elimina la policy: cambia chi vede e modifica le righe", "Drops the policy: who sees and changes the rows is different"),
    }
}

pub(super) fn destructive(sql: String, k: &ItemKey, note: &str) -> Step {
    Step { destructive: true, note: Some(note.into()), ..st(sql, k) }
}

/// The words of `ROW_SECURITY` that the statements of a table say.
fn words(parts: &[Opaque], q: &QName) -> BTreeSet<&'static str> {
    let its = parts.iter().filter(|o| o.kind == ROW_SECURITY && o.name.as_ref() == Some(q));
    its.filter_map(|o| match node_of(&o.sql)? {
        NodeEnum::AlterTableStmt(a) => row_security(&a),
        _ => None,
    }).flatten().collect()
}

pub(super) type Made = (Vec<Step>, Vec<(String, String)>);

/// The plan between the schemas without these parts, with what drops them before and what creates them after.
pub(super) fn around(from: &Schema, to: &Schema, renames: &Renames, roles: &dyn Fn(&str) -> String, migrate: impl Fn(&Schema, &Schema) -> Made) -> Made {
    let mut cur = from.clone();
    renames.tables.iter().for_each(|(old, new)| rename_table_in(&mut cur, old, new));
    renames.columns.iter().for_each(|(q, old, new)| rename_column_in(&mut cur, q, old, new));
    let ((from, was), (cur, have), (to, want)) = (apart(from), apart(&cur), apart(to));
    let (mut steps, mut excluded) = migrate(&from, &to);
    if have.is_empty() && want.is_empty() {
        return (steps, excluded);
    }
    keep_called(&mut steps, &mut excluded, &to, &want);
    if steps.iter().all(|s| s.item.is_none()) {
        steps.clear();
    }
    let touched = Touched::of(&steps);
    let domains = (alike::domains(&cur), alike::domains(&to));
    let (mut first, mut last) = (vec![], vec![]);
    let mut again: BTreeSet<ItemKey> = BTreeSet::new();
    for (old, now) in was.iter().zip(&have).filter(|(_, o)| o.kind != ROW_SECURITY) {
        let (Some(k), Some(q)) = (key_of(now), &now.name) else { continue };
        if !has_table(&to, q) {
            // It goes with its table; one that names another table that goes would stop it.
            if !touched.used_by(old, now, renames) || touched.relations.iter().all(|r| r == q || !refs(&now.sql).relations.contains(r)) {
                continue;
            }
        }
        let new = want.iter().find(|o| key_of(o).as_ref() == Some(&k));
        let same = new.is_some_and(|n| key(n, &to, &domains.1) == key(now, &cur, &domains.0));
        if same && !touched.used_by(old, now, renames) {
            continue;
        }
        let Part::TablePart { name, .. } = &k.part else { continue };
        let Some(sql) = drop_statement(now, name, q) else { continue };
        first.push(if new.is_none() { destructive(sql, &k, why_destructive(&now.kind)) } else { st(sql, &k) });
        again.insert(k);
    }
    let known: BTreeSet<ItemKey> = have.iter().filter_map(key_of).collect();
    // One of a new table is not there when the table waits.
    let ready = |q: &QName| has_table(&cur, q) || !excluded.iter().any(|(i, _)| [Part::Table, Part::Object { object: "table".into() }, Part::Object { object: "view".into() }].iter().any(|p| *i == ItemKey::new(q.clone(), p.clone()).id()));
    let item = |k: &ItemKey| {
        let part = if has_table(&cur, &k.name) { k.part.clone() } else if to.tables.contains_key(&k.name) { Part::Table } else { Part::Object { object: object_with_parts(&to, &k.name).unwrap_or("table").into() } };
        ItemKey::new(k.name.clone(), part)
    };
    let tables: BTreeSet<&QName> = have.iter().chain(&want).filter(|o| o.kind == ROW_SECURITY).filter_map(|o| o.name.as_ref()).filter(|q| has_table(&to, q) && ready(q)).collect();
    for q in tables {
        let k = item(&ItemKey::new(q.clone(), Part::TablePart { object: ROW_SECURITY.into(), name: String::new() }));
        let (a, b) = (words(&have, q), words(&want, q));
        let table = quote_qname(q);
        last.extend(b.difference(&a).map(|w| st(format!("ALTER TABLE {table} {w} ROW LEVEL SECURITY"), &k)));
        let off = crate::lang::pick("Le policy della tabella non valgono più: tutti vedono e modificano le righe secondo i permessi", "The policies of the table no longer count: everyone sees and changes the rows as the privileges say");
        last.extend(a.difference(&b).map(|w| destructive(format!("ALTER TABLE {table} {} ROW LEVEL SECURITY", if *w == "ENABLE" { "DISABLE" } else { "NO FORCE" }), &k, off)));
    }
    for o in want.iter().filter(|o| o.kind != ROW_SECURITY) {
        let (Some(k), Some(q)) = (key_of(o), &o.name) else { continue };
        if (!known.contains(&k) || again.contains(&k)) && has_table(&to, q) && ready(q) {
            last.push(st(with_roles(&o.sql, roles).unwrap_or_else(|| o.sql.clone()), &item(&k)));
        }
    }
    let at = steps.iter().position(|s| s.phase == Phase::After).unwrap_or(steps.len());
    steps.splice(at..at, last);
    let at = steps.iter().position(|s| s.phase == Phase::Inside && !s.sql.starts_with("SET ") && !s.sql.contains(" RENAME ")).unwrap_or(steps.len());
    steps.splice(at..at, first);
    (steps, excluded)
}

/// A function that one of these of the target still calls stays.
fn keep_called(steps: &mut Vec<Step>, excluded: &mut Vec<(String, String)>, to: &Schema, want: &[Opaque]) {
    for q in Touched::of(steps).functions {
        let stays = to.opaque.iter().any(|o| o.kind == "function" && o.name.as_ref() == Some(&q));
        let Some(Part::TablePart { object, name }) = want.iter().filter(|_| !stays).find(|o| calls(&o.sql, &q)).and_then(part_of) else { continue };
        let id = ItemKey::new(q, Part::Object { object: "function".into() }).id();
        steps.retain(|s| s.item.as_ref() != Some(&id));
        if !excluded.iter().any(|(i, _)| *i == id) {
            excluded.push((id, match object.as_str() {
                RULE => crate::tr!("La regola {name} la usa: scegli anche la modifica della regola", "The rule {name} uses it: also choose the change of the rule"),
                STATISTICS => crate::tr!("Le statistiche {name} la usano: scegli anche la modifica delle statistiche", "The statistics {name} use it: also choose the change of the statistics"),
                _ => crate::tr!("La policy {name} la usa: scegli anche la modifica della policy", "The policy {name} uses it: also choose the change of the policy"),
            }));
        }
    }
}

/// The columns that go away while a policy, a rule or statistics of the target still use them.
pub(super) fn held_columns(from: &Schema, to: &Schema, renames: &Renames) -> Vec<(QName, String, String)> {
    let mut out = vec![];
    for o in to.opaque.iter().filter(|o| o.kind != ROW_SECURITY) {
        let Some(Part::TablePart { name: by, .. }) = part_of(o) else { continue };
        let mut used = refs(&o.sql);
        if o.kind == RULE {
            used.columns.extend(targets(&o.sql));
        }
        for (q, a) in &from.tables {
            let now = renames.tables.iter().find(|(old, _)| old == q).map_or(q, |(_, new)| new);
            let Some(b) = to.tables.get(now).filter(|_| used.relations.contains(now)) else { continue };
            for c in &a.columns {
                let name = renames.columns.iter().find(|(t, old, _)| t == now && *old == c.name).map_or(&c.name, |(_, _, new)| new);
                if used.columns.contains(name) && !b.columns.iter().any(|x| x.name == *name) {
                    out.push((q.clone(), c.name.clone(), match o.kind.as_str() {
                        RULE => crate::tr!("La regola {by} usa la colonna: scegli anche la modifica della regola", "The rule {by} uses the column: also choose the change of the rule"),
                        STATISTICS => crate::tr!("Le statistiche {by} usano la colonna: scegli anche la modifica delle statistiche", "The statistics {by} use the column: also choose the change of the statistics"),
                        _ => crate::tr!("La policy {by} usa la colonna: scegli anche la modifica della policy", "The policy {by} uses the column: also choose the change of the policy"),
                    }));
                }
            }
        }
    }
    out
}

/// The columns that the statements of a rule write to.
fn targets(sql: &str) -> BTreeSet<String> {
    fn walk(v: &serde_json::Value, out: &mut BTreeSet<String>) {
        match v {
            serde_json::Value::Object(m) => {
                out.extend(m.get("ResTarget").and_then(|t| t.get("name")).and_then(|n| n.as_str()).filter(|n| !n.is_empty()).map(String::from));
                m.values().for_each(|v| walk(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    if let Ok(v) = serde_json::to_value(rule_of(sql).map(|r| r.actions)) {
        walk(&v, &mut out);
    }
    out
}

/// Gives the policies and the rules that read one of the columns, and are the same on both sides, the words of the Project.
pub(super) fn follow(read: &[Thing], cur: &Schema, to: &mut Schema, project: &Schema, unchanged: &dyn Fn(&ItemKey) -> bool) {
    for o in cur.opaque.iter().filter(|o| matches!(o.kind.as_str(), POLICY | RULE)) {
        let used = refs(&o.sql);
        let Some(k) = key_of(o).filter(|k| read.iter().any(|t| used.uses(t)) && unchanged(k)) else { continue };
        if let Some(new) = project.opaque.iter().find(|x| key_of(x).as_ref() == Some(&k)) {
            to.opaque.iter_mut().filter(|x| key_of(x).as_ref() == Some(&k)).for_each(|x| x.sql = new.sql.clone());
        }
    }
}
