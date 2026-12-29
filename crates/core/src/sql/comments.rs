//! The comments of what is kept as text (views, functions, types): part of their object, which does not
//! have to be made again when only they change.

use super::pg::{deparse_type, literal, qname_of, quote_qname, strings};
use super::language::Domains;
use super::plan::st;
use super::same::normalize_with;
use crate::compare::{ItemKey, Part};
use crate::model::*;
use crate::plan::{Phase, PlanOptions, Step};
use pg_query::protobuf::{CommentStmt, ObjectType};
use pg_query::{Node, NodeEnum};
use std::collections::{BTreeMap, BTreeSet};

/// A `COMMENT ON` a view, a function or a type.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Comment {
    pub kind: &'static str,
    pub name: QName,
    /// Of a function, when they are stated: its arguments.
    args: Option<Vec<String>>,
    /// The words that start the statement, up to `IS`.
    on: String,
    text: String,
}

fn function_name(n: &Node) -> Option<(QName, Option<Vec<String>>)> {
    let Some(NodeEnum::ObjectWithArgs(o)) = &n.node else { return None };
    let arg = |a: &Node| match &a.node {
        Some(NodeEnum::TypeName(t)) => deparse_type(t).ok(),
        _ => None,
    };
    let args = o.objargs.iter().map(arg).collect::<Option<Vec<_>>>()?;
    Some((qname_of(&strings(&o.objname))?, (!o.args_unspecified).then_some(args)))
}

/// The comment of an object kept as text; `None` for any other statement, and for one that takes it away.
pub(super) fn of(c: &CommentStmt) -> Option<Comment> {
    let object = c.object.as_deref()?;
    let (kind, word) = match ObjectType::try_from(c.objtype).ok()? {
        ObjectType::ObjectView => ("view", "VIEW"),
        ObjectType::ObjectMatview => ("view", "MATERIALIZED VIEW"),
        ObjectType::ObjectFunction => ("function", "FUNCTION"),
        ObjectType::ObjectProcedure => ("function", "PROCEDURE"),
        ObjectType::ObjectRoutine => ("function", "ROUTINE"),
        ObjectType::ObjectType => ("type", "TYPE"),
        ObjectType::ObjectDomain => ("type", "DOMAIN"),
        _ => return None,
    };
    let (name, args) = match (&object.node, kind) {
        (_, "function") => function_name(object)?,
        (Some(NodeEnum::List(l)), _) => (qname_of(&strings(&l.items))?, None),
        (Some(NodeEnum::TypeName(t)), _) => (qname_of(&strings(&t.names))?, None),
        _ => return None,
    };
    let on = format!("COMMENT ON {word} {}{}", quote_qname(&name), args.as_ref().map(|a| format!("({})", a.join(", "))).unwrap_or_default());
    (!c.comment.is_empty()).then(|| Comment { kind, name, args, on, text: c.comment.clone() })
}

pub(super) fn parse(sql: &str) -> Option<Comment> {
    if !sql.trim_start().get(..7)?.eq_ignore_ascii_case("comment") {
        return None;
    }
    match pg_query::parse(sql, 0).ok()?.protobuf.stmts.first()?.stmt.as_ref()?.node.as_ref()? {
        NodeEnum::CommentStmt(c) => of(c),
        _ => None,
    }
}

/// As compared: a view, a type and a function may be named in more than one way. The arguments do not count.
pub(super) fn key(sql: &str) -> Option<String> {
    parse(sql).map(|c| format!("comment on {} {} {}", c.kind, c.name, literal(&c.text)))
}

type Comments = BTreeMap<(&'static str, QName, Option<Vec<String>>), Comment>;

/// The schema without these comments, and them.
fn apart(s: &Schema) -> (Schema, Comments) {
    let mut s = s.clone();
    let mut out = Comments::new();
    s.opaque.retain(|o| match o.name.as_ref().and_then(|_| parse(&o.sql)) {
        Some(c) => {
            out.insert((c.kind, c.name.clone(), c.args.clone()), c);
            false
        }
        None => true,
    });
    (s, out)
}

type Made = (Vec<Step>, Vec<(String, String)>);

/// The schema without these comments, and the statements that make them.
pub(super) fn last(s: &Schema) -> (Schema, Vec<String>) {
    let (s, comments) = apart(s);
    (s, comments.into_values().map(|c| format!("{} IS {};", c.on, literal(&c.text))).collect())
}

/// An object that is the same but for its comment stays as it is in the database. An owner that the target
/// does not state is not a difference.
fn keep_the_same<'a>(from: &Schema, to: &mut Schema, comments: impl Iterator<Item = &'a Comment>) {
    let domains = (super::alike::domains(from), super::alike::domains(to));
    for c in comments {
        let of = |o: &Opaque| o.kind == c.kind && o.name.as_ref() == Some(&c.name);
        let texts = |s: &Schema, domains: &Domains| -> BTreeSet<String> { s.opaque.iter().filter(|o| of(o)).map(|o| normalize_with(&o.sql, domains)).collect() };
        let (mut old, new) = (texts(from, &domains.0), texts(to, &domains.1));
        let owner = |t: &String| t.contains(" OWNER TO ") && t.starts_with("ALTER ");
        if !new.iter().any(owner) {
            old.retain(|t| !owner(t));
        }
        if !new.is_empty() && old == new {
            to.opaque.retain(|o| !of(o));
            to.opaque.extend(from.opaque.iter().filter(|o| of(o)).cloned());
        }
    }
}

/// The plan between the schemas without these comments, then the ones that change and those of what is created.
pub(super) fn after(from: &Schema, to: &Schema, o: &PlanOptions, migrate: impl Fn(&Schema, &Schema) -> Made) -> Made {
    if o.whole_objects {
        return migrate(from, to);
    }
    let ((from, have), (mut to, want)) = (apart(from), apart(to));
    keep_the_same(&from, &mut to, have.values().chain(want.values()));
    let (mut steps, excluded) = migrate(&from, &to);
    let id = |c: &Comment| ItemKey::new(c.name.clone(), Part::Object { object: c.kind.into() });
    let created = |c: &Comment| steps.iter().any(|s| s.item.as_ref() == Some(&id(c).id()) && s.sql.starts_with("CREATE"));
    // The object is there, or it will be.
    let there = |s: &Schema, c: &Comment| s.opaque.iter().any(|o| o.kind == c.kind && o.name.as_ref() == Some(&c.name));
    let left_out = |c: &Comment| excluded.iter().any(|(i, _)| *i == id(c).id());
    let gone = have.iter().filter(|(k, c)| !want.contains_key(*k) && there(&to, c) && !created(c)).map(|(_, c)| st(format!("{} IS NULL", c.on), &id(c)));
    let new = want.iter().filter(|(k, c)| have.get(*k).is_none_or(|h| h.text != c.text) || created(c)).filter(|(_, c)| created(c) || (there(&from, c) && !left_out(c)));
    let more: Vec<Step> = gone.chain(new.map(|(_, c)| st(format!("{} IS {}", c.on, literal(&c.text)), &id(c)))).collect();
    let at = steps.iter().position(|s| s.phase == Phase::After).unwrap_or(steps.len());
    steps.splice(at..at, more);
    (steps, excluded)
}
