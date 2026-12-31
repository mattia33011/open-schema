//! Two ways of writing the same thing: Postgres gives back a default with its type (`'a'::text`) and
//! a sequence with every option, the Project may leave them out.

use super::constants::{canonical, number};
use super::language::{Domains, Sequence};
use super::plan::{created, signature_type, text_of};
use crate::model::*;
use crate::sql::pg::{literal, quote_ident, quote_qname};
use pg_query::protobuf::{a_const::Val, AlterTableType, DefElem, DefElemAction, ObjectType, TypeName, ViewCheckOption, ViewStmt};
use pg_query::{Node, NodeEnum};

/// The expression of a `SELECT` with that only.
pub(super) fn expression(sql: &str) -> Option<NodeEnum> {
    let NodeEnum::SelectStmt(s) = pg_query::parse(&format!("SELECT {sql}"), 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node? else { return None };
    let [Node { node: Some(NodeEnum::ResTarget(t)) }] = s.target_list.as_slice() else { return None };
    t.val.as_ref()?.node.clone()
}

pub(super) fn type_of(data_type: &str) -> Option<TypeName> {
    match expression(&format!("NULL::{data_type}"))? {
        NodeEnum::TypeCast(c) => c.type_name,
        _ => None,
    }
}

/// The default as compared: a constant without the cast to the type of its column, which Postgres
/// adds, and a whole or decimal number without quotes. Any other default stays as it is.
pub(crate) fn default_text(c: &Column) -> Option<String> {
    let d = c.default.as_ref()?;
    if !d.contains('\'') && !d.to_uppercase().starts_with("NULL") {
        return Some(number(d).unwrap_or_else(|| d.clone()));
    }
    constant(d, &c.data_type).unwrap_or_else(|| Some(d.clone()))
}

/// `None` when it is not such a constant, `Some(None)` for `NULL`: the same as no default.
fn constant(default: &str, data_type: &str) -> Option<Option<String>> {
    let column = signature_type(&type_of(data_type)?)?;
    let (value, cast) = match expression(default)? {
        NodeEnum::TypeCast(c) => {
            let t = c.type_name?;
            // `varchar(3)` cuts the value, `varchar` does not.
            if !t.typmods.is_empty() {
                return None;
            }
            (c.arg?.node?, signature_type(&t)?)
        }
        n => (n, column.clone()),
    };
    let NodeEnum::AConst(value) = value else { return None };
    if value.isnull {
        return (cast == column).then_some(None);
    }
    let s = match value.val {
        Some(Val::Sval(s)) => s,
        // `b'101'`
        Some(Val::Bsval(b)) if matches!(column.as_str(), "bit" | "varbit") && b.bsval.starts_with('b') => pg_query::protobuf::String { sval: b.bsval[1..].to_string() },
        _ => return None,
    };
    let exact = |t: &str| matches!(t, "int2" | "int4" | "int8" | "numeric");
    // The same with and without quotes.
    if exact(&cast)
        && (exact(&column) || matches!(column.as_str(), "float4" | "float8"))
        && let Some(n) = number(&s.sval)
    {
        return Some(Some(n));
    }
    (cast == column).then(|| Some(literal(&canonical(&s.sval, &column).unwrap_or(s.sval))))
}

/// The column of an `OWNED BY`, with its schema; `Some(None)` for `NONE`.
fn owning_column(d: &DefElem) -> Option<Option<String>> {
    let Some(NodeEnum::List(l)) = d.arg.as_ref().and_then(|a| a.node.as_ref()) else { return None };
    let mut names = l.items.iter().map(text_of).collect::<Option<Vec<_>>>()?;
    if names == ["none"] {
        return Some(None);
    }
    if names.len() == 2 {
        names.insert(0, "public");
    }
    Some(Some(names.iter().map(|n| quote_ident(n)).collect::<Vec<_>>().join(".")))
}

/// The sequence and the column of an `ALTER SEQUENCE … OWNED BY`, which is kept without a name.
pub(crate) fn owner_statement(o: &Opaque) -> Option<(QName, Option<String>)> {
    if o.name.is_some() || !o.sql.to_uppercase().contains("OWNED BY") {
        return None;
    }
    let NodeEnum::AlterSeqStmt(s) = pg_query::parse(&o.sql, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node? else { return None };
    let r = s.sequence?;
    let [Node { node: Some(NodeEnum::DefElem(d)) }] = s.options.as_slice() else { return None };
    let schema = if r.schemaname.is_empty() { "public" } else { &r.schemaname };
    (d.defname == "owned_by").then(|| owning_column(d)).flatten().map(|c| (QName::new(schema, &r.relname), c))
}

/// A `CREATE SEQUENCE … OWNED BY` in two statements: the column may be created between them, with a
/// default that reads the sequence.
pub(crate) fn owner_apart(o: &Opaque) -> Option<(String, String)> {
    let q = o.name.as_ref().filter(|_| o.kind == "sequence")?;
    let mut parsed = pg_query::parse(&o.sql, 0).ok()?;
    let NodeEnum::CreateSeqStmt(s) = parsed.protobuf.stmts.first_mut()?.stmt.as_mut()?.node.as_mut()? else { return None };
    let at = s.options.iter().position(|n| matches!(&n.node, Some(NodeEnum::DefElem(d)) if d.defname == "owned_by"))?;
    let Some(NodeEnum::DefElem(d)) = s.options.remove(at).node else { return None };
    let owner = owning_column(&d)??;
    Some((parsed.deparse(pg_query::DeparseOptions::default()).ok()?, format!("ALTER SEQUENCE {} OWNED BY {owner}", quote_qname(q))))
}

/// The role an `OWNER TO` gives an object kept as text to.
pub(crate) fn role_of(o: &Opaque) -> Option<String> {
    let text = normalize_stmt(&o.sql);
    text.strip_prefix("ALTER ")?.split_once(" OWNER TO ").map(|(_, role)| role.trim_end_matches(';').to_string())
}

/// The statements of a sequence without the one that gives it to a role, and that one.
pub(crate) fn role_apart<'a>(stmts: &[&'a Opaque]) -> (Vec<&'a Opaque>, Option<&'a Opaque>) {
    let (role, rest): (Vec<&Opaque>, Vec<&Opaque>) = stmts.iter().copied().partition(|o| role_of(o).is_some());
    (rest, role.last().copied())
}

