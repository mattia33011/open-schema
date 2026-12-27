//! Two ways of writing the same thing: Postgres gives back a default with its type (`'a'::text`) and
//! a sequence with every option, the Project may leave them out.

use crate::model::*;
use crate::plan::{created, signature_type, text_of};
use crate::sql::pg::{literal, quote_ident, quote_qname};
use pg_query::protobuf::{a_const::Val, DefElem, TypeName};
use pg_query::{Node, NodeEnum};
use std::collections::BTreeMap;

/// The expression of a `SELECT` with that only.
fn expression(sql: &str) -> Option<NodeEnum> {
    let NodeEnum::SelectStmt(s) = pg_query::parse(&format!("SELECT {sql}"), 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node? else { return None };
    let [Node { node: Some(NodeEnum::ResTarget(t)) }] = s.target_list.as_slice() else { return None };
    t.val.as_ref()?.node.clone()
}

fn type_of(data_type: &str) -> Option<TypeName> {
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
        return Some(d.clone());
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
    let Some(Val::Sval(s)) = value.val else { return None };
    let exact = |t: &str| matches!(t, "int2" | "int4" | "int8" | "numeric");
    if exact(&cast) && exact(&column) && is_number(&s.sval) {
        return Some(Some(s.sval));
    }
    (cast == column).then(|| Some(literal(&s.sval)))
}

/// `-1`, `2.50`: as Postgres prints it, so that it reads the same with and without quotes.
fn is_number(s: &str) -> bool {
    let (whole, decimals) = s.strip_prefix('-').unwrap_or(s).split_once('.').unwrap_or((s.strip_prefix('-').unwrap_or(s), "0"));
    [whole, decimals].iter().all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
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

/// The owning columns stated apart from the sequences.
pub(crate) fn sequence_owners(s: &Schema) -> BTreeMap<QName, String> {
    let mut m = BTreeMap::new();
    for (q, column) in s.opaque.iter().filter_map(owner_statement) {
        match column {
            Some(c) => m.insert(q, c),
            None => m.remove(&q),
        };
    }
    m
}

/// What a `CREATE SEQUENCE` states, with the defaults written out.
#[derive(Debug)]
pub(crate) struct Sequence {
    pub persistence: String,
    pub data_type: String,
    pub increment: i128,
    pub min: i128,
    pub max: i128,
    pub start: i128,
    pub cache: i128,
    pub cycle: bool,
    pub owned_by: Option<String>,
    /// Whether the statement itself says who owns the sequence, `NONE` included.
    pub states_owner: bool,
    /// `MINVALUE` and `MAXVALUE` written, not the default ones.
    pub bounded: (bool, bool),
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
