//! Three-way compare between the Project, a datasource and the baseline snapshot (SPEC §5.2).
//!
//! Every side is first *prepared* (annotations and file origins dropped, datasource filters and
//! role map applied, GRANTs rewritten one statement per role). Items are table parts (column,
//! constraint, foreign key, index, comment+owner, grants) or groups of statements kept as text,
//! compared by canonical text. The baseline keeps both sides as they were when last aligned, so a
//! side changed only if it differs from *its own* snapshot: Postgres rewrites expressions and views
//! (`price >= 0` → `price >= 0::numeric`), and a single snapshot would make such parts look changed
//! forever.

pub mod baseline;
pub mod grants;
pub mod key;
pub mod options;
pub mod serial;
pub mod sync;
pub mod unnamed;

pub use key::{object_name, ItemKey, Part};
pub use options::{follow_project, Attached, PlainTable};
pub use serial::follow_serials;
pub use unnamed::follow_names;

use crate::datasource::{glob_match, in_scope, included, role_from_db, Datasource};
use crate::model::*;
use crate::sql::write::terminate;
use crate::sql::language::Domains;
use crate::sql::CompareLanguage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", ts(rename = "CompareSide"))]
pub enum Side {
    /// Changed in the Project since the baseline: offered by Applica.
    Project,
    /// Changed in the database since the baseline: offered by Sync.
    Db,
    /// Changed on both sides, differently: shown in both, resolved by the user.
    Conflict,
    /// No baseline yet (first contact): offered by both.
    TwoWay,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rename {
    /// Old name: `schema.table` for a table, the column name for a column.
    pub from: String,
    /// Guessed from the database (same structure under a new name): the user confirms it. `false`
    /// for renames declared in the Project with `@prior`.
    pub proposed: bool,
}

impl Rename {
    /// The old name of a table that is now `now`.
    pub(crate) fn old_table(&self, now: &QName) -> QName {
        // Almost always the same schema, whose name may have a dot.
        let same = self.from.strip_prefix(now.schema.as_str()).and_then(|t| t.strip_prefix('.')).map(|name| (now.schema.as_str(), name));
        let (schema, name) = same.or_else(|| self.from.split_once('.')).unwrap_or((&now.schema, &self.from));
        QName::new(schema, name)
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", ts(rename = "CompareChange"))]
pub struct Change {
    pub id: String,
    pub key: ItemKey,
    pub side: Side,
    /// SQL of the item in the Project (`None` = absent).
    pub project: Option<String>,
    /// SQL of the item in the database (`None` = absent).
    pub db: Option<String>,
    pub rename: Option<Rename>,
    /// Why Applica cannot include it (lint errors in the Project).
    pub blocked: Option<String>,
    /// A view, or a function whose body the database writes again in its own words, with two different
    /// texts and no baseline to tell why: so it may be the same one. Applica never takes it by itself.
    pub maybe_same: bool,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    pub changes: Vec<Change>,
    /// Items left out by `ignore` patterns.
    pub ignored: u32,
    /// Statements without a name (not compared).
    pub unnamed: u32,
    /// No baseline yet: a two-way compare.
    pub first: bool,
}

/// Both sides as they were when last aligned, prepared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Baseline {
    pub project: Schema,
    pub db: Schema,
}

pub struct CompareOptions<'a> {
    pub ds: &'a Datasource,
    /// `manage_grants` of `open-schema.yaml`.
    pub manage_grants: bool,
    /// `ignore:` of `open-schema.yaml` plus the local ignores of this datasource.
    pub ignore: Vec<String>,
    /// Tables with lint errors in the Project: never applied.
    pub lint_errors: BTreeSet<QName>,
}

impl CompareOptions<'_> {
    pub(crate) fn grants(&self) -> bool {
        self.manage_grants && !self.ds.ignore_grants
    }
}

pub(crate) fn strip_table(t: &mut Table) {
    t.annotations.clear();
    t.columns.iter_mut().for_each(|c| c.annotations.clear());
    t.constraints.iter_mut().for_each(|c| c.annotations.clear());
    t.foreign_keys.iter_mut().for_each(|c| c.annotations.clear());
    t.indexes.iter_mut().for_each(|c| c.annotations.clear());
}

/// Opaque statements of a table that the model did not take are grouped with the table.
pub(crate) fn group_kind(kind: &str) -> &str {
    if kind == "table-part" { "table" } else { kind }
}

/// Opaque statements the filters keep: extensions always, a schema by `scoped` only, the rest by `keep`.
fn opaque_kept(o: &Opaque, keep: &dyn Fn(&QName) -> bool, scoped: &dyn Fn(&str) -> bool) -> bool {
    match &o.name {
        None => true,
        Some(n) => match o.kind.as_str() {
            "extension" => true,
            "schema" => scoped(&n.schema),
            _ => keep(n),
        },
    }
}

