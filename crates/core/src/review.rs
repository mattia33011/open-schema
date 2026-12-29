//! AI mark and review (SPEC §7.4): the Accepted state, `@ai` marks on the smallest changed object,
//! the list of Changes to review, and Accept / Reject.
//!
//! The Accepted state is what the user endorsed: the Project as last edited in the app, minus the
//! changes still to review. Every change made outside the UI carries a mark (`-- @ai <from> <at>` in
//! the Schema SQL, `ai: { from, at }` in Diagrams) on the smallest object it touched; deletions
//! carry nothing and are found by comparing with the Accepted state.

use crate::compare::group_kind;
use crate::model::*;
use crate::ops::{ModelOp, State, apply_model_op};
use crate::project::Diagram;
use crate::project::diagram::{Area, Entity, Note};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Who changed an object outside the UI, and when (`at` is ISO-8601 UTC).
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMark {
    pub from: String,
    pub at: String,
}

pub const EXTERNAL: &str = "esterna";

impl AiMark {
    /// A mark made now. `from` is `esterna` or `mcp:<agent>`.
    pub fn now(from: &str) -> Self {
        Self {
            from: from.to_string(),
            at: iso_utc(std::time::SystemTime::now()),
        }
    }
}

/// `mcp:<name>` from a client's self-declared name: a label, never an identity (SPEC §7.1).
pub fn agent_origin(client: &str) -> String {
    let name: String = client
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let name = name.trim_matches('-');
    format!("mcp:{}", if name.is_empty() { "agente" } else { name })
}

/// `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso_utc(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// One object that can carry a mark.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Target {
    Table {
        table: QName,
    },
    Object {
        object: String,
        name: QName,
    },
    Diagram {
        path: String,
    },
    Column {
        table: QName,
        name: String,
    },
    Constraint {
        table: QName,
        name: String,
    },
    ForeignKey {
        table: QName,
        name: String,
    },
    Index {
        table: QName,
        name: String,
    },
    Entity {
        path: String,
        table: String,
    },
    Area {
        path: String,
        name: String,
    },
    Note {
        path: String,
        text: String,
        x: i32,
        y: i32,
    },
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Added,
    Modified,
    Removed,
}

/// A Change to review. `before`/`after` are the object's text in the Accepted state and now.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewItem {
    pub target: Target,
    pub change: Change,
    /// Origin and time of the mark (none for deletions).
    pub mark: Option<AiMark>,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ReviewOp {
    /// Keep the changes: marks go, the Accepted state takes them.
    Accept { targets: Vec<Target> },
    /// Undo the changes: the objects go back to the Accepted state.
    Reject { targets: Vec<Target> },
}

impl Target {
    fn parent(&self) -> Option<Target> {
        match self {
            Target::Column { table, .. }
            | Target::Constraint { table, .. }
            | Target::ForeignKey { table, .. }
            | Target::Index { table, .. } => Some(Target::Table {
                table: table.clone(),
            }),
            Target::Entity { path, .. } | Target::Area { path, .. } | Target::Note { path, .. } => {
                Some(Target::Diagram { path: path.clone() })
            }
            _ => None,
        }
    }

    fn with_table(&self, q: &QName) -> Target {
        let mut t = self.clone();
        match &mut t {
            Target::Table { table }
            | Target::Column { table, .. }
            | Target::Constraint { table, .. }
            | Target::ForeignKey { table, .. }
            | Target::Index { table, .. } => *table = q.clone(),
            _ => {}
        }
        t
    }

    fn table(&self) -> Option<&QName> {
        match self {
            Target::Table { table }
            | Target::Column { table, .. }
            | Target::Constraint { table, .. }
            | Target::ForeignKey { table, .. }
            | Target::Index { table, .. } => Some(table),
            _ => None,
        }
    }
}

/// An object's value, as compared and copied between states. Tables and Diagrams are shells: their
/// own properties only (their parts are separate objects).
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Table(Table),
    Column(Column),
    Constraint(Constraint),
    Fk(ForeignKey),
    Index(Index),
    /// Every statement of an object kept as text: overloads, triggers of one table, comments…
    Object(Vec<Opaque>),
    Diagram(Diagram),
    Entity(Entity),
    Area(Area),
    Note(Note),
}

fn ann_mark(v: &[Annotation]) -> Option<AiMark> {
    v.iter().find(|a| a.key() == Some("ai")).map(|a| {
        let mut it = a.value().split_whitespace();
        AiMark {
            from: it.next().unwrap_or(EXTERNAL).to_string(),
            at: it.next().unwrap_or("").to_string(),
        }
    })
}

fn set_ann(v: &mut Vec<Annotation>, m: Option<&AiMark>) {
    v.retain(|a| a.key() != Some("ai"));
    if let Some(m) = m {
        v.insert(0, Annotation::new(format!("@ai {} {}", m.from, m.at)));
    }
}

