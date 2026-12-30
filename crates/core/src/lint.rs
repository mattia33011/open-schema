//! Lint rules and "find usages" (SPEC §3.3). Computed from the model after every change; the
//! reader's own issues (invalid files, bad annotations, orphan entities) are added by the Project.

use crate::dialect::Dialect;
use crate::model::*;
use crate::project::config::Config;
use crate::project::Diagram;
use crate::sql::language::UserTypes;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const EVERY: &[Dialect] = &Dialect::ALL;
/// Rules on types and names: another dialect joins once its language answers for them.
const POSTGRES: &[Dialect] = &[Dialect::Postgres];

/// Rule id, default level (`None` = off by default), dialects it is for.
pub const RULES: &[(&str, Option<Severity>, &[Dialect])] = &[
    ("unknown-type", Some(Severity::Error), POSTGRES),
    ("missing-reference", Some(Severity::Error), EVERY),
    ("fk-type-mismatch", Some(Severity::Error), POSTGRES),
    ("duplicate-name", Some(Severity::Error), POSTGRES),
    ("name-too-long", Some(Severity::Error), POSTGRES),
    ("no-primary-key", Some(Severity::Warning), EVERY),
    ("fk-without-index", Some(Severity::Warning), EVERY),
    ("reserved-word", Some(Severity::Warning), POSTGRES),
    ("redundant-index", Some(Severity::Warning), EVERY),
    ("stale-reference", Some(Severity::Warning), EVERY),
    ("no-comment", Some(Severity::Info), EVERY),
    ("naming", None, EVERY),
];

/// The configured level of each rule: `lint: { rule: off | info | warning | error | { level: … } }`.
/// A rule that is not for this dialect is off, whatever the configuration says.
fn levels(config: &Config, dialect: Dialect) -> BTreeMap<&'static str, Option<Severity>> {
    let mut out: BTreeMap<&'static str, Option<Severity>> = RULES.iter().filter(|(.., dialects)| dialects.contains(&dialect)).map(|(rule, level, _)| (*rule, *level)).collect();
    let Some(serde_norway::Value::Mapping(m)) = config.other.get("lint") else { return out };
    for (k, v) in m {
        let Some(rule) = k.as_str().and_then(|k| out.keys().find(|r| **r == k)).copied() else { continue };
        let level = match v {
            serde_norway::Value::Mapping(inner) => inner.get("level").and_then(|l| l.as_str()).map(str::to_string),
            serde_norway::Value::Bool(false) => Some("off".into()),
            other => other.as_str().map(str::to_string),
        };
        let level = match level.as_deref() {
            Some("off") => None,
            Some("info") => Some(Severity::Info),
            Some("warning") => Some(Severity::Warning),
            Some("error") => Some(Severity::Error),
            _ => continue,
        };
        out.insert(rule, level);
    }
    out
}

/// `@lint-ignore <rule> [reason]` on the object.
fn ignored(annotations: &[Annotation], rule: &str) -> bool {
    annotations.iter().any(|a| a.key() == Some("lint-ignore") && a.value().split_whitespace().next() == Some(rule))
}

fn rank(s: Severity) -> u8 {
    match s {
        Severity::Info => 0,
        Severity::Warning => 1,
        Severity::Error => 2,
    }
}

fn is_snake(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit())
}

struct Out<'a> {
    levels: BTreeMap<&'static str, Option<Severity>>,
    files: &'a BTreeMap<QName, String>,
    issues: Vec<Issue>,
}

impl Out<'_> {
    fn push(&mut self, rule: &'static str, table: Option<&Table>, column: Option<&Column>, object: String, message: String, fix: Option<String>) {
        self.push_at_most(rule, Severity::Error, table, column, object, message, fix);
    }

    /// As `push`, but never above `max` (a guess is not an error).
    #[allow(clippy::too_many_arguments)]
    fn push_at_most(&mut self, rule: &'static str, max: Severity, table: Option<&Table>, column: Option<&Column>, object: String, message: String, fix: Option<String>) {
        let Some(Some(configured)) = self.levels.get(rule).copied() else { return };
        let severity = if rank(configured) > rank(max) { max } else { configured };
        if table.is_some_and(|t| ignored(&t.annotations, rule)) || column.is_some_and(|c| ignored(&c.annotations, rule)) {
            return;
        }
        let file = table.and_then(|t| self.files.get(&t.name).cloned());
        self.issues.push(Issue { severity, code: rule.into(), message, file, line: None, object: Some(object), fix });
    }
}