fn prepare(s: &Schema, grants: bool, role: &dyn Fn(&str) -> String, keep: &dyn Fn(&QName) -> bool, scoped: &dyn Fn(&str) -> bool) -> Schema {
    let mut out = Schema { dialect: s.dialect, function_rights: s.function_rights.clone(), type_owners: s.type_owners.clone(), ..Schema::default() };
    // What the database cannot have is never a difference: only the Project has it.
    let (comments, roles) = s.dialect.capabilities().map_or((true, true), |c| (c.comments, c.roles));
    let key_is_not_null = s.dialect.compare_language().map_or(true, |l| l.key_is_not_null());
    for (q, t) in s.tables.iter().filter(|(q, _)| keep(q)) {
        let mut t = t.clone();
        strip_table(&mut t);
        t.owner = t.owner.filter(|_| roles).map(|o| role(&o));
        if !comments {
            t.comment = None;
            t.columns.iter_mut().for_each(|c| c.comment = None);
        }
        let serial = |c: &Column| s.dialect.compare_language().is_ok_and(|l| l.is_serial(&c.data_type));
        // Primary key, identity and serial columns are NOT NULL whether the text says it or not.
        let pk: Vec<String> = t.constraints.iter().filter_map(|c| match &c.kind {
            ConstraintKind::PrimaryKey { columns } => Some(columns.clone()),
            _ => None,
        }).flatten().collect();
        for c in &mut t.columns {
            c.not_null |= c.identity.is_some() || (key_is_not_null && pk.contains(&c.name)) || serial(c);
        }
        out.tables.insert(q.clone(), t);
    }
    let kept = s.opaque.iter().filter(|o| opaque_kept(o, keep, scoped));
    let (gr, rest): (Vec<&Opaque>, Vec<&Opaque>) = kept.partition(|o| o.kind == "grant");
    out.opaque = rest.into_iter().map(|o| Opaque { annotations: vec![], source: None, ..o.clone() }).collect();
    if let (true, Ok(lang)) = (grants && roles, s.dialect.compare_language()) {
        out.opaque.extend(grants::normalize_all(lang, &gr, role));
    }
    if let Ok(lang) = s.dialect.compare_language() {
        for o in out.opaque.iter_mut().filter(|o| lang.table_part(o).is_some()) {
            if let Some(sql) = lang.table_part_roles(&o.sql, role) {
                o.sql = sql;
            }
        }
        lang.settle(&mut out);
    }
    out
}

/// The Project side, ready to compare.
pub fn prepare_project(p: &Schema, o: &CompareOptions) -> Schema {
    let ds = o.ds;
    // The datasource's filters hide the same objects on both sides.
    prepare(p, o.grants(), &|r| r.to_string(), &|q| included(ds, q), &|x| in_scope(ds, x))
}

/// The database side: filters of the datasource, real roles turned into logical ones.
pub fn prepare_db(d: &Schema, o: &CompareOptions) -> Schema {
    let ds = o.ds;
    prepare(d, o.grants(), &|r| role_from_db(ds, r), &|q| included(ds, q), &|x| in_scope(ds, x))
}

/// Canonical text used for equality and shown to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Text {
    pub(crate) norm: String,
    show: String,
}

impl Text {
    fn same(s: String) -> Self {
        Self { norm: s.clone(), show: s }
    }
}

fn column_text(lang: &dyn CompareLanguage, q: &QName, c: &Column) -> String {
    let mut s = lang.write_column(c);
    if let Some(cm) = c.comment.as_ref().filter(|c| !c.is_empty()) {
        s.push_str(&format!("\n{}", lang.write_comment(q, Some(&c.name), cm)));
    }
    s
}