/// `owner`: the column an `ALTER SEQUENCE … OWNED BY` gives it to, for a `CREATE` that does not say.
pub(crate) fn sequence(stmts: &[&Opaque], owner: Option<&String>) -> Option<Sequence> {
    let NodeEnum::CreateSeqStmt(s) = created(stmts)? else { return None };
    let (mut data_type, mut increment, mut min, mut max, mut start, mut cache, mut cycle, mut owned_by, mut states_owner) = ("int8".to_string(), 1, None, None, None, 1, false, owner.cloned(), false);
    let number = |n: Option<&NodeEnum>| match n {
        Some(NodeEnum::Integer(i)) => Some(i128::from(i.ival)),
        Some(NodeEnum::Float(f)) => f.fval.parse().ok(),
        _ => None,
    };
    for o in &s.options {
        let Some(NodeEnum::DefElem(d)) = &o.node else { return None };
        let arg = d.arg.as_ref().and_then(|a| a.node.as_ref());
        match d.defname.as_str() {
            "as" => match arg {
                Some(NodeEnum::TypeName(t)) => data_type = signature_type(t)?,
                _ => return None,
            },
            "increment" => increment = number(arg)?,
            "minvalue" => min = number(arg),
            "maxvalue" => max = number(arg),
            "start" => start = Some(number(arg)?),
            "cache" => cache = number(arg)?,
            "cycle" => cycle = matches!(arg, Some(NodeEnum::Boolean(b)) if b.boolval),
            "owned_by" => {
                owned_by = owning_column(d)?;
                states_owner = true;
            }
            _ => return None,
        }
    }
    let (low, high) = match data_type.as_str() {
        "int2" => (i128::from(i16::MIN), i128::from(i16::MAX)),
        "int4" => (i128::from(i32::MIN), i128::from(i32::MAX)),
        _ => (i128::from(i64::MIN), i128::from(i64::MAX)),
    };
    let up = increment > 0;
    let (dmin, dmax) = if up { (1, high) } else { (low, -1) };
    let bounded = (min.is_some_and(|x| x != dmin), max.is_some_and(|x| x != dmax));
    let (min, max) = (min.unwrap_or(dmin), max.unwrap_or(dmax));
    let persistence = s.sequence.map(|r| r.relpersistence).unwrap_or_default();
    Some(Sequence { persistence, data_type, increment, min, max, start: start.unwrap_or(if up { min } else { max }), cache, cycle, owned_by, states_owner, bounded })
}