/// Every lint issue of the model.
pub fn lint(schema: &Schema, config: &Config) -> Vec<Issue> {
    let Ok(lang) = schema.dialect.compare_language() else { return vec![] };
    let mut out = Out { levels: levels(config, schema.dialect), files: &schema.table_sources, issues: vec![] };
    let of_kind = |kinds: &'static [&'static str]| schema.opaque.iter().filter(move |o| kinds.contains(&o.kind.as_str()));
    let user = UserTypes {
        names: of_kind(&["type", "view", "table"]).filter_map(|o| o.name.clone()).chain(schema.tables.keys().cloned()).collect(),
        domains: of_kind(&["type"]).filter_map(|o| Some((o.name.clone()?, lang.facts(&o.sql).domain_base.clone()?))).collect(),
        extensions: of_kind(&["extension"]).filter_map(|o| o.name.as_ref().map(|n| n.name.clone())).collect(),
    };
    let opaque_tables: BTreeSet<&QName> = schema.opaque.iter().filter(|o| o.kind == "table").filter_map(|o| o.name.as_ref()).collect();
    let partitions: BTreeSet<QName> = schema.opaque.iter().flat_map(|o| lang.facts(&o.sql).attached.clone()).collect();

    for (q, t) in &schema.tables {
        let tname = q.to_string();
        let col_obj = |c: &Column| format!("{tname}.{}", c.name);

        // Name rules: the table itself, then each column (reported on the column, so that
        // `@lint-ignore` on one column does not silence the others).
        for (name, what, column) in std::iter::once((&q.name, crate::lang::pick("tabella", "table"), None)).chain(t.columns.iter().map(|c| (&c.name, crate::lang::pick("colonna", "column"), Some(c)))) {
            let object = column.map(col_obj).unwrap_or_else(|| tname.clone());
            if let Some(message) = lang.long_name(name, Some(what)) {
                out.push("name-too-long", Some(t), column, object.clone(), message, None);
            }
            if lang.is_reserved(name) {
                out.push("reserved-word", Some(t), column, object.clone(), crate::tr!("{name} è una parola riservata: va sempre scritta tra virgolette", "{name} is a reserved word: it must always be written in quotes"), None);
            }
            if !is_snake(name) {
                out.push("naming", Some(t), column, object, crate::tr!("{name} non è in snake_case", "{name} is not in snake_case"), None);
            }
        }
        for name in t.constraints.iter().map(|c| &c.name).chain(t.indexes.iter().map(|i| &i.name)).chain(t.foreign_keys.iter().map(|f| &f.name)) {
            if let Some(message) = lang.long_name(name, None) {
                out.push("name-too-long", Some(t), None, tname.clone(), message, None);
            }
        }

        for c in &t.columns {
            if let Some(i) = lang.type_issue(&c.data_type, &user) {
                let max = if i.guess { Severity::Warning } else { Severity::Error };
                out.push_at_most("unknown-type", max, Some(t), Some(c), col_obj(c), i.message, i.fix);
            }
        }

        let partition = partitions.contains(q);
        if !partition && !t.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PrimaryKey { .. })) {
            out.push("no-primary-key", Some(t), None, tname.clone(), crate::lang::pick("Tabella senza chiave primaria", "Table without a primary key").into(), None);
        }
        if !partition && t.comment.is_none() {
            out.push("no-comment", Some(t), None, tname.clone(), crate::lang::pick("Tabella senza commento", "Table without a comment").into(), None);
        }

        // Leading columns of every index, primary key and UNIQUE: what an FK can use.
        let mut keys: Vec<&[String]> = t.indexes.iter().map(|i| i.columns.as_slice()).collect();
        for c in &t.constraints {
            if let ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } = &c.kind {
                keys.push(columns);
            }
        }
        for f in &t.foreign_keys {
            let fk_obj = format!("{tname}.{}", f.name);
            for col in f.columns.iter().filter(|c| !t.columns.iter().any(|x| x.name == **c)) {
                out.push("missing-reference", Some(t), None, fk_obj.clone(), crate::tr!("FK {}: la colonna {col} non esiste", "FK {}: the column {col} does not exist", f.name), None);
            }
            let target = schema.tables.get(&f.ref_table);
            match target {
                None if opaque_tables.contains(&f.ref_table) => {}
                None => out.push("missing-reference", Some(t), None, fk_obj.clone(), crate::tr!("FK {}: la tabella {} non esiste nel Progetto", "FK {}: the table {} does not exist in the Project", f.name, f.ref_table), None),
                Some(target) => {
                    for (col, rcol) in f.columns.iter().zip(&f.ref_columns) {
                        let (Some(a), Some(b)) = (t.columns.iter().find(|x| x.name == *col), target.columns.iter().find(|x| x.name == *rcol)) else {
                            if !target.columns.iter().any(|x| x.name == *rcol) {
                                out.push("missing-reference", Some(t), None, fk_obj.clone(), crate::tr!("FK {}: {}.{rcol} non esiste", "FK {}: {}.{rcol} does not exist", f.name, f.ref_table), None);
                            }
                            continue;
                        };
                        if lang.type_family(&a.data_type, &user) != lang.type_family(&b.data_type, &user) {
                            out.push(
                                "fk-type-mismatch",
                                Some(t),
                                Some(a),
                                col_obj(a),
                                crate::tr!("FK {}: {} è {} ma {}.{} è {}", "FK {}: {} is {} but {}.{} is {}", f.name, a.name, a.data_type, f.ref_table, b.name, b.data_type),
                                Some(b.data_type.clone()),
                            );
                        }
                    }
                }
            }
            if !keys.iter().any(|k| k.len() >= f.columns.len() && k[..f.columns.len()] == f.columns[..]) {
                out.push("fk-without-index", Some(t), None, fk_obj, crate::tr!("FK {}: nessun indice su ({}): join e cancellazioni lente", "FK {}: no index on ({}): slow joins and deletes", f.name, f.columns.join(", ")), None);
            }
        }

        // An index whose columns lead another index, or equal a key, adds nothing.
        for i in t.indexes.iter().filter(|i| !i.columns.is_empty() && lang.is_plain_index(i)) {
            let covered = t.indexes.iter().any(|o| o.name != i.name && lang.is_plain_index(o) && o.columns.len() > i.columns.len() && o.columns[..i.columns.len()] == i.columns[..])
                || t.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } if *columns == i.columns));
            if covered {
                out.push("redundant-index", Some(t), None, format!("{tname}.{}", i.name), crate::tr!("Indice {} ridondante: le sue colonne sono già indicizzate", "Redundant index {}: its columns are already indexed", i.name), None);
            }
        }
    }

    // Relation names are unique per schema in Postgres.
    let mut owners: BTreeMap<QName, Vec<String>> = BTreeMap::new();
    for (q, t) in &schema.tables {
        owners.entry(q.clone()).or_default().push(crate::tr!("tabella {q}", "table {q}"));
        for c in &t.constraints {
            if matches!(c.kind, ConstraintKind::PrimaryKey { .. } | ConstraintKind::Unique { .. }) {
                owners.entry(QName::new(&q.schema, &c.name)).or_default().push(crate::tr!("vincolo di {q}", "constraint of {q}"));
            }
        }
        for i in &t.indexes {
            owners.entry(QName::new(&q.schema, &i.name)).or_default().push(crate::tr!("indice di {q}", "index of {q}"));
        }
    }
    for o in schema.opaque.iter().filter(|o| matches!(o.kind.as_str(), "view" | "sequence") && crate::project::layout::stmt_rank(&o.sql) == 0) {
        if let Some(n) = &o.name {
            owners.entry(n.clone()).or_default().push(format!("{} {n}", o.kind));
        }
    }
    for (name, list) in owners.iter().filter(|(_, l)| l.len() > 1) {
        let table = list.iter().find_map(|l| l.rsplit(' ').next().and_then(|q| schema.tables.get(schema.named(q).next()?)));
        out.push("duplicate-name", table, None, name.to_string(), crate::tr!("Nome {name} usato da più oggetti: {}", "Name {name} used by more than one object: {}", list.join(", ")), None);
    }

    // Column names are unique per table (a hand edit can repeat one; Postgres refuses it).
    for (q, t) in &schema.tables {
        let mut seen = std::collections::BTreeSet::new();
        for c in t.columns.iter().filter(|c| !seen.insert(c.name.as_str())) {
            out.push("duplicate-name", Some(t), Some(c), format!("{q}.{}", c.name), crate::tr!("Colonna {} ripetuta in {q}", "Column {} repeated in {q}", c.name), None);
        }
    }

    // Views and triggers that still name a table under a name it had before (`@prior`).
    let priors: BTreeMap<QName, &QName> = schema
        .tables
        .iter()
        .flat_map(|(q, t)| t.annotations.iter().filter(|a| a.key() == Some("prior")).map(move |a| (QName::new(&q.schema, a.value()), q)))
        .collect();
    for o in schema.opaque.iter().filter(|o| matches!(o.kind.as_str(), "view" | "trigger" | "function")) {
        for r in &lang.facts(&o.sql).relations {
            // Only the old names can be stale, and one of them may be of another table by now.
            let old = priors.iter().find(|(p, _)| lang.same_name(p, r)).filter(|_| !schema.tables.keys().any(|t| lang.same_name(t, r)));
            if let Some((_, now)) = old {
                let obj = o.name.as_ref().map(|n| n.to_string()).unwrap_or_default();
                out.push("stale-reference", None, None, obj.clone(), crate::tr!("{} {obj} usa ancora {r}, ora {now}: va aggiornato a mano", "{} {obj} still uses {r}, now {now}: update it by hand", o.kind), Some(now.to_string()));
            }
        }
    }

    out.issues.sort_by(|a, b| (&a.object, &a.code, &a.message).cmp(&(&b.object, &b.code, &b.message)));
    out.issues.dedup();
    out.issues
}

