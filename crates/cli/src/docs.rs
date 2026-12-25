//! `open-schema docs`: the Project's documentation as one offline HTML file (SPEC §8.1).

use open_schema_core::export;
use open_schema_core::project::Project;

/// The page template built from `app/` (a stub when this build was made without it).
pub const TEMPLATE: &str = include_str!(concat!(env!("OUT_DIR"), "/export-template.html"));
pub const TEMPLATE_BUILT: bool = option_env!("OPEN_SCHEMA_TEMPLATE_BUILT").is_some();

/// The HTML file for a Project.
pub fn html(p: &Project) -> Result<String, String> {
    if !TEMPLATE_BUILT {
        return Err(open_schema_core::lang::pick("Questa build non include il template della documentazione (npm run build:export in app/)", "This build does not include the documentation template (npm run build:export in app/)").into());
    }
    export::render(TEMPLATE, &export::doc(p))
}

/// The HTML file for one diagram (explorable) with the documentation of its tables.
pub fn html_of_diagram(p: &Project, path: &str) -> Result<String, String> {
    if !TEMPLATE_BUILT {
        return Err(open_schema_core::lang::pick("Questa build non include il template della documentazione (npm run build:export in app/)", "This build does not include the documentation template (npm run build:export in app/)").into());
    }
    export::render(TEMPLATE, &export::doc_of_diagram(p, path)?)
}

/// Writes the HTML file; returns its size in bytes.
pub fn write(p: &Project, out: &std::path::Path) -> Result<usize, String> {
    let html = html(p)?;
    std::fs::write(out, &html).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(html.len())
}
