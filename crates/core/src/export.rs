//! Documentation export (SPEC §8.1): the Project reduced to what a reader may see, and the single
//! HTML file that embeds it. The page template is built from `app/` and handed in by the caller.
//!
//! Only structure, comments and diagram layout leave the Project. Annotations (`@flag`, `@note`,
//! `@ai`, …), table owners, AI marks, environments, datasources and `.open-schema/` never do.

use crate::lint::{usages, Usage};
use crate::model::Table;
use crate::project::{Diagram, Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Where the template has its data script: `render` fills it, and refuses a template without
/// exactly one such place.
pub const DATA_SLOT: &str = r#"<script id="os-data" type="application/json"></script>"#;

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportDoc {
    pub name: String,
    /// The language of the page: the one chosen by who exports it.
    pub lang: String,
    pub tables: Vec<Table>,
    pub diagrams: BTreeMap<String, Diagram>,
    /// Views that use a table (`schema.table` → view names), for the page's "Relazioni".
    pub views: BTreeMap<String, Vec<String>>,
    /// Set when the page is one diagram with the documentation of its tables (the diagram's path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub single: Option<String>,
    /// The database has no schemas: names are shown without one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub plain_names: bool,
}

/// The Project as the export shows it.
pub fn doc(p: &Project) -> ExportDoc {
    let mut tables: Vec<Table> = p.schema.tables.values().cloned().collect();
    for t in &mut tables {
        t.owner = None;
        t.annotations.clear();
        t.columns.iter_mut().for_each(|c| c.annotations.clear());
        t.constraints.iter_mut().for_each(|c| c.annotations.clear());
        t.foreign_keys.iter_mut().for_each(|c| c.annotations.clear());
        t.indexes.iter_mut().for_each(|c| c.annotations.clear());
    }
    let diagrams = p
        .diagrams
        .iter()
        .map(|(path, d)| {
            let mut d = d.clone();
            d.ai = None;
            d.other.clear();
            d.entities.iter_mut().for_each(|e| e.ai = None);
            d.areas.iter_mut().for_each(|a| a.ai = None);
            d.notes.iter_mut().for_each(|n| n.ai = None);
            (path.clone(), d)
        })
        .collect();
    let mut views = BTreeMap::new();
    for t in &tables {
        let names: Vec<String> = usages(&p.schema, &p.diagrams, &t.name, None).into_iter().filter(|u: &Usage| u.kind == "view").map(|u| u.object).collect();
        if !names.is_empty() {
            views.insert(t.name.to_string(), names);
        }
    }
    ExportDoc { name: p.config.name.clone(), lang: crate::lang::current().code().into(), tables, diagrams, views, single: None, plain_names: p.schema.dialect.capabilities().is_ok_and(|c| !c.schemas) }
}

/// The export reduced to one diagram and the tables it shows. The main diagram without a file
/// shows every table.
pub fn doc_of_diagram(p: &Project, path: &str) -> Result<ExportDoc, String> {
    let mut d = doc(p);
    match d.diagrams.get(path).cloned() {
        Some(diagram) => {
            let shown: std::collections::BTreeSet<String> = diagram.entities.iter().map(|e| e.table.clone()).collect();
            d.tables.retain(|t| shown.contains(&t.name.to_string()));
            d.views.retain(|k, _| shown.contains(k));
            d.diagrams = BTreeMap::from([(path.to_string(), diagram)]);
        }
        None if path == "diagrams/main.yaml" => d.diagrams.clear(),
        None => return Err(crate::tr!("Diagramma {path} inesistente", "Diagram {path} does not exist")),
    }
    d.single = Some(path.to_string());
    Ok(d)
}

/// JSON that cannot end a `<script>` element or HTML comment: `<`, `>`, `&` and the two line
/// separators JavaScript treats as newlines become `\uXXXX` escapes, which JSON reads back unchanged.
pub fn embed_json(doc: &ExportDoc) -> String {
    let json = serde_json::to_string(doc).expect("the export is always serializable");
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// The template with the Project in its data slot.
pub fn render(template: &str, doc: &ExportDoc) -> Result<String, String> {
    let (before, after) = template.split_once(DATA_SLOT).ok_or(crate::lang::pick("Template di esportazione senza il punto dei dati", "Export template without the slot for the data"))?;
    if after.contains(DATA_SLOT) {
        return Err(crate::lang::pick("Template di esportazione con più punti dei dati", "Export template with more than one slot for the data").into());
    }
    let json = embed_json(doc);
    Ok(format!("{before}{}{json}</script>{after}", DATA_SLOT.trim_end_matches("</script>")))
}
