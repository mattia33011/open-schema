//! Whether the triggers and the rules of a table are enabled: `ALTER TABLE … DISABLE TRIGGER`. It is a part of
//! the trigger, or of the rule, as compared. A plan sets it last, since one created again is enabled.

use super::pg::{self, quote_ident, quote_qname};
use super::table_parts::{destructive, node_of, Made, RULE};
use crate::compare::{rename_table_in, ItemKey, Part};
use crate::model::{Opaque, QName, Schema};
use crate::plan::{Phase, Renames, Step};
use pg_query::protobuf::{AlterTableStmt, AlterTableType, ObjectType};
use pg_query::{Node, NodeEnum};
use std::collections::BTreeMap;

pub(super) const TRIGGER: &str = "trigger";
/// What PostgreSQL gives when nothing is said.
const ENABLED: &str = "ENABLE";

/// The kind, the table and the name of a trigger or of a rule.
type Which = (&'static str, QName, String);

/// What an `ALTER TABLE` says of one trigger, or of one rule: its kind, its name and the words.
fn state(a: &AlterTableStmt) -> Option<(&'static str, &str, &'static str)> {
    use AlterTableType::*;
    let [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] = a.cmds.as_slice() else { return None };
    let (kind, words) = match AlterTableType::try_from(c.subtype).ok()? {
        AtEnableTrig => (TRIGGER, ENABLED),
        AtEnableAlwaysTrig => (TRIGGER, "ENABLE ALWAYS"),
        AtEnableReplicaTrig => (TRIGGER, "ENABLE REPLICA"),
        AtDisableTrig => (TRIGGER, "DISABLE"),
        AtEnableRule => (RULE, ENABLED),
        AtEnableAlwaysRule => (RULE, "ENABLE ALWAYS"),
        AtEnableReplicaRule => (RULE, "ENABLE REPLICA"),
        AtDisableRule => (RULE, "DISABLE"),
        _ => return None,
    };
    (a.objtype == ObjectType::ObjectTable as i32).then_some((kind, c.name.as_str(), words))
}

/// The kind and the table of such a statement.
pub(super) fn kind_of(a: &AlterTableStmt) -> Option<(&'static str, Option<QName>)> {
    state(a).map(|(kind, ..)| (kind, a.relation.as_ref().map(pg::qname)))
}

fn read(sql: &str) -> Option<(&'static str, String, &'static str)> {
    // Most of the triggers and of the rules are not one: they are not parsed again for this.
    if !sql.trim_start().get(..5).is_some_and(|w| w.eq_ignore_ascii_case("alter")) {
        return None;
    }
    let NodeEnum::AlterTableStmt(a) = node_of(sql)? else { return None };
    state(&a).map(|(kind, name, words)| (kind, name.to_string(), words))
}

/// The rule that the statement enables or disables.
pub(super) fn rule(sql: &str) -> Option<String> {
    read(sql).filter(|(kind, ..)| *kind == RULE).map(|(_, name, _)| name)
}

/// As compared: nothing, for one that is enabled as any other.
pub(super) fn key(sql: &str) -> Option<String> {
    read(sql).map(|(_, name, words)| if words == ENABLED { String::new() } else { format!("{words} {}", quote_ident(&name)) })
}

/// What a statement creates, when it is a trigger or a rule.
fn created(sql: &str) -> Option<Which> {
    match node_of(sql)? {
        NodeEnum::CreateTrigStmt(t) => Some((TRIGGER, pg::qname(t.relation.as_ref()?), t.trigname)),
        NodeEnum::RuleStmt(r) => Some((RULE, pg::qname(r.relation.as_ref()?), r.rulename)),
        _ => None,
    }
}

/// The schema without these statements, and what they say of each trigger and rule that is there.
fn apart(s: &Schema) -> (Schema, BTreeMap<Which, &'static str>) {
    let mut s = s.clone();
    let its = |o: &Opaque| matches!(o.kind.as_str(), TRIGGER | RULE);
    let (said, rest): (Vec<Opaque>, Vec<Opaque>) = std::mem::take(&mut s.opaque).into_iter().partition(|o| its(o) && read(&o.sql).is_some());
    let mut states: BTreeMap<Which, &'static str> = rest.iter().filter(|o| its(o)).filter_map(|o| Some((created(&o.sql)?, ENABLED))).collect();
    for o in said {
        if let (Some((kind, name, words)), Some(q)) = (read(&o.sql), o.name)
            && let Some(state) = states.get_mut(&(kind, q, name))
        {
            *state = words;
        }
    }
    s.opaque = rest;
    (s, states)
}

/// The plan between the schemas without these statements, and then the ones that are needed.
pub(super) fn after(from: &Schema, to: &Schema, renames: &Renames, migrate: impl Fn(&Schema, &Schema) -> Made) -> Made {
    let mut cur = from.clone();
    renames.tables.iter().for_each(|(old, new)| rename_table_in(&mut cur, old, new));
    let ((from, _), (_, have), (to, want)) = (apart(from), apart(&cur), apart(to));
    let (mut steps, excluded) = migrate(&from, &to);
    if have.values().chain(want.values()).all(|w| *w == ENABLED) {
        return (steps, excluded);
    }
    let made: BTreeMap<Which, Option<String>> = steps.iter().filter(|s| s.sql.starts_with("CREATE")).filter_map(|s| Some((created(&s.sql)?, s.item.clone()))).collect();
    let runs = |words: &str| matches!(words, ENABLED | "ENABLE ALWAYS");
    let mut last = vec![];
    for (which @ (kind, q, name), words) in &want {
        let before = have.get(which);
        let now = if made.contains_key(which) { ENABLED } else if let Some(b) = before { b } else { continue };
        if now == *words {
            continue;
        }
        let part = if *kind == TRIGGER { Part::Object { object: TRIGGER.into() } } else { Part::TablePart { object: RULE.into(), name: name.clone() } };
        let sql = format!("ALTER TABLE {} {words} {} {}", quote_qname(q), kind.to_uppercase(), quote_ident(name));
        let why = if *kind == TRIGGER {
            crate::lang::pick("Il trigger non scatta più: ciò che controlla o scrive non avviene", "The trigger no longer runs: what it checks or writes does not happen")
        } else {
            crate::lang::pick("La regola non vale più: le istruzioni sulla tabella fanno altro", "The rule no longer counts: the statements on the table do something else")
        };
        let stops = before.is_some_and(|b| runs(b)) && !runs(words);
        let step = destructive(sql, &ItemKey::new(q.clone(), part), why);
        let step = if stops { step } else { Step { destructive: false, note: None, ..step } };
        last.push(Step { item: made.get(which).cloned().flatten().or(step.item.clone()), ..step });
    }
    let at = steps.iter().position(|s| s.phase == Phase::After).unwrap_or(steps.len());
    steps.splice(at..at, last);
    (steps, excluded)
}