fn priors(v: &[Annotation]) -> Vec<String> {
    v.iter()
        .filter(|a| a.key() == Some("prior"))
        .map(|a| a.value().to_string())
        .collect()
}

fn table_shell(t: &Table) -> Table {
    Table::new(t.name.clone()).with_props(t)
}

trait Props {
    fn with_props(self, from: &Self) -> Self;
}

impl Props for Table {
    fn with_props(mut self, from: &Table) -> Table {
        self.comment = from.comment.clone();
        self.owner = from.owner.clone();
        self.native_options = from.native_options.clone();
        self.annotations = from.annotations.clone();
        self
    }
}

impl Props for Diagram {
    fn with_props(mut self, from: &Diagram) -> Diagram {
        self.name = from.name.clone();
        self.show = from.show;
        self.other = from.other.clone();
        self.ai = from.ai.clone();
        self
    }
}

fn diagram_shell(d: &Diagram) -> Diagram {
    Diagram::new("").with_props(d)
}

impl Node {
    fn mark(&self) -> Option<AiMark> {
        match self {
            Node::Table(t) => ann_mark(&t.annotations),
            Node::Column(c) => ann_mark(&c.annotations),
            Node::Constraint(c) => ann_mark(&c.annotations),
            Node::Fk(f) => ann_mark(&f.annotations),
            Node::Index(i) => ann_mark(&i.annotations),
            Node::Object(v) => v.iter().find_map(|o| ann_mark(&o.annotations)),
            Node::Diagram(d) => d.ai.clone(),
            Node::Entity(e) => e.ai.clone(),
            Node::Area(a) => a.ai.clone(),
            Node::Note(n) => n.ai.clone(),
        }
    }

    fn set_mark(&mut self, m: Option<&AiMark>) {
        match self {
            Node::Table(t) => set_ann(&mut t.annotations, m),
            Node::Column(c) => set_ann(&mut c.annotations, m),
            Node::Constraint(c) => set_ann(&mut c.annotations, m),
            Node::Fk(f) => set_ann(&mut f.annotations, m),
            Node::Index(i) => set_ann(&mut i.annotations, m),
            Node::Object(v) => v.iter_mut().enumerate().for_each(|(i, o)| set_ann(&mut o.annotations, m.filter(|_| i == 0))),
            Node::Diagram(d) => d.ai = m.cloned(),
            Node::Entity(e) => e.ai = m.cloned(),
            Node::Area(a) => a.ai = m.cloned(),
            Node::Note(n) => n.ai = m.cloned(),
        }
    }

    fn unmarked(mut self) -> Node {
        self.set_mark(None);
        self
    }

    /// The value as compared: no mark, and nothing that does not change the meaning.
    fn norm(&self) -> Node {
        let mut n = self.clone().unmarked();
        match &mut n {
            Node::Object(v) => {
                v.iter_mut().for_each(|o| o.source = None);
                v.sort_by(|a, b| a.sql.cmp(&b.sql));
            }
            Node::Area(a) => a.tables.sort(),
            _ => {}
        }
        n
    }

    fn priors(&self) -> Vec<String> {
        match self {
            // Tables are resolved by their annotations directly (see `resolve`).
            Node::Column(c) => priors(&c.annotations),
            _ => vec![],
        }
    }
}

fn same(a: Option<&Node>, b: Option<&Node>) -> bool {
    a.map(Node::norm) == b.map(Node::norm)
}

/// Which parents to look at: `None` = all.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub tables: Option<BTreeSet<QName>>,
    pub diagrams: Option<BTreeSet<String>>,
    pub objects: bool,
}

impl Scope {
    pub fn all() -> Self {
        Scope {
            tables: None,
            diagrams: None,
            objects: true,
        }
    }
}

