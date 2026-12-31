//! The comments of a trigger, a rule, a policy, statistics and a sequence: part of their object, as compared.
//! Those of a view, a function and a type are in [`super::comments`].

use super::pg::{self, literal, quote_ident, quote_qname};
use super::plan::st;
use super::read::OBJECT_COMMENT;
use super::table_parts::{self, node_of, Made, POLICY, RULE, STATISTICS};
use super::trigger_states::TRIGGER;
use crate::compare::{rename_table_in, ItemKey, Part};
use crate::model::{Opaque, QName, Schema};
use crate::plan::{Phase, Renames, Step};
use pg_query::protobuf::{CommentStmt, ObjectType};
use pg_query::NodeEnum;
use std::collections::BTreeMap;

const SEQUENCE: &str = "sequence";

/// The kind, the relation and the name of what has a comment. Statistics and a sequence have a name of their own:
/// it is in the place of the relation.
type Which = (&'static str, QName, String);

/// What the statement is about and what it says; `None` for any other, and for one that takes a comment away.
pub(super) fn of(c: &CommentStmt) -> Option<(Which, String)> {
    let kind = match ObjectType::try_from(c.objtype).ok()? {
        ObjectType::ObjectTrigger => TRIGGER,
        ObjectType::ObjectRule => RULE,
        ObjectType::ObjectPolicy => POLICY,
        ObjectType::ObjectStatisticExt => STATISTICS,
        ObjectType::ObjectSequence => SEQUENCE,
        _ => return None,
    };
    let NodeEnum::List(l) = c.object.as_deref()?.node.as_ref()? else { return None };
    let mut names = pg::strings(&l.items);
    let name = if matches!(kind, STATISTICS | SEQUENCE) { String::new() } else { names.pop()? };
    (!c.comment.is_empty()).then_some(((kind, pg::qname_of(&names)?, name), c.comment.clone()))
}

fn read(sql: &str) -> Option<(Which, String)> {
    if !sql.trim_start().get(..7)?.eq_ignore_ascii_case("comment") {
        return None;
    }
    let NodeEnum::CommentStmt(c) = node_of(sql)? else { return None };
    of(&c)
}

/// As compared, in words that do not say the relation, which may have a new name.
pub(super) fn text(sql: &str) -> Option<String> {
    read(sql).map(|((_, _, name), text)| format!("COMMENT {} IS {}", quote_ident(&name), literal(&text)))
}

/// The name of the rule, of the policy or of the statistics of `table` that has the comment.
pub(super) fn part_name(sql: &str, table: &QName) -> Option<String> {
    match read(sql)?.0 {
        (STATISTICS, q, _) => Some(table_parts::statistics_name(&q, table)),
        (_, _, name) => Some(name),
    }
}

/// What a statement creates, and the relation that it belongs to.
fn created(sql: &str) -> Option<(Which, QName)> {
    let (kind, q, name) = match node_of(sql)? {
        NodeEnum::CreateTrigStmt(t) => (TRIGGER, pg::qname(t.relation.as_ref()?), t.trigname),
        NodeEnum::RuleStmt(r) => (RULE, pg::qname(r.relation.as_ref()?), r.rulename),
        NodeEnum::CreatePolicyStmt(p) => (POLICY, pg::qname(p.table.as_ref()?), p.policy_name),
        NodeEnum::CreateSeqStmt(s) => (SEQUENCE, pg::qname(s.sequence.as_ref()?), String::new()),
        NodeEnum::CreateStatsStmt(s) => {
            let (name, table) = table_parts::statistics_names(&s)?;
            return Some(((STATISTICS, name, String::new()), table));
        }
        _ => return None,
    };
    Some(((kind, q.clone(), name), q))
}

/// The objects of these kinds, each with its relation.
fn objects(s: &Schema) -> BTreeMap<Which, QName> {
    s.opaque.iter().filter(|o| [TRIGGER, RULE, POLICY, STATISTICS, SEQUENCE].contains(&o.kind.as_str())).filter_map(|o| created(&o.sql)).collect()
}

/// Gives the comments that are read to their objects. One of what is not there has no name.
pub(super) fn resolve(s: &mut Schema) {
    if !s.opaque.iter().any(|o| o.kind == OBJECT_COMMENT) {
        return;
    }
    let there = objects(s);
    for o in s.opaque.iter_mut().filter(|o| o.kind == OBJECT_COMMENT) {
        let of = read(&o.sql).and_then(|(which, _)| there.get_key_value(&which));
        (o.kind, o.name) = of.map_or(("other".into(), None), |((kind, ..), q)| (kind.to_string(), Some(q.clone())));
    }
}

/// The schema without these comments, and them.
fn apart(s: &Schema) -> (Schema, BTreeMap<Which, String>) {
    let mut s = s.clone();
    let mut out = BTreeMap::new();
    s.opaque.retain(|o| match o.name.as_ref().and_then(|q| Some((q, read(&o.sql)?))) {
        // The relation may have a new name.
        Some((q, ((kind, own, name), text))) => {
            out.insert((kind, if kind == STATISTICS { own } else { q.clone() }, name), text);
            false
        }
        None => true,
    });
    (s, out)
}

fn statement((kind, q, name): &Which, text: Option<&String>) -> String {
    let on = if name.is_empty() { quote_qname(q) } else { format!("{} ON {}", quote_ident(name), quote_qname(q)) };
    format!("COMMENT ON {} {on} IS {}", kind.to_uppercase(), text.map_or("NULL".into(), |t| literal(t)))
}

/// The schema without these comments, and the statements that make them.
pub(super) fn last(s: &Schema) -> (Schema, Vec<String>) {
    let (s, comments) = apart(s);
    let made = comments.iter().map(|(which, text)| format!("{};", statement(which, Some(text)))).collect();
    (s, made)
}

/// The plan between the schemas without these comments, then the ones that change and those of what is created.
pub(super) fn after(from: &Schema, to: &Schema, renames: &Renames, migrate: impl Fn(&Schema, &Schema) -> Made) -> Made {
    let mut cur = from.clone();
    renames.tables.iter().for_each(|(old, new)| rename_table_in(&mut cur, old, new));
    let ((from, _), (cur, have), (to, want)) = (apart(from), apart(&cur), apart(to));
    let (mut steps, excluded) = migrate(&from, &to);
    if have.is_empty() && want.is_empty() {
        return (steps, excluded);
    }
    let made: BTreeMap<Which, Option<String>> = steps.iter().filter(|s| s.sql.starts_with("CREATE")).filter_map(|s| Some((created(&s.sql)?.0, s.item.clone()))).collect();
    let before = objects(&cur);
    let mut last = vec![];
    for (which, q) in objects(&to) {
        let now = if made.contains_key(&which) { None } else if before.contains_key(&which) { have.get(&which) } else { continue };
        let then = want.get(&which);
        if now == then {
            continue;
        }
        let part = match which.0 {
            TRIGGER | SEQUENCE => Part::Object { object: which.0.into() },
            STATISTICS => Part::TablePart { object: STATISTICS.into(), name: table_parts::statistics_name(&which.1, &q) },
            kind => Part::TablePart { object: kind.into(), name: which.2.clone() },
        };
        let step = st(statement(&which, then), &ItemKey::new(q, part));
        last.push(Step { item: made.get(&which).cloned().flatten().or(step.item.clone()), ..step });
    }
    let at = steps.iter().position(|s| s.phase == Phase::After).unwrap_or(steps.len());
    steps.splice(at..at, last);
    (steps, excluded)
}

/// Whether the statement is one of these comments.
pub(super) fn is_one(o: &Opaque) -> bool {
    read(&o.sql).is_some()
}