fn props_text(lang: &dyn CompareLanguage, t: &Table, owner: bool) -> Option<String> {
    let mut lines = vec![];
    if let Some(c) = t.comment.as_ref().filter(|c| !c.is_empty()) {
        lines.push(lang.write_comment(&t.name, None, c));
    }
    if let (true, Some(o)) = (owner, &t.owner) {
        lines.push(lang.write_owner(&t.name, o));
    }
    lines.extend(t.native_options.iter().cloned());
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn table_text(lang: &dyn CompareLanguage, t: &Table, owner: bool) -> String {
    let mut t = t.clone();
    if !owner {
        t.owner = None;
    }
    lang.write_table(&t)
}

/// The columns of the primary key; empty when it has none.
pub(crate) fn primary_key(lang: &dyn CompareLanguage, s: &Schema, table: &QName) -> Vec<String> {
    if !s.tables.contains_key(table) {
        let stmts: Vec<&Opaque> = s.opaque.iter().filter(|o| matches!(o.kind.as_str(), "table" | "table-part") && o.name.as_ref() == Some(table)).collect();
        return lang.text_primary_key(&stmts);
    }
    let keys = s.tables.get(table).into_iter().flat_map(|t| &t.constraints);
    keys.filter_map(|c| if let ConstraintKind::PrimaryKey { columns } = &c.kind { Some(columns.clone()) } else { None }).next().unwrap_or_default()
}

/// Without columns a foreign key refers to the primary key, and the database names its columns.
fn comparable_foreign_key(lang: &dyn CompareLanguage, s: &Schema, f: &ForeignKey) -> ForeignKey {
    let mut full = f.clone();
    if full.ref_columns.is_empty() {
        full.ref_columns = primary_key(lang, s, &f.ref_table);
    }
    full
}

/// The parts of one table present on both sides; `s` is the schema it belongs to.
pub(crate) fn parts(lang: &dyn CompareLanguage, s: &Schema, domains: &Domains, t: &Table, owner: bool) -> BTreeMap<Part, Text> {
    let mut m = BTreeMap::new();
    let k = lang.comparable_table(t, domains);
    let said = |index: bool, name: &str, comment: &Option<String>, text: Text| match comment {
        Some(c) => {
            let c = lang.write_part_comment(&t.name, index, name, c);
            Text { norm: format!("{}\n{c}", text.norm), show: format!("{}\n{c}", text.show) }
        }
        None => text,
    };
    for (c, k) in t.columns.iter().zip(&k.columns) {
        m.insert(Part::Column { name: c.name.clone() }, Text { norm: column_text(lang, &t.name, k), show: column_text(lang, &t.name, c) });
    }
    for (c, k) in t.constraints.iter().zip(&k.constraints) {
        m.insert(Part::Constraint { name: c.name.clone() }, said(false, &c.name, &c.comment, Text { norm: lang.write_constraint(k), show: lang.write_constraint(c) }));
    }
    for f in &t.foreign_keys {
        let full = comparable_foreign_key(lang, s, f);
        m.insert(Part::ForeignKey { name: f.name.clone() }, said(false, &f.name, &f.comment, Text { norm: lang.write_foreign_key(&t.name, &full), show: lang.write_foreign_key(&t.name, f) }));
    }
    for (i, k) in t.indexes.iter().zip(&k.indexes) {
        m.insert(Part::Index { name: i.name.clone() }, said(true, &i.name, &i.comment, Text { norm: k.definition.clone(), show: i.definition.clone() }));
    }
    if let Some(p) = props_text(lang, t, owner) {
        m.insert(Part::Props, Text::same(p));
    }
    m
}

/// The owning column of the sequences, for the comparison.
struct Owners {
    /// Those whose `CREATE` states it: for the others it does not count.
    counted: BTreeSet<QName>,
    stated_apart: BTreeMap<QName, String>,
}

/// A sequence with every option written out.
fn sequence_as_text(lang: &dyn CompareLanguage, q: &QName, stmts: &[&Opaque], owners: &Owners) -> Option<Text> {
    let (comments, stmts): (Vec<&Opaque>, Vec<&Opaque>) = stmts.iter().copied().partition(|o| lang.is_comment(o));
    let (role, rest): (Vec<&Opaque>, Vec<&Opaque>) = stmts.iter().copied().partition(|o| lang.read_role(o).is_some());
    let mut s = lang.read_sequence(&rest, owners.stated_apart.get(q))?;
    let mut show = terminate(&rest[0].sql);
    if !owners.counted.contains(q) {
        s.owned_by = None;
    } else if let Some(c) = s.owned_by.as_ref().filter(|_| !s.states_owner) {
        show.push_str(&format!("\n\n{}", lang.write_sequence_owner(q, c)));
    }
    s.states_owner = false;
    let mut norm = format!("{s:?}");
    if let Some(o) = role.last() {
        norm.push_str(&format!(" {:?}", lang.read_role(o)));
        show.push_str(&format!("\n\n{}", terminate(&o.sql)));
    }
    if let Some(c) = comments.last() {
        norm.push_str(&format!(" {}", lang.comparable_statement(&c.sql)));
        show.push_str(&format!("\n\n{}", terminate(&c.sql)));
    }
    Some(Text { norm, show })
}

/// The owning columns stated apart from the sequences.
pub(crate) fn sequence_owners(lang: &dyn CompareLanguage, s: &Schema) -> BTreeMap<QName, String> {
    let mut m = BTreeMap::new();
    for (q, column) in s.opaque.iter().filter_map(|o| lang.read_sequence_owner(o)) {
        match column {
            Some(c) => m.insert(q, c),
            None => m.remove(&q),
        };
    }
    m
}

/// Groups of opaque statements (and GRANTs per object) by key.
fn objects(lang: &dyn CompareLanguage, s: &Schema, domains: &Domains, owners: &Owners) -> BTreeMap<ItemKey, Text> {
    let mut groups: BTreeMap<ItemKey, Vec<&Opaque>> = BTreeMap::new();
    for o in &s.opaque {
        let Some(n) = &o.name else { continue };
        let part = if o.kind == "grant" { Part::Grants } else if let Some(p) = lang.table_part(o) { p } else { Part::Object { object: group_kind(&o.kind).to_string() } };
        groups.entry(ItemKey::new(n.clone(), part)).or_default().push(o);
    }
    groups
        .into_iter()
        .map(|(k, v)| {
            if v[0].kind == "sequence"
                && let Some(t) = sequence_as_text(lang, &k.name, &v, owners)
            {
                return (k, t);
            }
            let show = v.iter().map(|o| terminate(&o.sql)).collect::<Vec<_>>().join("\n\n");
            if matches!(&k.part, Part::Object { object } if object == "table")
                && let Some(norm) = lang.comparable_text_table(&v, &|q| primary_key(lang, s, q), domains)
            {
                return (k, Text { norm, show });
            }
            let mut norm: Vec<String> = v.iter().map(|o| lang.comparable_table_part(o, s, domains).unwrap_or_else(|| lang.comparable_object(&o.sql, domains))).collect();
            // A statement that says what is there anyway.
            norm.retain(|n| !n.is_empty());
            norm.sort();
            (k, Text { norm: norm.join(";\n"), show })
        })
        .collect()
}

fn priors(anns: &[Annotation]) -> impl Iterator<Item = &str> {
    anns.iter().filter(|a| a.key() == Some("prior")).map(|a| a.value()).filter(|v| !v.is_empty())
}

/// The kinds kept as text that have parts of their own: a table, and a view, which has rules.
pub(crate) fn has_parts(kind: &str) -> bool {
    matches!(kind, "table" | "view")
}

/// A rename declared in the Project, as Postgres does it: the table's triggers move with it.
pub(crate) fn rename_table_in(s: &mut Schema, from: &QName, to: &QName) {
    if let (true, Ok(lang)) = (s.tables.contains_key(from), s.dialect.compare_language()) {
        for o in s.opaque.iter_mut().filter(|o| o.kind == "trigger") {
            if let Ok(sql) = lang.rename_table_in_trigger(&o.sql, from, to) {
                o.sql = sql;
            }
            if o.name.as_ref() == Some(from) {
                o.name = Some(to.clone());
            }
        }
        let renamed = [(from.clone(), to.clone())].into();
        for o in s.opaque.iter_mut().filter(|o| lang.table_part(o).is_some()) {
            o.sql = lang.rename_tables(&o.sql, &renamed);
            if o.name.as_ref() == Some(from) {
                o.name = Some(to.clone());
            }
        }
    }
    rename_table_only(s, from, to);
}

/// Renames a table as `RenameTable` does: its indexes and the foreign keys pointing at it follow.
/// Triggers, kept as text, stay: a rename only guessed leaves their difference to Sync.
pub(crate) fn rename_table_only(s: &mut Schema, from: &QName, to: &QName) {
    let Ok(lang) = s.dialect.compare_language() else { return };
    if let Some(mut t) = s.tables.remove(from) {
        t.name = to.clone();
        for i in &mut t.indexes {
            if let Ok(d) = lang.rename_table_in_index(&i.definition, to) {
                i.definition = d;
            }
        }
        s.tables.insert(to.clone(), t);
        for f in s.tables.values_mut().flat_map(|t| t.foreign_keys.iter_mut()).filter(|f| &f.ref_table == from) {
            f.ref_table = to.clone();
        }
    }
}

/// Renames a column as `RenameColumn` does: keys, checks, indexes and foreign keys follow.
pub(crate) fn rename_column_in(s: &mut Schema, q: &QName, from: &str, to: &str) {
    let rename = |cols: &mut Vec<String>| cols.iter_mut().filter(|c| *c == from).for_each(|c| *c = to.to_string());
    let Ok(lang) = s.dialect.compare_language() else { return };
    let Some(t) = s.tables.get_mut(q) else { return };
    let Some(c) = t.columns.iter_mut().find(|c| c.name == from) else { return };
    c.name = to.to_string();
    for g in t.columns.iter_mut().filter_map(|c| c.generated.as_mut()) {
        if let Ok(e) = lang.rename_column_in_expr(&g.expr, from, to) {
            g.expr = e;
        }
    }
    for k in &mut t.constraints {
        match &mut k.kind {
            ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } => rename(columns),
            ConstraintKind::Check { expr } => {
                if let Ok(e) = lang.rename_column_in_expr(expr, from, to) {
                    *expr = e;
                }
            }
        }
    }
    for i in &mut t.indexes {
        rename(&mut i.columns);
        if let Ok(d) = lang.rename_column_in_index(&i.definition, from, to) {
            i.definition = d;
        }
    }
    for o in s.opaque.iter_mut().filter(|o| o.name.as_ref() == Some(q) && lang.table_part(o).is_some()) {
        if let Some(sql) = lang.rename_column_in_table_part(&o.sql, from, to) {
            o.sql = sql;
        }
    }
    t.foreign_keys.iter_mut().for_each(|f| rename(&mut f.columns));
    for f in s.tables.values_mut().flat_map(|t| t.foreign_keys.iter_mut()).filter(|f| &f.ref_table == q) {
        rename(&mut f.ref_columns);
    }
}