fn keys(s: &State, scope: &Scope) -> BTreeSet<Target> {
    let mut out = BTreeSet::new();
    for (q, t) in s
        .tables
        .iter()
        .filter(|(q, _)| scope.tables.as_ref().is_none_or(|v| v.contains(*q)))
    {
        out.insert(Target::Table { table: q.clone() });
        let named = |name: &str| (q.clone(), name.to_string());
        out.extend(
            t.columns
                .iter()
                .map(|c| named(&c.name))
                .map(|(table, name)| Target::Column { table, name }),
        );
        out.extend(
            t.constraints
                .iter()
                .map(|c| named(&c.name))
                .map(|(table, name)| Target::Constraint { table, name }),
        );
        out.extend(
            t.foreign_keys
                .iter()
                .map(|c| named(&c.name))
                .map(|(table, name)| Target::ForeignKey { table, name }),
        );
        out.extend(
            t.indexes
                .iter()
                .map(|c| named(&c.name))
                .map(|(table, name)| Target::Index { table, name }),
        );
    }
    if scope.objects {
        out.extend(
            s.opaque
                .iter()
                .filter_map(|o| {
                    o.name.clone().map(|name| Target::Object {
                        object: group_kind(&o.kind).to_string(),
                        name,
                    })
                }),
        );
    }
    for (path, d) in s
        .diagrams
        .iter()
        .filter(|(p, _)| scope.diagrams.as_ref().is_none_or(|v| v.contains(*p)))
    {
        out.insert(Target::Diagram { path: path.clone() });
        out.extend(d.entities.iter().map(|e| Target::Entity {
            path: path.clone(),
            table: e.table.clone(),
        }));
        out.extend(d.areas.iter().map(|a| Target::Area {
            path: path.clone(),
            name: a.name.clone(),
        }));
        out.extend(d.notes.iter().map(|n| Target::Note {
            path: path.clone(),
            text: n.text.clone(),
            x: n.x,
            y: n.y,
        }));
    }
    out
}

fn is_of(o: &Opaque, kind: &str, name: &QName) -> bool {
    group_kind(&o.kind) == kind && o.name.as_ref() == Some(name)
}

fn get(s: &State, t: &Target) -> Option<Node> {
    let tab = |q: &QName| s.tables.get(q);
    let dia = |p: &str| s.diagrams.get(p);
    match t {
        Target::Table { table } => tab(table).map(|t| Node::Table(table_shell(t))),
        Target::Column { table, name } => tab(table)?
            .columns
            .iter()
            .find(|c| c.name == *name)
            .cloned()
            .map(Node::Column),
        Target::Constraint { table, name } => tab(table)?
            .constraints
            .iter()
            .find(|c| c.name == *name)
            .cloned()
            .map(Node::Constraint),
        Target::ForeignKey { table, name } => tab(table)?
            .foreign_keys
            .iter()
            .find(|c| c.name == *name)
            .cloned()
            .map(Node::Fk),
        Target::Index { table, name } => tab(table)?
            .indexes
            .iter()
            .find(|c| c.name == *name)
            .cloned()
            .map(Node::Index),
        Target::Object { object, name } => {
            let v: Vec<Opaque> = s.opaque.iter().filter(|o| is_of(o, object, name)).cloned().collect();
            (!v.is_empty()).then_some(Node::Object(v))
        }
        Target::Diagram { path } => dia(path).map(|d| Node::Diagram(diagram_shell(d))),
        Target::Entity { path, table } => dia(path)?
            .entities
            .iter()
            .find(|e| e.table == *table)
            .cloned()
            .map(Node::Entity),
        Target::Area { path, name } => dia(path)?
            .areas
            .iter()
            .find(|a| a.name == *name)
            .cloned()
            .map(Node::Area),
        Target::Note { path, text, x, y } => dia(path)?
            .notes
            .iter()
            .find(|n| n.text == *text && n.x == *x && n.y == *y)
            .cloned()
            .map(Node::Note),
    }
}

/// The whole object (a table or diagram with all its parts), marks removed when `strip`.
fn whole(s: &State, t: &Target, strip: bool) -> Option<Node> {
    let n = match t {
        Target::Table { table } => {
            let mut t = s.tables.get(table)?.clone();
            if strip {
                set_ann(&mut t.annotations, None);
                t.columns
                    .iter_mut()
                    .for_each(|c| set_ann(&mut c.annotations, None));
                t.constraints
                    .iter_mut()
                    .for_each(|c| set_ann(&mut c.annotations, None));
                t.foreign_keys
                    .iter_mut()
                    .for_each(|c| set_ann(&mut c.annotations, None));
                t.indexes
                    .iter_mut()
                    .for_each(|c| set_ann(&mut c.annotations, None));
            }
            Node::Table(t)
        }
        Target::Diagram { path } => {
            let mut d = s.diagrams.get(path)?.clone();
            if strip {
                d.ai = None;
                d.entities.iter_mut().for_each(|e| e.ai = None);
                d.areas.iter_mut().for_each(|e| e.ai = None);
                d.notes.iter_mut().for_each(|e| e.ai = None);
            }
            Node::Diagram(d)
        }
        _ => get(s, t)?,
    };
    Some(if strip { n.unmarked() } else { n })
}

/// Position of a part within its list, to put it back where it was.
fn position(s: &State, t: &Target) -> Option<usize> {
    let tab = s.tables.get(t.table()?)?;
    match t {
        Target::Column { name, .. } => tab.columns.iter().position(|c| c.name == *name),
        Target::Constraint { name, .. } => tab.constraints.iter().position(|c| c.name == *name),
        Target::ForeignKey { name, .. } => tab.foreign_keys.iter().position(|c| c.name == *name),
        Target::Index { name, .. } => tab.indexes.iter().position(|c| c.name == *name),
        _ => None,
    }
}

