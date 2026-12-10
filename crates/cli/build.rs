//! Embeds the documentation template built by `npm run build:export` in `app/`. Without it (a plain
//! `cargo build` of a fresh checkout) a stub is embedded and `docs` says the build lacks the template.
use std::path::Path;

const STUB: &str = r#"<!doctype html><meta charset="utf-8"><title>open-schema</title><script id="os-data" type="application/json"></script><p>Template non incluso in questa build.</p>"#;

fn main() {
    let built = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../app/dist-export/export.html");
    println!("cargo:rerun-if-changed={}", built.display());
    let text = std::fs::read_to_string(&built).ok();
    if text.is_some() {
        println!("cargo:rustc-env=OPEN_SCHEMA_TEMPLATE_BUILT=1");
    }
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("export-template.html");
    std::fs::write(out, text.as_deref().unwrap_or(STUB)).unwrap();
}