/// Columns that identify a table for a rename guess: names and definitions, not comments.
fn shape(lang: &dyn CompareLanguage, t: &Table) -> BTreeSet<String> {
    t.columns.iter().map(|c| lang.write_column(&Column { not_null_name: None, ..c.clone() })).collect()
}

fn column_shape(lang: &dyn CompareLanguage, c: &Column) -> String {
    lang.write_column(&Column { name: String::new(), not_null_name: None, ..c.clone() })
}

/// Pairs `old → new` only when each side has exactly one candidate.
fn unique_pairs<T: Ord + Clone>(old: &[(T, String)], new: &[(T, String)]) -> Vec<(T, T)> {
    old.iter()
        .filter_map(|(o, so)| {
            let n: Vec<&(T, String)> = new.iter().filter(|(_, sn)| sn == so).collect();
            let back = old.iter().filter(|(_, s)| s == so).count();
            (n.len() == 1 && back == 1).then(|| (o.clone(), n[0].0.clone()))
        })
        .collect()
}

struct Sides {
    p: Schema,
    d: Schema,
    bp: Schema,
    bd: Schema,
}

/// The name of a `NOT NULL` counts only where both sides have one: PostgreSQL keeps it from 18, and one that it gave
/// by itself is not read.
fn names_on_both(s: &mut Sides) {
    let named = |x: &Schema| -> BTreeSet<(QName, String)> { x.tables.iter().flat_map(|(q, t)| t.columns.iter().filter(|c| c.not_null_name.is_some()).map(|c| (q.clone(), c.name.clone()))).collect() };
    let both: BTreeSet<(QName, String)> = named(&s.p).intersection(&named(&s.d)).cloned().collect();
    // A table on one side only is shown as it is.
    let there: BTreeSet<QName> = s.p.tables.keys().filter(|q| s.d.tables.contains_key(*q)).cloned().collect();
    for side in [&mut s.p, &mut s.d, &mut s.bp, &mut s.bd] {
        for (q, t) in side.tables.iter_mut().filter(|(q, _)| there.contains(*q)) {
            t.columns.iter_mut().filter(|c| !both.contains(&(q.clone(), c.name.clone()))).for_each(|c| c.not_null_name = None);
        }
    }
}