fn upsert<T>(v: &mut Vec<T>, found: Option<usize>, value: T, pos: Option<usize>) {
    match found {
        Some(i) => v[i] = value,
        None => {
            let at = pos.unwrap_or(v.len()).min(v.len());
            v.insert(at, value);
        }
    }
}

/// Sets (or removes, with `None`) one object. A table or diagram that exists keeps its parts and
/// takes the properties of `value`; one that does not is inserted whole. Parts of a missing parent
/// are skipped.
fn put(s: &mut State, t: &Target, value: Option<Node>, pos: Option<usize>) -> Result<(), String> {
    match (t, value) {
        (Target::Table { table }, None) => {
            if s.tables.contains_key(table) {
                apply_model_op(
                    s,
                    ModelOp::DropTable {
                        table: table.clone(),
                    },
                )?;
            }
        }
        (Target::Table { table }, Some(Node::Table(v))) => match s.tables.get_mut(table) {
            Some(cur) => *cur = cur.clone().with_props(&v),
            None => {
                s.tables.insert(table.clone(), v);
            }
        },
        (Target::Column { table, name }, None) => {
            if s.tables
                .get(table)
                .is_some_and(|t| t.columns.iter().any(|c| c.name == *name))
            {
                apply_model_op(
                    s,
                    ModelOp::DropColumn {
                        table: table.clone(),
                        column: name.clone(),
                    },
                )?;
            }
        }
        (Target::Object { object, name }, None) => s
            .opaque
            .retain(|o| !is_of(o, object, name)),
        (Target::Object { object, name }, Some(Node::Object(v))) => {
            let at = s.opaque.iter().position(|o| is_of(o, object, name)).unwrap_or(s.opaque.len());
            s.opaque.retain(|o| !is_of(o, object, name));
            s.opaque.splice(at..at, v);
        }
        (Target::Diagram { path }, None) => {
            s.diagrams.remove(path);
        }
        (Target::Diagram { path }, Some(Node::Diagram(v))) => match s.diagrams.get_mut(path) {
            Some(cur) => *cur = cur.clone().with_props(&v),
            None => {
                s.diagrams.insert(path.clone(), v);
            }
        },
        (t, v) => {
            if let Some(q) = t.table() {
                let Some(tab) = s.tables.get_mut(q) else {
                    return Ok(());
                };
                match (t, v) {
                    (Target::Column { name, .. }, Some(Node::Column(c))) => {
                        let f = tab.columns.iter().position(|x| x.name == *name);
                        upsert(&mut tab.columns, f, c, pos)
                    }
                    (Target::Constraint { name, .. }, Some(Node::Constraint(c))) => {
                        let f = tab.constraints.iter().position(|x| x.name == *name);
                        upsert(&mut tab.constraints, f, c, pos)
                    }
                    (Target::Constraint { name, .. }, None) => {
                        tab.constraints.retain(|x| x.name != *name)
                    }
                    (Target::ForeignKey { name, .. }, Some(Node::Fk(c))) => {
                        let f = tab.foreign_keys.iter().position(|x| x.name == *name);
                        upsert(&mut tab.foreign_keys, f, c, pos)
                    }
                    (Target::ForeignKey { name, .. }, None) => {
                        tab.foreign_keys.retain(|x| x.name != *name)
                    }
                    (Target::Index { name, .. }, Some(Node::Index(c))) => {
                        let f = tab.indexes.iter().position(|x| x.name == *name);
                        upsert(&mut tab.indexes, f, c, pos)
                    }
                    (Target::Index { name, .. }, None) => tab.indexes.retain(|x| x.name != *name),
                    _ => return Err(crate::lang::pick("valore non coerente con l'oggetto", "value that does not match the object").into()),
                }
                return Ok(());
            }
            let path = match t {
                Target::Entity { path, .. }
                | Target::Area { path, .. }
                | Target::Note { path, .. } => path,
                _ => return Err(crate::lang::pick("valore non coerente con l'oggetto", "value that does not match the object").into()),
            };
            let Some(d) = s.diagrams.get_mut(path) else {
                return Ok(());
            };
            match (t, v) {
                (Target::Entity { table, .. }, Some(Node::Entity(e))) => {
                    let f = d.entities.iter().position(|x| x.table == *table);
                    upsert(&mut d.entities, f, e, None)
                }
                (Target::Entity { table, .. }, None) => d.entities.retain(|x| x.table != *table),
                (Target::Area { name, .. }, Some(Node::Area(a))) => {
                    let f = d.areas.iter().position(|x| x.name == *name);
                    upsert(&mut d.areas, f, a, None)
                }
                (Target::Area { name, .. }, None) => d.areas.retain(|x| x.name != *name),
                (Target::Note { text, x, y, .. }, v) => {
                    let f = d
                        .notes
                        .iter()
                        .position(|n| n.text == *text && n.x == *x && n.y == *y);
                    match (v, f) {
                        (Some(Node::Note(n)), f) => upsert(&mut d.notes, f, n, None),
                        (None, Some(i)) => {
                            d.notes.remove(i);
                        }
                        (None, None) => {}
                        _ => return Err(crate::lang::pick("valore non coerente con l'oggetto", "value that does not match the object").into()),
                    }
                }
                _ => return Err(crate::lang::pick("valore non coerente con l'oggetto", "value that does not match the object").into()),
            }
        }
    }
    Ok(())
}

