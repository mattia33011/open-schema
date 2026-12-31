//! The comments of a trigger, a rule, a policy, statistics, a sequence, an index and a constraint: part of their
//! object, as compared. For the last two it is a field, or a statement next to a table that is kept as text.
//! Those of a view, a function and a type are in [`super::comments`].

use super::pg::{self, literal, quote_ident, quote_qname};
use super::plan::st;
use super::read::OBJECT_COMMENT;
use super::table_parts::{self, node_of, Made, POLICY, RULE, STATISTICS};
use super::trigger_states::TRIGGER;
use super::postgres::Postgres;
use crate::compare::{primary_key, rename_table_in, ItemKey, Part};
use crate::model::{Opaque, QName, Schema, Table};
use crate::plan::{Phase, Renames, Step};
use pg_query::protobuf::{CommentStmt, ObjectType};
use pg_query::{Node, NodeEnum};
use std::collections::{BTreeMap, BTreeSet};

const SEQUENCE: &str = "sequence";
const INDEX: &str = "index";
const CONSTRAINT: &str = "constraint";
const TABLE_PART: &str = "table-part";

/// The kind, the relation and the name of what has a comment. Statistics, a sequence and an index have a name of
/// their own: it is in the place of the relation.
type Which = (&'static str, QName, String);

/// What the statement is about and what it says; `None` for any other, and for one that takes a comment away.
pub(super) fn of(c: &CommentStmt) -> Option<(Which, String)> {
    let kind = match ObjectType::try_from(c.objtype).ok()? {
        ObjectType::ObjectTrigger => TRIGGER,
        ObjectType::ObjectRule => RULE,
        ObjectType::ObjectPolicy => POLICY,
        ObjectType::ObjectStatisticExt => STATISTICS,
        ObjectType::ObjectSequence => SEQUENCE,
        ObjectType::ObjectIndex => INDEX,
        ObjectType::ObjectTabconstraint => CONSTRAINT,
        _ => return None,
    };
    let NodeEnum::List(l) = c.object.as_deref()?.node.as_ref()? else { return None };
    let mut names = pg::strings(&l.items);
    let name = if matches!(kind, STATISTICS | SEQUENCE | INDEX) { String::new() } else { names.pop()? };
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

/// As compared next to a table that is kept as text, or to a sequence.
pub(super) fn key(sql: &str) -> Option<String> {
    read(sql).map(|(which, text)| statement(&which, Some(&text)))
}

/// The name of the rule, of the policy or of the statistics of `table` that has the comment.
pub(super) fn part_name(sql: &str, table: &QName) -> Option<String> {
    match read(sql)?.0 {
        (STATISTICS, q, _) => Some(table_parts::statistics_name(&q, table)),
        (_, _, name) => Some(name),
    }
}

/// What a statement creates, each with the relation that it belongs to.
fn created(sql: &str) -> Vec<(Which, QName)> {
    let one = |kind, q: QName, name: String| vec![((kind, q.clone(), name), q)];
    let made = || {
        Some(match node_of(sql)? {
            NodeEnum::CreateTrigStmt(t) => one(TRIGGER, pg::qname(t.relation.as_ref()?), t.trigname),
            NodeEnum::RuleStmt(r) => one(RULE, pg::qname(r.relation.as_ref()?), r.rulename),
            NodeEnum::CreatePolicyStmt(p) => one(POLICY, pg::qname(p.table.as_ref()?), p.policy_name),
            NodeEnum::CreateSeqStmt(s) => one(SEQUENCE, pg::qname(s.sequence.as_ref()?), String::new()),
            NodeEnum::CreateStatsStmt(s) => {
                let (name, table) = table_parts::statistics_names(&s)?;
                vec![((STATISTICS, name, String::new()), table)]
            }
            NodeEnum::IndexStmt(i) => {
                let table = pg::qname(i.relation.as_ref()?);
                vec![((INDEX, QName::new(&table.schema, &i.idxname), String::new()), table)]
            }
            NodeEnum::CreateStmt(c) => {
                let table = pg::qname(c.relation.as_ref()?);
                let mut inner = vec![];
                for n in c.table_elts.iter().chain(&c.constraints) {
                    match &n.node {
                        Some(NodeEnum::ColumnDef(d)) => inner.extend(d.constraints.iter().filter_map(constraint_name)),
                        _ => inner.extend(constraint_name(n)),
                    }
                }
                inner.into_iter().map(|n| ((CONSTRAINT, table.clone(), n), table.clone())).collect()
            }
            NodeEnum::AlterTableStmt(a) => {
                let table = pg::qname(a.relation.as_ref()?);
                let added = |n: &Node| match &n.node {
                    Some(NodeEnum::AlterTableCmd(c)) => constraint_name(c.def.as_deref()?),
                    _ => None,
                };
                a.cmds.iter().filter_map(added).map(|n| ((CONSTRAINT, table.clone(), n), table.clone())).collect()
            }
            _ => return None,
        })
    };
    made().unwrap_or_default()
}

fn constraint_name(n: &Node) -> Option<String> {
    match &n.node {
        Some(NodeEnum::Constraint(c)) if !c.conname.is_empty() => Some(c.conname.clone()),
        _ => None,
    }
}

/// The comments of the constraints and of the indexes of a table.
fn fields(t: &mut Table) -> impl Iterator<Item = (Which, &mut Option<String>)> {
    let (q, r) = (t.name.clone(), t.name.clone());
    let constraints = t.constraints.iter_mut().map(|c| (&c.name, &mut c.comment)).chain(t.foreign_keys.iter_mut().map(|f| (&f.name, &mut f.comment)));
    constraints.map(move |(n, c)| ((CONSTRAINT, q.clone(), n.clone()), c)).chain(t.indexes.iter_mut().map(move |i| ((INDEX, QName::new(&r.schema, &i.name), String::new()), &mut i.comment)))
}

/// The objects of these kinds, each with its relation.
fn objects(s: &mut Schema) -> BTreeMap<Which, QName> {
    let kinds = [TRIGGER, RULE, POLICY, STATISTICS, SEQUENCE, "table", TABLE_PART];
    let mut out: BTreeMap<Which, QName> = s.opaque.iter().filter(|o| kinds.contains(&o.kind.as_str())).flat_map(|o| created(&o.sql)).collect();
    for t in s.tables.values_mut() {
        let q = t.name.clone();
        out.extend(fields(t).map(|(which, _)| (which, q.clone())));
    }
    out
}

/// Gives the comments that are read to their objects. One of what is not there has no name.
pub(super) fn resolve(s: &mut Schema) {
    if !s.opaque.iter().any(|o| o.kind == OBJECT_COMMENT) {
        return;
    }
    let there = objects(s);
    let Schema { tables, opaque, .. } = s;
    opaque.retain_mut(|o| {
        if o.kind != OBJECT_COMMENT {
            return true;
        }
        let of = read(&o.sql).and_then(|(which, text)| Some((there.get(&which)?.clone(), which, text)));
        let Some((q, which, text)) = of else {
            (o.kind, o.name) = ("other".into(), None);
            return true;
        };
        // An annotation above it has no other place: the statement stays, without a name.
        if let Some(t) = tables.get_mut(&q).filter(|_| matches!(which.0, INDEX | CONSTRAINT)) {
            if let (true, Some((_, comment))) = (o.annotations.is_empty(), fields(t).find(|(w, _)| *w == which)) {
                *comment = Some(text);
                return false;
            }
            (o.kind, o.name) = ("other".into(), None);
            return true;
        }
        (o.kind, o.name) = (if matches!(which.0, INDEX | CONSTRAINT) { TABLE_PART } else { which.0 }.into(), Some(q));
        true
    });
}

/// The schema without these comments, and them.
fn apart(s: &Schema) -> (Schema, BTreeMap<Which, String>) {
    let mut s = s.clone();
    let mut out = BTreeMap::new();
    s.opaque.retain(|o| match o.name.as_ref().and_then(|q| Some((q, read(&o.sql)?))) {
        // The relation may have a new name.
        Some((q, ((kind, own, name), text))) => {
            out.insert((kind, if matches!(kind, STATISTICS | INDEX) { own } else { q.clone() }, name), text);
            false
        }
        None => true,
    });
    for t in s.tables.values_mut() {
        out.extend(fields(t).filter_map(|(which, comment)| Some((which, comment.take()?))));
    }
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

/// A table kept as text that is the same but for these comments stays as the database writes it.
fn keep_the_same<'a>(cur: &Schema, to: &mut Schema, said: impl Iterator<Item = &'a Which>) {
    let domains = (super::alike::domains(cur), super::alike::domains(to));
    let its = |o: &Opaque, q: &QName| matches!(o.kind.as_str(), "table" | TABLE_PART) && o.name.as_ref() == Some(q);
    let tables = objects(&mut to.clone());
    let tables: BTreeSet<&QName> = said.filter(|(kind, ..)| matches!(*kind, INDEX | CONSTRAINT)).filter_map(|which| tables.get(which)).collect();
    for q in tables {
        // An owner that the target does not state is not a difference.
        let owned = to.opaque.iter().any(|o| its(o, q) && super::same::role_of(o).is_some());
        let text = |s: &Schema, domains: &super::language::Domains| {
            let stmts: Vec<&Opaque> = s.opaque.iter().filter(|o| its(o, q) && (owned || super::same::role_of(o).is_none())).collect();
            super::text_table::key(&stmts, &|q| primary_key(&Postgres, s, q), domains)
        };
        if text(cur, &domains.0).is_some_and(|t| Some(t) == text(to, &domains.1)) {
            to.opaque.retain(|o| !its(o, q));
            to.opaque.extend(cur.opaque.iter().filter(|o| its(o, q)).cloned());
        }
    }
}

/// The plan between the schemas without these comments, then the ones that change and those of what is created.
pub(super) fn after(from: &Schema, to: &Schema, renames: &Renames, migrate: impl Fn(&Schema, &Schema) -> Made) -> Made {
    let mut cur = from.clone();
    renames.tables.iter().for_each(|(old, new)| rename_table_in(&mut cur, old, new));
    let ((from, _), (mut cur, have), (to, want)) = (apart(from), apart(&cur), apart(to));
    let mut to = to;
    keep_the_same(&cur, &mut to, have.keys().chain(want.keys()));
    let (mut steps, excluded) = migrate(&from, &to);
    if have.is_empty() && want.is_empty() {
        return (steps, excluded);
    }
    let made: BTreeMap<Which, usize> = steps.iter().enumerate().flat_map(|(at, s)| created(&s.sql).into_iter().map(move |(which, _)| (which, at))).collect();
    let before = objects(&mut cur);
    let mut last = vec![];
    // An index made out of the transaction gets its comment there.
    let mut outside: Vec<(usize, Step)> = vec![];
    for (which, q) in objects(&mut to.clone()) {
        let by = made.get(&which).copied();
        let now = if by.is_some() { None } else if before.contains_key(&which) { have.get(&which) } else { continue };
        let then = want.get(&which);
        if now == then {
            continue;
        }
        let part = part_in(&to, &which, &q);
        let step = st(statement(&which, then), &ItemKey::new(q, part));
        match by {
            Some(at) if steps[at].phase == Phase::After => outside.push((at, Step { item: steps[at].item.clone(), phase: Phase::After, ..step })),
            Some(at) => last.push(Step { item: steps[at].item.clone().or(step.item.clone()), ..step }),
            None => last.push(step),
        }
    }
    outside.sort_by_key(|(at, _)| *at);
    outside.into_iter().rev().for_each(|(at, step)| steps.insert(at + 1, step));
    let at = steps.iter().position(|s| s.phase == Phase::After).unwrap_or(steps.len());
    steps.splice(at..at, last);
    (steps, excluded)
}

/// The part of the comparison that has the comment.
fn part_in(s: &Schema, (kind, own, name): &Which, q: &QName) -> Part {
    match *kind {
        TRIGGER | SEQUENCE => Part::Object { object: kind.to_string() },
        STATISTICS => Part::TablePart { object: STATISTICS.into(), name: table_parts::statistics_name(own, q) },
        INDEX | CONSTRAINT => match s.tables.get(q) {
            None => Part::Object { object: "table".into() },
            Some(_) if *kind == INDEX => Part::Index { name: own.name.clone() },
            Some(t) if t.foreign_keys.iter().any(|f| f.name == *name) => Part::ForeignKey { name: name.clone() },
            Some(_) => Part::Constraint { name: name.clone() },
        },
        _ => Part::TablePart { object: kind.to_string(), name: name.clone() },
    }
}

/// Whether the statement is one of these comments.
pub(super) fn is_one(o: &Opaque) -> bool {
    read(&o.sql).is_some()
}