/// The view without the qualifiers that say nothing: `t.id` where `t` is all its SELECT reads from.
/// PostgreSQL adds them when it gives a view back, up to version 15 everywhere and later only inside a
/// UNION or a subquery. `None` when there is nothing to take away.
fn unqualified(sql: &str, parsed: &pg_query::protobuf::ParseResult) -> Option<String> {
    use serde_json::Value;

    /// What the columns of one SELECT may be qualified with, and the names it gives to something else.
    struct Scope<'a> {
        only: Option<&'a str>,
        taken: Vec<&'a str>,
    }

    fn last(column: &Value) -> Option<&str> {
        column["fields"].as_array()?.last()?["node"]["String"]["sval"].as_str()
    }

    fn select(s: &Value, out: &mut Vec<usize>) {
        if !s["larg"].is_null() {
            select(&s["larg"], out);
            select(&s["rarg"], out);
            return walk(&s["with_clause"], &Scope { only: None, taken: vec![] }, out);
        }
        let only = match s["from_clause"].as_array().map(Vec::as_slice) {
            Some([one]) => one["node"].as_object().and_then(|n| n.values().next()).and_then(|r| r["alias"]["aliasname"].as_str().or(r["relname"].as_str())),
            _ => None,
        };
        // ORDER BY and DISTINCT ON take a bare name as a result first: there `t.id` is not `id` when
        // the SELECT calls something else `id`.
        let results = s["target_list"].as_array().into_iter().flatten().map(|t| &t["node"]["ResTarget"]);
        let taken = results.filter_map(|t| t["name"].as_str().filter(|n| last(&t["val"]["node"]["ColumnRef"]) != Some(*n))).collect();
        let (all, sorted) = (Scope { only, taken: vec![] }, Scope { only, taken });
        for (k, v) in s.as_object().into_iter().flatten() {
            walk(v, if matches!(k.as_str(), "sort_clause" | "distinct_clause") { &sorted } else { &all }, out);
        }
    }

    fn walk<'a>(v: &'a Value, scope: &Scope<'a>, out: &mut Vec<usize>) {
        match v {
            Value::Object(m) => {
                if let Some(s) = m.get("SelectStmt") {
                    select(s, out);
                } else if let Some(c) = m.get("ColumnRef") {
                    let fields = c["fields"].as_array().map(Vec::as_slice);
                    if let (Some([table, _]), Some(name)) = (fields, last(c))
                        && scope.only.is_some_and(|t| table["node"]["String"]["sval"] == t)
                        && !scope.taken.contains(&name)
                    {
                        out.extend(c["location"].as_u64().map(|l| l as usize));
                    }
                } else {
                    m.values().for_each(|v| walk(v, scope, out));
                }
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, scope, out)),
            _ => {}
        }
    }

    let [stmt] = parsed.stmts.as_slice() else { return None };
    let query = match stmt.stmt.as_ref()?.node.as_ref()? {
        NodeEnum::ViewStmt(v) => v.query.as_ref()?,
        NodeEnum::CreateTableAsStmt(t) => t.query.as_ref()?,
        _ => return None,
    };
    let mut at = vec![];
    walk(&serde_json::to_value(query).ok()?, &Scope { only: None, taken: vec![] }, &mut at);
    if at.is_empty() {
        return None;
    }
    // From the qualifier to the column, dot included.
    let tokens = pg_query::scan_tokens(sql).ok()?;
    let mut text = sql.to_string();
    at.sort_unstable();
    for start in at.into_iter().rev() {
        let i = tokens.iter().position(|t| t.start as usize == start)?;
        text.replace_range(start..tokens.get(i + 2)?.start as usize, "");
    }
    Some(text)
}