fn set_mark(s: &mut State, t: &Target, m: Option<&AiMark>) -> Result<(), String> {
    match get(s, t) {
        Some(mut n) if n.mark().as_ref() != m => {
            n.set_mark(m);
            put(s, t, Some(n), None)
        }
        _ => Ok(()),
    }
}

/// The key `t` (an object of `from`) has in `dest`: the same, or the one it had before a rename
/// (`@prior`) of its table or of itself.
fn resolve(dest: &State, t: &Target, from: &State) -> Option<Target> {
    let mut d = t.clone();
    if let Some(q) = t.table()
        && !dest.tables.contains_key(q)
    {
        let ps = from
            .tables
            .get(q)
            .map(|x| priors(&x.annotations))
            .unwrap_or_default();
        let old = ps
            .into_iter()
            .map(|p| QName::new(&q.schema, p))
            // A prior name still in use is another table, not this one's past.
            .find(|o| dest.tables.contains_key(o) && !from.tables.contains_key(o))?;
        d = t.with_table(&old);
    }
    if get(dest, &d).is_some() {
        return Some(d);
    }
    if let Target::Entity { path, table } = &d {
        // An entity follows its table's rename.
        let t = from
            .tables
            .values()
            .find(|t| t.name.to_string() == *table)?;
        return priors(&t.annotations)
            .into_iter()
            .map(|p| Target::Entity {
                path: path.clone(),
                table: QName::new(&t.name.schema, p).to_string(),
            })
            .find(|e| get(dest, e).is_some() && get(from, e).is_none());
    }
    let Target::Column { table, .. } = &d else {
        return None;
    };
    let ps = get(from, t).map(|n| n.priors()).unwrap_or_default();
    ps.into_iter()
        .map(|p| Target::Column {
            table: table.clone(),
            name: p,
        })
        .find(|c| get(dest, c).is_some() && get(from, &c.with_table(t.table().expect("column"))).is_none())
}

/// Marks what `after` changed since `before` and still differs from the Accepted state. A new table
/// or diagram is marked as a whole; an object back to its accepted value loses its mark. With
/// `overwrite` false, objects already marked keep their mark (external edits never take over an
/// agent's mark).
pub fn mark(
    after: &mut State,
    before: &State,
    accepted: &State,
    m: &AiMark,
    scope: &Scope,
    overwrite: bool,
) -> Result<(), String> {
    let view = after.clone();
    for t in keys(&view, scope) {
        let x = get(&view, &t);
        if let Some(p) = t.parent()
            && resolve(accepted, &p, &view).is_none()
        {
            set_mark(after, &t, None)?;
            continue;
        }
        let a = resolve(accepted, &t, &view).and_then(|k| get(accepted, &k));
        if same(x.as_ref(), a.as_ref()) {
            set_mark(after, &t, None)?;
            continue;
        }
        let b = resolve(before, &t, &view).and_then(|k| get(before, &k));
        // An agent cannot hide a change by dropping its mark: still different from the Accepted
        // state and unmarked now, it is marked again.
        let unmarked_by_batch = overwrite && x.as_ref().and_then(Node::mark).is_none() && b.as_ref().and_then(Node::mark).is_some();
        if (!same(x.as_ref(), b.as_ref()) || unmarked_by_batch) && (overwrite || x.as_ref().and_then(Node::mark).is_none()) {
            set_mark(after, &t, Some(m))?;
        }
    }
    Ok(())
}