/// Compares the Project with the database. `project` is the Project as loaded (its `@prior`
/// annotations declare renames); `db` comes from introspection; `base` is the stored baseline. Schemas
/// of two dialects cannot be compared: every difference would be false.
pub fn compare(project: &Schema, db: &Schema, base: Option<&Baseline>, o: &CompareOptions) -> Result<Comparison, String> {
    if project.dialect != db.dialect {
        return Err(crate::tr!("Schemi di due dialetti ({} e {}): non si possono confrontare", "Schemas of two dialects ({} and {}) cannot be compared", project.dialect, db.dialect));
    }
    let lang = project.dialect.compare_language()?;
    let mut s = Sides { p: prepare_project(project, o), d: prepare_db(db, o), bp: Schema::default(), bd: Schema::default() };
    if let Some(b) = base {
        s.bp = b.project.clone();
        s.bd = b.db.clone();
        // The baseline holds every schema ever synced: only what the filters and the picked schemas let through is compared.
        for side in [&mut s.bp, &mut s.bd] {
            side.tables.retain(|q, _| included(o.ds, q));
            side.opaque.retain(|x| opaque_kept(x, &|q| included(o.ds, q), &|n| in_scope(o.ds, n)));
        }
    }
    let has_base = base.is_some();
    let mut renames: Vec<(ItemKey, Rename, Option<String>, Option<String>)> = vec![];

    // Renames declared in the Project: the database still has an old name and not the new one.
    for (q, t) in &project.tables {
        if s.d.tables.contains_key(q) {
            continue;
        }
        let found = priors(&t.annotations).map(|n| QName::new(&q.schema, n)).find(|old| s.d.tables.contains_key(old) && !s.p.tables.contains_key(old));
        if let Some(old) = found {
            let (pt, dt) = (table_text(lang, &s.p.tables[q], true), table_text(lang, &s.d.tables[&old], true));
            for side in [&mut s.d, &mut s.bd, &mut s.bp] {
                rename_table_in(side, &old, q);
            }
            renames.push((ItemKey::new(q.clone(), Part::Table), Rename { from: old.to_string(), proposed: false }, Some(pt), Some(dt)));
        }
    }
    for (q, t) in &project.tables {
        let Some(dt) = s.d.tables.get(q).cloned() else { continue };
        for c in &t.columns {
            if dt.columns.iter().any(|x| x.name == c.name) {
                continue;
            }
            let found = priors(&c.annotations).find(|old| dt.columns.iter().any(|x| x.name == *old) && !t.columns.iter().any(|x| x.name == *old));
            if let Some(old) = found.map(str::to_string) {
                let dc = dt.columns.iter().find(|x| x.name == old).unwrap();
                // The Project side of a declared rename is shown as it is: only the old database text is kept.
                renames.push((ItemKey::new(q.clone(), Part::Column { name: c.name.clone() }), Rename { from: old.clone(), proposed: false }, None, Some(column_text(lang, q, dc))));
                for side in [&mut s.d, &mut s.bd, &mut s.bp] {
                    rename_column_in(side, q, &old, &c.name);
                }
            }
        }
    }

    // Renames guessed in the database: a table (column) gone and one with the same definition new.
    let gone_db = |s: &Sides, q: &QName| !s.d.tables.contains_key(q) && (!has_base || s.bd.tables.contains_key(q));
    let new_db = |s: &Sides, q: &QName| !s.p.tables.contains_key(q) && (!has_base || !s.bd.tables.contains_key(q));
    let old: Vec<(QName, String)> = s.p.tables.iter().filter(|(q, _)| gone_db(&s, q)).map(|(q, t)| (q.clone(), format!("{}\n{:?}", q.schema, shape(lang, t)))).collect();
    let new: Vec<(QName, String)> = s.d.tables.iter().filter(|(q, _)| new_db(&s, q)).map(|(q, t)| (q.clone(), format!("{}\n{:?}", q.schema, shape(lang, t)))).collect();
    for (from, to) in unique_pairs(&old, &new) {
        let (pt, dt) = (table_text(lang, &s.p.tables[&from], true), table_text(lang, &s.d.tables[&to], true));
        rename_table_only(&mut s.p, &from, &to);
        rename_table_only(&mut s.bp, &from, &to);
        renames.push((ItemKey::new(to, Part::Table), Rename { from: from.to_string(), proposed: true }, Some(pt), Some(dt)));
    }
    let common: Vec<QName> = s.p.tables.keys().filter(|q| s.d.tables.contains_key(*q)).cloned().collect();
    for q in &common {
        let (pt, dt) = (s.p.tables[q].clone(), s.d.tables[q].clone());
        let bdt = s.bd.tables.get(q);
        let in_base = |n: &str| bdt.is_some_and(|t| t.columns.iter().any(|c| c.name == n));
        let old: Vec<(String, String)> = pt.columns.iter().filter(|c| !dt.columns.iter().any(|x| x.name == c.name) && (!has_base || in_base(&c.name))).map(|c| (c.name.clone(), column_shape(lang, c))).collect();
        let new: Vec<(String, String)> = dt.columns.iter().filter(|c| !pt.columns.iter().any(|x| x.name == c.name) && (!has_base || !in_base(&c.name))).map(|c| (c.name.clone(), column_shape(lang, c))).collect();
        for (from, to) in unique_pairs(&old, &new) {
            let pc = column_text(lang, q, pt.columns.iter().find(|c| c.name == from).unwrap());
            let dc = column_text(lang, q, dt.columns.iter().find(|c| c.name == to).unwrap());
            renames.push((ItemKey::new(q.clone(), Part::Column { name: to.clone() }), Rename { from: from.clone(), proposed: true }, Some(pc), Some(dc)));
            rename_column_in(&mut s.p, q, &from, &to);
            rename_column_in(&mut s.bp, q, &from, &to);
        }
    }

    names_on_both(&mut s);
    lang.settle_both(&mut s.p, &mut s.d, [&mut s.bp, &mut s.bd]);

    let mut cmp = Comparison { first: !has_base, ..Comparison::default() };
    let mut items: BTreeMap<ItemKey, [Option<Text>; 4]> = BTreeMap::new();
    let owner = |q: &QName| !o.ds.ignore_owner && s.p.tables.get(q).is_some_and(|t| t.owner.is_some());
    let names: BTreeSet<QName> = [&s.p, &s.d, &s.bp, &s.bd].iter().flat_map(|x| x.tables.keys().cloned()).collect();
    let domains = [&s.p, &s.d, &s.bp, &s.bd].map(|x| lang.domains(x));
    for q in &names {
        let sides = [&s.p, &s.d, &s.bp, &s.bd].map(|x| x.tables.get(q));
        if sides[0].is_some() && sides[1].is_some() {
            let own = owner(q);
            let from = [&s.p, &s.d, &s.bp, &s.bd];
            let ps = [0, 1, 2, 3].map(|i| sides[i].map(|t| parts(lang, from[i], &domains[i], t, own)).unwrap_or_default());
            let keys: BTreeSet<&Part> = ps.iter().flat_map(|m| m.keys()).collect();
            for part in keys {
                let k = ItemKey::new(q.clone(), part.clone());
                items.insert(k, [0, 1, 2, 3].map(|i| ps[i].get(part).cloned()));
            }
        } else {
            let own = !o.ds.ignore_owner;
            items.insert(ItemKey::new(q.clone(), Part::Table), sides.map(|t| t.map(|t| Text::same(table_text(lang, t, own)))));
        }
    }
    // `OWNER TO` of objects kept as text counts only where the Project states one, as for tables.
    let roles = project.dialect.capabilities()?.roles;
    let owner_stmt = |o: &Opaque| roles && lang.comparable_statement(&o.sql).contains(" OWNER TO ");
    let stated: BTreeSet<(String, QName)> = s.p.opaque.iter().filter(|x| owner_stmt(x)).filter_map(|o| o.name.clone().map(|n| (group_kind(&o.kind).to_string(), n))).collect();
    for side in [&mut s.p, &mut s.d, &mut s.bp, &mut s.bd] {
        side.opaque.retain(|x| !owner_stmt(x) || (!o.ds.ignore_owner && x.name.as_ref().is_some_and(|n| stated.contains(&(group_kind(&x.kind).to_string(), n.clone())))));
    }
    // A baseline written before the owner of a sequence was read does not have it: it is not a change.
    let role = |s: &Schema, n: &Option<QName>| s.opaque.iter().any(|x| x.kind == "sequence" && x.name == *n && owner_stmt(x));
    let there = |s: &Schema, n: &Option<QName>| s.opaque.iter().any(|x| x.kind == "sequence" && x.name == *n);
    let missing: Vec<Opaque> = s.d.opaque.iter().filter(|x| x.kind == "sequence" && owner_stmt(x) && there(&s.bd, &x.name) && !role(&s.bd, &x.name)).cloned().collect();
    s.bd.opaque.extend(missing);
    let states = |x: &&Opaque| x.kind == "sequence" && lang.read_sequence(&[*x], None).is_some_and(|s| s.states_owner);
    let counted: BTreeSet<QName> = s.p.opaque.iter().chain(&s.d.opaque).filter(states).filter_map(|x| x.name.clone()).collect();
    let objs = [0, 1, 2, 3].map(|i| {
        let x = [&s.p, &s.d, &s.bp, &s.bd][i];
        let mut stated_apart = sequence_owners(lang, x);
        // A baseline written before the owner was compared may not have it: it is not a change.
        if std::ptr::eq(x, &s.bd) {
            for (q, c) in sequence_owners(lang, &s.d) {
                stated_apart.entry(q).or_insert(c);
            }
        }
        objects(lang, x, &domains[i], &Owners { counted: counted.clone(), stated_apart })
    });
    cmp.unnamed = [&s.p, &s.d].iter().map(|x| x.opaque.iter().filter(|o| o.name.is_none()).count() as u32).sum();
    let okeys: BTreeSet<&ItemKey> = objs.iter().flat_map(|m| m.keys()).collect();
    let mut one_sided: Vec<(QName, usize, String)> = vec![];
    let in_use: BTreeSet<&str> = s.p.tables.keys().chain(s.p.opaque.iter().filter_map(|o| o.name.as_ref())).map(|q| q.schema.as_str()).collect();
    let there = |s: &Schema, q: &QName| s.tables.contains_key(q) || s.opaque.iter().any(|o| has_parts(&o.kind) && o.name.as_ref() == Some(q));
    // They come and go with a table that only one side has: they are shown there.
    for (q, sides) in names.iter().map(|q| (q, [there(&s.p, q), there(&s.d, q)])).chain(okeys.iter().filter(|k| matches!(&k.part, Part::Object { object } if has_parts(object))).map(|k| (&k.name, [there(&s.p, &k.name), there(&s.d, &k.name)]))) {
        if sides[0] == sides[1] {
            continue;
        }
        let i = usize::from(sides[1]);
        let more: Vec<String> = objs[i].iter().filter(|(k, _)| k.name == *q && matches!(k.part, Part::TablePart { .. })).map(|(_, t)| t.show.clone()).collect();
        one_sided.extend(more.into_iter().map(|show| (q.clone(), i, show)));
    }
    for k in okeys {
        if matches!(k.part, Part::TablePart { .. }) {
            if !(there(&s.p, &k.name) && there(&s.d, &k.name)) {
                continue;
            }
            // A baseline written before they were compared may have it on one side only: it says nothing of it.
            let mut four = [0, 1, 2, 3].map(|i| objs[i].get(k).cloned());
            if four[2].is_some() != four[3].is_some() {
                four[2] = None;
                four[3] = None;
            }
            items.insert(k.clone(), four);
            continue;
        }
        // GRANTs are compared only for objects whose GRANTs the Project manages.
        if k.part == Part::Grants && !objs[0].contains_key(k) {
            continue;
        }
        // A schema the Project uses without creating it is not a removed one: the plan creates it when needed.
        if matches!(&k.part, Part::Object { object } if object == "schema") && !objs[0].contains_key(k) && in_use.contains(k.name.schema.as_str()) {
            continue;
        }
        items.insert(k.clone(), [0, 1, 2, 3].map(|i| objs[i].get(k).cloned()));
    }

    for (q, side, show) in one_sided {
        for part in [Part::Table, Part::Object { object: "table".into() }, Part::Object { object: "view".into() }] {
            if let Some(t) = items.get_mut(&ItemKey::new(q.clone(), part)).and_then(|i| i[side].as_mut()) {
                t.show = format!("{}\n\n{show}", t.show.trim_end());
            }
        }
    }

    let renamed: BTreeMap<ItemKey, (Rename, Option<String>, Option<String>)> = renames.into_iter().map(|(k, r, p, d)| (k, (r, p, d))).collect();
    // A renamed table compares part by part: give the rename itself an entry.
    let mut own_entry = BTreeSet::new();
    for (k, (_, p, d)) in &renamed {
        if !items.contains_key(k) {
            own_entry.insert(k.clone());
            items.insert(k.clone(), [p.clone().map(Text::same), d.clone().map(Text::same), None, None]);
        }
    }
    for (k, [p, d, bp, bd]) in items {
        let eq = |a: &Option<Text>, b: &Option<Text>| a.as_ref().map(|t| &t.norm) == b.as_ref().map(|t| &t.norm);
        let rename = renamed.get(&k);
        let side = if own_entry.contains(&k) {
            Some(if !has_base { Side::TwoWay } else { Side::Project })
        } else if has_base {
            let (cp, cd) = (!eq(&p, &bp), !eq(&d, &bd));
            let cp = cp || rename.is_some_and(|(r, ..)| !r.proposed);
            let cd = cd || rename.is_some_and(|(r, ..)| r.proposed);
            match (cp, cd) {
                (false, false) => None,
                _ if eq(&p, &d) && rename.is_none() => None,
                (true, false) => Some(Side::Project),
                (false, true) => Some(Side::Db),
                (true, true) => Some(Side::Conflict),
            }
        } else {
            (!eq(&p, &d) || rename.is_some()).then_some(Side::TwoWay)
        };
        let Some(mut side) = side else { continue };
        let rewritten = matches!((&k.part, &d), (Part::Object { object } | Part::TablePart { object, .. }, Some(d)) if lang.rewrites(object, &d.show));
        let maybe_same = rewritten && rename.is_none() && p.is_some() && d.is_some() && bp.is_none() && bd.is_none();
        if maybe_same {
            side = Side::TwoWay;
        }
        // Guessed renames are a Sync proposal ("è un rename?"), never something to apply.
        if rename.is_some_and(|(r, ..)| r.proposed) && side != Side::Conflict {
            side = Side::Db;
        }
        let ignored = o.ignore.iter().any(|g| glob_match(g, &k.path()) || glob_match(g, &object_name(&k.name)));
        if ignored {
            cmp.ignored += 1;
            continue;
        }
        let blocked = o.lint_errors.contains(&k.name).then(|| crate::lang::pick("Errori di lint nel Progetto: esclusa da Applica", "Lint errors in the Project: left out of Apply").to_string());
        let (rename, project, db) = match rename {
            // A renamed table or column shows its old definition on the side that still has it.
            Some((r, rp, rd)) => (Some(r.clone()), if r.proposed { rp.clone() } else { p.map(|t| t.show) }, if r.proposed { d.map(|t| t.show) } else { rd.clone() }),
            None => (None, p.map(|t| t.show), d.map(|t| t.show)),
        };
        cmp.changes.push(Change { id: k.id(), key: k, side, project, db, rename, blocked, maybe_same });
    }
    cmp.changes.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(cmp)
}
