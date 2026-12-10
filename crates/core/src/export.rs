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
    pub tables: Vec<Table>,
    pub diagrams: BTreeMap<String, Diagram>,
    /// Views that use a table (`schema.table` → view names), for the page's "Relazioni".
    pub views: BTreeMap<String, Vec<String>>,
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
    ExportDoc { name: p.config.name.clone(), tables, diagrams, views }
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
    let (before, after) = template.split_once(DATA_SLOT).ok_or("Template di esportazione senza il punto dei dati")?;
    if after.contains(DATA_SLOT) {
        return Err("Template di esportazione con più punti dei dati".into());
    }
    let json = embed_json(doc);
    Ok(format!("{before}{}{json}</script>{after}", DATA_SLOT.trim_end_matches("</script>")))
}