/// Copies into the Accepted state what `after` changed since `before`, except marked objects (a
/// mark survives UI edits) and the parts of a marked new table or diagram.
pub fn sync(accepted: &mut State, before: &State, after: &State, scope: &Scope, keep_removed: bool) -> Result<(), String> {
    // Renames first, on the Accepted state too, so objects keep their accepted parts (and their
    // pending changes) under the new name instead of being dropped and copied anew.
    let mut renamed = before.clone();
    let before = &mut renamed;
    for (from, to) in renames(before, after) {
        rename(before, &from, &to)?;
        let _ = rename(accepted, &from, &to); // the Accepted state may not have it
    }
    let before = &*before;
    let all: BTreeSet<Target> = keys(before, scope)
        .into_iter()
        .chain(keys(after, scope))
        .collect();
    for t in all {
        let (b, x) = (get(before, &t), get(after, &t));
        if same(b.as_ref(), x.as_ref()) || x.as_ref().and_then(Node::mark).is_some() {
            continue;
        }
        if let Some(p) = t.parent()
            && get(accepted, &p).is_none()
        {
            continue;
        }
        match x {
            None if keep_removed => {}
            None => put(accepted, &t, None, None)?,
            Some(_)
                if matches!(t, Target::Table { .. } | Target::Diagram { .. })
                    && get(accepted, &t).is_none() =>
            {
                put(accepted, &t, unmarked_parts(after, &t), None)?
            }
            Some(x) => put(accepted, &t, Some(x.unmarked()), position(after, &t))?,
        }
    }
    Ok(())
}

/// Tables and columns `after` renamed since `before` (by their `@prior`), tables first; columns
/// are named with their table's new name.
fn renames(before: &State, after: &State) -> Vec<(Target, Target)> {
    let mut v = vec![];
    for (q, t) in after.tables.iter().filter(|(q, _)| !before.tables.contains_key(*q)) {
        let old = priors(&t.annotations).into_iter().map(|p| QName::new(&q.schema, p)).find(|o| before.tables.contains_key(o) && !after.tables.contains_key(o));
        if let Some(old) = old {
            v.push((Target::Table { table: old }, Target::Table { table: q.clone() }));
        }
    }
    let tables = v.len();
    for (q, t) in &after.tables {
        let was = v[..tables].iter().find(|(_, to)| to.table() == Some(q)).and_then(|(from, _)| from.table()).unwrap_or(q);
        let Some(bt) = before.tables.get(was) else { continue };
        for c in t.columns.iter().filter(|c| !bt.columns.iter().any(|x| x.name == c.name)) {
            let old = priors(&c.annotations).into_iter().find(|p| bt.columns.iter().any(|x| x.name == *p) && !t.columns.iter().any(|x| x.name == *p));
            if let Some(old) = old {
                v.push((Target::Column { table: q.clone(), name: old }, Target::Column { table: q.clone(), name: c.name.clone() }));
            }
        }
    }
    v
}

/// A whole table or diagram without its marked parts.
fn unmarked_parts(s: &State, t: &Target) -> Option<Node> {
    let n = whole(s, t, false)?;
    Some(match n {
        Node::Table(mut t) => {
            t.columns.retain(|c| ann_mark(&c.annotations).is_none());
            t.constraints.retain(|c| ann_mark(&c.annotations).is_none());
            t.foreign_keys
                .retain(|c| ann_mark(&c.annotations).is_none());
            t.indexes.retain(|c| ann_mark(&c.annotations).is_none());
            Node::Table(t)
        }
        Node::Diagram(mut d) => {
            d.entities.retain(|e| e.ai.is_none());
            d.areas.retain(|e| e.ai.is_none());
            d.notes.retain(|e| e.ai.is_none());
            Node::Diagram(d)
        }
        n => n,
    })
}

/// The Accepted state of a Project seen for the first time: everything unmarked.
pub fn initial(current: &State) -> State {
    let mut acc = State { dialect: current.dialect, ..State::default() };
    sync(&mut acc, &State::default(), current, &Scope::all(), false)
        .expect("inserting into an empty state cannot fail");
    acc
}

fn render(s: &State, t: &Target) -> Option<String> {
    let lang = || s.dialect.language().ok();
    let yaml = |v: &dyn erased::Yaml| v.yaml();
    Some(match whole(s, t, true)? {
        Node::Table(x) => lang()?.write_table(&x),
        Node::Column(c) => lang()?.write_column(&c),
        Node::Constraint(c) => lang()?.write_constraint(&c),
        Node::Fk(f) => lang()?.write_foreign_key(t.table()?, &f),
        Node::Index(i) => i.definition,
        Node::Object(v) => v.into_iter().map(|o| o.sql).collect::<Vec<_>>().join(";\n\n"),
        Node::Diagram(d) => d.to_yaml(),
        Node::Entity(e) => yaml(&e),
        Node::Area(a) => yaml(&a),
        Node::Note(n) => yaml(&n),
    })
}

mod erased {
    pub trait Yaml {
        fn yaml(&self) -> String;
    }
    impl<T: serde::Serialize> Yaml for T {
        fn yaml(&self) -> String {
            serde_norway::to_string(self).unwrap_or_default()
        }
    }
}