/// `WITH (…)` in one order, every option with its value.
fn view_options(options: Vec<Node>) -> Vec<Node> {
    let mut v: Vec<(String, Node)> = options
        .into_iter()
        .map(|mut n| {
            let Some(NodeEnum::DefElem(d)) = &mut n.node else { return (String::new(), n) };
            if let Some(value) = super::text_table::value(d) {
                d.arg = Some(Box::new(Node { node: Some(NodeEnum::String(pg_query::protobuf::String { sval: value })) }));
            }
            (d.defname.clone(), n)
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(_, n)| n).collect()
}

/// The view as PostgreSQL gives it back: the check among the options, the names of the columns in the query.
fn view(v: &mut ViewStmt) {
    v.replace = false;
    let check = match ViewCheckOption::try_from(v.with_check_option) {
        Ok(ViewCheckOption::LocalCheckOption) => Some("local"),
        Ok(ViewCheckOption::CascadedCheckOption) => Some("cascaded"),
        _ => None,
    };
    if let Some(check) = check {
        let arg = Node { node: Some(NodeEnum::String(pg_query::protobuf::String { sval: check.into() })) };
        v.options.push(Node { node: Some(NodeEnum::DefElem(Box::new(DefElem { defname: "check_option".into(), arg: Some(Box::new(arg)), defaction: DefElemAction::DefelemUnspec as i32, ..Default::default() }))) });
        v.with_check_option = ViewCheckOption::NoCheckOption as i32;
    }
    v.options = view_options(std::mem::take(&mut v.options));
    // Of a UNION the first SELECT names the columns.
    let mut select = match v.query.as_mut().and_then(|q| q.node.as_mut()) {
        Some(NodeEnum::SelectStmt(s)) => s,
        _ => return,
    };
    while select.larg.is_some() {
        let Some(left) = &mut select.larg else { return };
        select = left;
    }
    let is_column = |n: &Node| matches!(&n.node, Some(NodeEnum::ResTarget(t)) if !matches!(t.val.as_ref().and_then(|v| v.node.as_ref()), Some(NodeEnum::ColumnRef(c)) if c.fields.iter().any(|f| matches!(f.node, Some(NodeEnum::AStar(_))))));
    if v.aliases.len() > select.target_list.len() || !select.target_list.iter().all(is_column) {
        return;
    }
    for (n, alias) in select.target_list.iter_mut().zip(std::mem::take(&mut v.aliases)) {
        let (Some(NodeEnum::ResTarget(t)), Some(alias)) = (&mut n.node, text_of(&alias)) else { continue };
        let own = matches!(t.val.as_ref().and_then(|v| v.node.as_ref()), Some(NodeEnum::ColumnRef(c)) if c.fields.last().and_then(text_of) == Some(alias));
        t.name = if own { String::new() } else { alias.to_string() };
    }
}

/// `ATTACH PARTITION` says the same with `ONLY`, and `public` is implied.
fn attach(a: &mut pg_query::protobuf::AlterTableStmt) {
    let [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] = a.cmds.as_mut_slice() else { return };
    let Some(NodeEnum::PartitionCmd(p)) = c.def.as_mut().and_then(|d| d.node.as_mut()) else { return };
    for r in a.relation.iter_mut().chain(&mut p.name) {
        r.inh = true;
        if r.schemaname.is_empty() {
            r.schemaname = "public".into();
        }
    }
}

/// `ALTER VIEW … OWNER TO` says the same as `ALTER TABLE`, which `pg_dump` writes, and `public` is implied.
fn change_owner(a: &mut pg_query::protobuf::AlterTableStmt) {
    let [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] = a.cmds.as_slice() else { return };
    if c.subtype != AlterTableType::AtChangeOwner as i32 {
        return;
    }
    a.objtype = ObjectType::ObjectTable as i32;
    for r in a.relation.iter_mut().filter(|r| r.schemaname.is_empty()) {
        r.schemaname = "public".into();
    }
}

/// Opaque statements compare by their deparsed form, so formatting does not count; nor do the
/// qualifiers PostgreSQL adds to the columns of a view.
pub(crate) fn normalize_stmt(sql: &str) -> String {
    normalize_with(sql, &Domains::new())
}

/// The same, where the domains say what a cast adds.
pub(crate) fn normalize_with(sql: &str, domains: &Domains) -> String {
    if let Some(key) = super::comments::key(sql).or_else(|| super::part_comments::key(sql)).or_else(|| super::alike::object(sql, domains)) {
        return key;
    }
    // `CREATE OR REPLACE` creates the same object as `CREATE` (the database prints the former).
    let canon = |mut r: pg_query::ParseResult| {
        for st in &mut r.protobuf.stmts {
            match st.stmt.as_mut().and_then(|n| n.node.as_mut()) {
                Some(NodeEnum::ViewStmt(v)) => view(v),
                Some(NodeEnum::CreateTableAsStmt(t)) => {
                    if let Some(i) = &mut t.into {
                        // `WITH NO DATA` is how it is created, not what it is.
                        i.skip_data = false;
                        i.options = view_options(std::mem::take(&mut i.options));
                        if i.access_method == "heap" {
                            i.access_method.clear();
                        }
                    }
                }
                Some(NodeEnum::AlterTableStmt(a)) => {
                    attach(a);
                    change_owner(a);
                }
                _ => {}
            }
        }
        r.deparse(pg_query::DeparseOptions::default())
    };
    let constants = pg_query::parse(sql, 0).ok().and_then(|r| super::alike::with_constants(sql, &r.protobuf));
    let sql = constants.as_deref().unwrap_or(sql);
    let parsed = pg_query::parse(sql, 0).and_then(|r| match unqualified(sql, &r.protobuf) {
        Some(bare) => pg_query::parse(&bare, 0),
        None => Ok(r),
    });
    parsed.and_then(canon).unwrap_or_else(|_| sql.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_qualifier_that_says_nothing_does_not_count() {
        for (a, b) in [
            ("SELECT id FROM s.t", "SELECT t.id FROM s.t"),
            ("SELECT x.id FROM s.t x WHERE x.a > 0 ORDER BY x.id", "SELECT id FROM s.t x WHERE a > 0 ORDER BY id"),
            ("SELECT id FROM t UNION SELECT a FROM t", "SELECT t.id FROM t UNION SELECT t.a FROM t"),
            ("SELECT id, (SELECT max(a) FROM u) FROM t", "SELECT t.id, (SELECT max(u.a) FROM u) FROM t"),
            ("WITH w AS (SELECT id FROM t) SELECT id FROM w", "WITH w AS (SELECT t.id FROM t) SELECT w.id FROM w"),
            ("SELECT \"Tà\" FROM \"T b\"", "SELECT \"T b\" . \"Tà\" FROM \"T b\""),
            ("SELECT id AS id, a AS b FROM t ORDER BY id", "SELECT t.id, t.a AS b FROM t ORDER BY t.id"),
        ] {
            for create in ["CREATE VIEW s.v AS", "CREATE MATERIALIZED VIEW s.v AS"] {
                assert_eq!(normalize_stmt(&format!("{create} {a}")).replace("id AS id", "id"), normalize_stmt(&format!("{create} {b}")), "{a}");
            }
        }
    }

    /// PostgreSQL gives back the second.
    #[test]
    fn the_options_and_the_columns_of_a_view_are_the_same() {
        for (project, db) in [
            ("VIEW v AS SELECT a FROM t WITH CHECK OPTION", "VIEW v WITH (check_option=cascaded) AS SELECT a FROM t"),
            ("VIEW v WITH (security_invoker, security_barrier=true) AS SELECT a FROM t WITH LOCAL CHECK OPTION", "VIEW v WITH (security_barrier=true, security_invoker=true, check_option=local) AS SELECT a FROM t"),
            ("VIEW v (z, b) AS SELECT a, b, c FROM t", "VIEW v AS SELECT a AS z, b, c FROM t"),
            ("VIEW v (z) AS SELECT a FROM t UNION SELECT b FROM t", "VIEW v AS SELECT a AS z FROM t UNION SELECT b FROM t"),
            ("MATERIALIZED VIEW v USING heap WITH (fillfactor='50') AS SELECT a FROM t WITH NO DATA", "MATERIALIZED VIEW v WITH (fillfactor=50) AS SELECT a FROM t"),
        ] {
            assert_eq!(normalize_stmt(&format!("CREATE {project}")), normalize_stmt(&format!("CREATE {db}")), "{project}");
        }
        for (a, b) in [
            ("v AS SELECT a FROM t WITH CHECK OPTION", "v AS SELECT a FROM t WITH LOCAL CHECK OPTION"),
            ("v AS SELECT a FROM t WITH CHECK OPTION", "v AS SELECT a FROM t"),
            ("v (z) AS SELECT a FROM t", "v AS SELECT a FROM t"),
            // Which columns these are is known only to the database.
            ("v (z) AS SELECT * FROM t", "v AS SELECT * FROM t"),
            ("v WITH (security_barrier=false) AS SELECT a FROM t", "v WITH (security_barrier) AS SELECT a FROM t"),
        ] {
            assert_ne!(normalize_stmt(&format!("CREATE VIEW {a}")), normalize_stmt(&format!("CREATE VIEW {b}")), "{a}");
        }
    }

    #[test]
    fn a_qualifier_that_chooses_a_column_counts() {
        for (a, b) in [
            ("SELECT t.id FROM t, u", "SELECT id FROM t, u"),
            ("SELECT t.id FROM t JOIN u ON true", "SELECT u.id FROM t JOIN u ON true"),
            // The one outside, and the one inside.
            ("SELECT (SELECT max(u.a) FROM u WHERE u.id = t.id) FROM t", "SELECT (SELECT max(u.a) FROM u WHERE u.id = id) FROM t"),
            // The column, and the result with its name.
            ("SELECT -id AS id FROM t ORDER BY t.id", "SELECT -id AS id FROM t ORDER BY id"),
            ("SELECT DISTINCT ON (t.id) -id AS id FROM t", "SELECT DISTINCT ON (id) -id AS id FROM t"),
        ] {
            assert_ne!(normalize_stmt(&format!("CREATE VIEW s.v AS {a}")), normalize_stmt(&format!("CREATE VIEW s.v AS {b}")), "{a}");
        }
    }
}