/// Something that uses a table or a column.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// `fk-out`, `fk-in`, `index`, `check`, `trigger`, `view`, `function`, `diagram`.
    pub kind: String,
    /// The using object (`schema.table`, `schema.view`, a diagram path…).
    pub object: String,
    pub detail: String,
    /// False when found by text search only ("possible use").
    pub exact: bool,
}

/// Everything that uses `table` (or one of its columns).
pub fn usages(schema: &Schema, diagrams: &BTreeMap<String, Diagram>, table: &QName, column: Option<&str>) -> Vec<Usage> {
    let mut out = vec![];
    let Ok(lang) = schema.dialect.language() else { return out };
    let u = |kind: &str, object: String, detail: String, exact: bool| Usage { kind: kind.into(), object, detail, exact };
    let Some(t) = schema.tables.get(table) else { return out };
    let has = |cols: &[String]| column.is_none_or(|c| cols.iter().any(|x| x == c));
    for f in t.foreign_keys.iter().filter(|f| has(&f.columns)) {
        out.push(u("fk-out", f.ref_table.to_string(), format!("{} ({}) → {} ({})", f.name, f.columns.join(", "), f.ref_table, f.ref_columns.join(", ")), true));
    }
    for (q, other) in &schema.tables {
        for f in other.foreign_keys.iter().filter(|f| f.ref_table == *table && has(&f.ref_columns)) {
            out.push(u("fk-in", q.to_string(), format!("{} ({}) → ({})", f.name, f.columns.join(", "), f.ref_columns.join(", ")), true));
        }
    }
    for i in t.indexes.iter().filter(|i| column.is_none_or(|c| i.columns.iter().any(|x| x == c) || lang.index_uses_column(&i.definition, c))) {
        out.push(u("index", table.to_string(), i.name.clone(), true));
    }
    for c in &t.constraints {
        let uses = match &c.kind {
            ConstraintKind::Check { expr } => column.is_none_or(|col| lang.expr_uses_column(expr, col)),
            ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } => has(columns),
        };
        if uses {
            out.push(u("check", table.to_string(), c.name.clone(), true));
        }
    }
    let word = |sql: &str, w: &str| {
        let lower = sql.to_lowercase();
        let w = w.to_lowercase();
        lower.match_indices(&w).any(|(i, _)| {
            let before = lower[..i].chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            let after = lower[i + w.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            before && after
        })
    };
    // One entry per object: OWNER/COMMENT statements of a view are not uses (triggers rank after
    // CREATE TABLE, so they are kept whatever their rank).
    for o in schema.opaque.iter().filter(|o| o.kind == "trigger" || crate::project::layout::stmt_rank(&o.sql) == 0) {
        let name = o.name.as_ref().map(|n| n.to_string()).unwrap_or_default();
        match o.kind.as_str() {
            "trigger" if o.name.as_ref() == Some(table) && column.is_none_or(|c| word(&o.sql, c)) => out.push(u("trigger", table.to_string(), o.sql.lines().next().unwrap_or("").to_string(), column.is_none())),
            "view" if lang.facts(&o.sql).relations.iter().any(|r| lang.same_name(r, table)) => {
                // Columns of a view are only found by text: exact for the table, possible for a column.
                if column.is_none_or(|c| word(&o.sql, c)) {
                    out.push(u("view", name, String::new(), column.is_none()));
                }
            }
            "function" | "other" if word(&o.sql, &table.name) && column.is_none_or(|c| word(&o.sql, c)) => out.push(u("function", name, String::new(), false)),
            _ => {}
        }
    }
    let key = table.to_string();
    for (path, d) in diagrams {
        if d.entities.iter().any(|e| e.table == key) {
            out.push(u("diagram", path.clone(), d.name.clone(), true));
        }
    }
    out
}