/// The Changes to review: marked objects, and objects of the Accepted state that are gone.
pub fn items(current: &State, accepted: &State) -> Vec<ReviewItem> {
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    for t in keys(current, &Scope::all()) {
        let k = resolve(accepted, &t, current);
        if let Some(k) = &k {
            seen.insert(k.clone());
        }
        let Some(m) = get(current, &t).and_then(|n| n.mark()) else {
            continue;
        };
        // Part of a new, marked table or diagram: the parent is the Change.
        if t.parent().is_some_and(|p| resolve(accepted, &p, current).is_none() && get(current, &p).and_then(|n| n.mark()).is_some()) {
            continue;
        }
        let before = k.as_ref().and_then(|k| render(accepted, k));
        let change = if before.is_some() {
            Change::Modified
        } else {
            Change::Added
        };
        out.push(ReviewItem {
            after: render(current, &t),
            target: t,
            change,
            mark: Some(m),
            before,
        });
    }
    for k in keys(accepted, &Scope::all()) {
        if seen.contains(&k) || k.parent().is_some_and(|p| !seen.contains(&p)) {
            continue;
        }
        out.push(ReviewItem {
            before: render(accepted, &k),
            target: k,
            change: Change::Removed,
            mark: None,
            after: None,
        });
    }
    out
}

/// Every difference between the current state and another (a commit's), marked or not, as Changes
/// without a mark: read-only, for comparing, never for Accept or Reject.
pub fn diff(current: &State, other: &State) -> Result<Vec<ReviewItem>, String> {
    let mut marked = current.clone();
    // Nothing "before": whatever differs from `other` counts as changed.
    let m = AiMark { from: "git".into(), at: String::new() };
    mark(&mut marked, &State::default(), other, &m, &Scope::all(), true)?;
    Ok(items(&marked, other).into_iter().map(|i| ReviewItem { mark: None, ..i }).collect())
}

fn rename(s: &mut State, from: &Target, to: &Target) -> Result<(), String> {
    match (from, to) {
        (Target::Table { table: a }, Target::Table { table: b }) if a != b => apply_model_op(
            s,
            ModelOp::RenameTable {
                table: a.clone(),
                new_name: b.clone(),
            },
        ),
        (Target::Column { table, name: a }, Target::Column { name: b, .. }) if a != b => {
            apply_model_op(
                s,
                ModelOp::RenameColumn {
                    table: table.clone(),
                    column: a.clone(),
                    new_name: b.clone(),
                },
            )
        }
        _ => Ok(()),
    }
}

/// Keeps a Change: the mark goes and the Accepted state takes the current value.
pub fn accept(current: &mut State, accepted: &mut State, t: &Target) -> Result<(), String> {
    let k = resolve(accepted, t, current);
    match get(current, t) {
        // Already gone (handled by an earlier target of the same batch): nothing to do.
        None => put(accepted, t, None, None),
        Some(_) if t.parent().is_none() && k.is_none() => {
            let w = whole(current, t, true);
            put(accepted, t, w.clone(), None)?;
            // The whole new object is accepted: its parts lose their marks too (`put` would only
            // take the properties of an existing table or diagram).
            match w {
                Some(Node::Table(x)) => {
                    current.tables.insert(x.name.clone(), x);
                }
                Some(Node::Diagram(d)) => {
                    if let Target::Diagram { path } = t {
                        current.diagrams.insert(path.clone(), d);
                    }
                }
                w => put(current, t, w, None)?,
            }
            Ok(())
        }
        Some(x) => {
            if let Some(k) = &k {
                // The Accepted state follows the renames, keeping its own parts.
                let k = match (k.table(), t.table()) {
                    (Some(a), Some(b)) if a != b => {
                        rename(
                            accepted,
                            &Target::Table { table: a.clone() },
                            &Target::Table { table: b.clone() },
                        )?;
                        k.with_table(b)
                    }
                    _ => k.clone(),
                };
                rename(accepted, &k, t)?;
            }
            put(
                accepted,
                t,
                Some(x.clone().unmarked()),
                position(current, t),
            )?;
            set_mark(current, t, None)
        }
    }
}

/// Undoes a Change: the object goes back to its accepted value (removed if it is new).
pub fn reject(current: &mut State, accepted: &State, t: &Target) -> Result<(), String> {
    let k = resolve(accepted, t, current);
    match (get(current, t), k) {
        (Some(_), None) => put(current, t, None, None),
        (Some(_), Some(k)) => {
            let mut now = t.clone();
            if let (Some(a), Some(b)) = (t.table(), k.table())
                && a != b
            {
                rename(
                    current,
                    &Target::Table { table: a.clone() },
                    &Target::Table { table: b.clone() },
                )?;
                now = t.with_table(b);
            }
            rename(current, &now, &k)?;
            put(
                current,
                &k,
                whole(accepted, &k, true),
                position(accepted, &k),
            )
        }
        (None, Some(k)) => put(
            current,
            &k,
            whole(accepted, &k, true),
            position(accepted, &k),
        ),
        (None, None) => Ok(()),
    }
}

/// Applies a review operation to the current and Accepted states.
pub fn apply(current: &mut State, accepted: &mut State, op: ReviewOp) -> Result<(), String> {
    match op {
        ReviewOp::Accept { targets } => targets
            .iter()
            .try_for_each(|t| accept(current, accepted, t)),
        ReviewOp::Reject { targets } => targets
            .iter()
            .try_for_each(|t| reject(current, accepted, t)),
    }
}

/// Short name of an object, e.g. `public.orders.id` or `diagrams/main.yaml: public.orders`.
pub fn describe(t: &Target) -> String {
    match t {
        Target::Table { table } => table.to_string(),
        Target::Object { name, .. } => name.to_string(),
        Target::Diagram { path } => path.clone(),
        Target::Column { table, name }
        | Target::Constraint { table, name }
        | Target::ForeignKey { table, name }
        | Target::Index { table, name } => format!("{table}.{name}"),
        Target::Entity { path, table } => format!("{path}: {table}"),
        Target::Area { path, name } => format!("{path}: {name}"),
        Target::Note { path, text, .. } => format!("{path}: {text}"),
    }
}

/// Agents (`mcp:<name>` origins) with marks in the state, for the `AI-Assisted` commit trailer.
pub fn assisted_by(current: &State) -> Vec<String> {
    let mut v: BTreeSet<String> = BTreeSet::new();
    for t in keys(current, &Scope::all()) {
        if let Some(m) = get(current, &t)
            .and_then(|n| n.mark())
            .filter(|m| m.from.starts_with("mcp:"))
        {
            v.insert(m.from.trim_start_matches("mcp:").to_string());
        }
    }
    v.into_iter().collect()
}

/// The Accepted state on disk: a Project folder in `.open-schema/accepted/` (ignored by Git).
pub mod store {
    use crate::model::Schema;
    use crate::ops::State;
    use crate::project::{CONFIG_FILE, Config, Project, case_renames, layout, rename_file};
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};

    pub const DIR: &str = ".open-schema/accepted";

    /// `None` when there is none yet, or it cannot be read (it is then rebuilt from the files).
    pub fn load(root: &Path) -> Result<Option<State>, String> {
        let dir = root.join(DIR);
        if !dir.join(CONFIG_FILE).is_file() {
            return Ok(None);
        }
        let Ok(p) = Project::open(&dir) else {
            return Ok(None);
        };
        if !p.invalid_files.is_empty() {
            return Ok(None);
        }
        Ok(Some(State {
            dialect: p.schema.dialect,
            tables: p.schema.tables,
            opaque: p.schema.opaque,
            diagrams: p.diagrams,
        }))
    }

    fn files(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p: PathBuf = e.path();
            if p.is_dir() {
                files(&p, root, out);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push(
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
    }

    /// Writes only the files that changed and removes the ones no longer needed.
    pub fn save(root: &Path, s: &State) -> Result<(), String> {
        let base = root.join(".open-schema");
        let dir = root.join(DIR);
        fs::create_dir_all(&dir).map_err(|e| format!("{DIR}: {e}"))?;
        let ignore = base.join(".gitignore");
        if !ignore.exists() {
            fs::write(&ignore, "*\n").map_err(|e| format!(".open-schema/.gitignore: {e}"))?;
        }
        let schema = Schema {
            dialect: s.dialect,
            tables: s.tables.clone(),
            opaque: s.opaque.clone(),
            table_sources: BTreeMap::new(),
        };
        let mut want = layout::render_schema(&schema, &BTreeSet::new());
        want.extend(s.diagrams.iter().map(|(p, d)| (p.clone(), d.to_yaml())));
        want.insert(CONFIG_FILE.into(), Config { dialect: s.dialect, ..Config::new("accepted") }.to_yaml());
        let mut have = vec![];
        files(&dir, &dir, &mut have);
        have.retain(|p| !want.contains_key(p));
        // `Users.sql` and `users.sql` are one file where case is ignored: rename it first, so that
        // removing the old spelling cannot remove what was just written.
        for (old, new) in case_renames(&dir, &have, &want) {
            rename_file(&dir, &old, &new)?;
            have.retain(|p| *p != old);
        }
        for (path, text) in &want {
            let full = dir.join(path);
            if fs::read_to_string(&full).ok().as_deref() != Some(text) {
                if let Some(d) = full.parent() {
                    fs::create_dir_all(d).map_err(|e| format!("{path}: {e}"))?;
                }
                fs::write(&full, text).map_err(|e| format!("{path}: {e}"))?;
            }
        }
        for path in &have {
            fs::remove_file(dir.join(path)).map_err(|e| format!("{path}: {e}"))?;
        }
        Ok(())
    }
}
