//! The documentation export: what leaves the Project, and that a hostile name or comment can never
//! become markup or script in the single HTML file.
use open_schema_core::export::{doc, doc_of_diagram, embed_json, render, DATA_SLOT};
use open_schema_core::project::Project;
use std::fs;

const TEMPLATE: &str = concat!("<!doctype html><title>t</title>", r#"<script id="os-data" type="application/json"></script>"#, "<script>/* app */</script>");

fn project(sql: &str, diagram: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir_all(r.join("schema/public")).unwrap();
    fs::create_dir_all(r.join("diagrams")).unwrap();
    fs::write(r.join("open-schema.yaml"), "name: shop\nenvironments:\n- {name: prod, protected: true}\ndatasources:\n  prod: {url: 'postgres://u:secret-pw@h/db'}\n").unwrap();
    fs::write(r.join("schema/public/t.sql"), sql).unwrap();
    fs::write(r.join("diagrams/main.yaml"), diagram).unwrap();
    let p = Project::open(r).unwrap();
    (dir, p)
}

#[test]
fn annotations_owners_marks_and_config_never_leave() {
    let (_d, p) = project(
        "-- @flag blue\n-- @note private thought\n-- @ai mcp:claude 2026-01-01T00:00:00Z\nCREATE TABLE public.t (\n  -- @flag col\n  id bigint NOT NULL,\n  CONSTRAINT t_pk PRIMARY KEY (id)\n);\nALTER TABLE public.t OWNER TO secret_owner;\nCOMMENT ON TABLE public.t IS 'visible comment';\nCREATE VIEW public.v AS SELECT id FROM public.t;\n",
        "diagram: Main\nai: {from: 'mcp:claude', at: '2026-01-01T00:00:00Z'}\nentities:\n- {ref: public.t, x: 1, y: 2, ai: {from: esterna, at: '2026-01-01T00:00:00Z'}}\nsecret_key: hidden\n",
    );
    assert!(p.config.environments.len() == 1);
    let d = doc(&p);
    let html = render(TEMPLATE, &d).unwrap();
    for banned in ["@flag", "@note", "@ai", "mcp:claude", "esterna", "secret_owner", "secret-pw", "datasource", "prod", "secret_key", "hidden"] {
        assert!(!html.contains(banned), "{banned} leaked");
    }
    assert!(html.contains("visible comment"));
    assert_eq!(d.views["public.t"], ["public.v"]);
    assert_eq!(d.diagrams["diagrams/main.yaml"].entities[0].x, 1);
}

const HOSTILE: [&str; 6] = ["</script><img src=x onerror=alert(1)>", "<!-- <script>", "{{constructor.constructor('x')()}}", "${alert(1)}", "a\u{2028}b\u{2029}c", "&amp; '\" \\"];

#[test]
fn hostile_text_cannot_close_the_script_or_open_markup() {
    for (i, text) in HOSTILE.iter().enumerate() {
        let quoted = text.replace('\'', "''");
        let (_d, p) = project(&format!("CREATE TABLE public.t (id bigint);\nCOMMENT ON TABLE public.t IS '{quoted}';\nCOMMENT ON COLUMN public.t.id IS '{quoted}';\n"), &format!("diagram: Main\nnotes:\n- {{text: {}, x: 0, y: 0}}\n", serde_json::to_string(text).unwrap()));
        let d = doc(&p);
        assert_eq!(d.tables[0].comment.as_deref(), Some(*text), "case {i}: the text itself is kept");
        let html = render(TEMPLATE, &d).unwrap();
        // The only `<` and `>` in the page are the template's own: the data holds none.
        let data = html.split_once(DATA_SLOT.trim_end_matches("</script>")).unwrap().1.split_once("</script>").unwrap().0;
        assert!(!data.contains(['<', '>', '&', '\u{2028}', '\u{2029}']), "case {i}: {data}");
        assert_eq!(html.matches("</script>").count(), 2, "case {i}: only the template's scripts");
        // …and JSON reads it back exactly.
        let back: serde_json::Value = serde_json::from_str(data).unwrap();
        assert_eq!(back["tables"][0]["comment"].as_str(), Some(*text));
        assert_eq!(back["diagrams"]["diagrams/main.yaml"]["notes"][0]["text"].as_str(), Some(*text));
    }
}

#[test]
fn a_hostile_name_is_escaped_too() {
    let (_d, p) = project("CREATE TABLE public.\"</script><b>\" (id bigint);\n", "diagram: Main\n");
    let html = render(TEMPLATE, &doc(&p)).unwrap();
    assert_eq!(html.matches("</script>").count(), 2);
    assert!(embed_json(&doc(&p)).contains("\\u003c/script\\u003e"));
}

#[test]
fn the_template_must_have_exactly_one_data_slot() {
    let (_d, p) = project("CREATE TABLE public.t (id bigint);\n", "diagram: Main\n");
    let d = doc(&p);
    assert!(render("<html></html>", &d).is_err());
    assert!(render(&format!("{DATA_SLOT}{DATA_SLOT}"), &d).is_err());
    let ok = render(&format!("a{DATA_SLOT}b"), &d).unwrap();
    assert!(ok.starts_with("a<script id=\"os-data\" type=\"application/json\">{") && ok.ends_with("}</script>b"));
}

#[test]
fn one_diagram_keeps_only_its_tables_and_nothing_private() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir_all(r.join("schema/public")).unwrap();
    fs::create_dir_all(r.join("diagrams")).unwrap();
    fs::write(r.join("open-schema.yaml"), "name: shop\n").unwrap();
    fs::write(r.join("schema/public/t.sql"), "CREATE TABLE public.a (id int);\nCREATE TABLE public.b (id int);\nCREATE TABLE public.c (id int);\n").unwrap();
    fs::write(r.join("diagrams/main.yaml"), "diagram: Main\nentities:\n- {ref: public.a, x: 0, y: 0}\n- {ref: public.b, x: 9, y: 9}\n").unwrap();
    fs::write(r.join("diagrams/two.yaml"), "diagram: Two\nentities:\n- {ref: public.b, x: 5, y: 5, ai: {from: 'mcp:claude', at: '2026-01-01T00:00:00Z'}}\n").unwrap();
    let p = Project::open(r).unwrap();
    let d = doc_of_diagram(&p, "diagrams/two.yaml").unwrap();
    assert_eq!(d.tables.iter().map(|t| t.name.to_string()).collect::<Vec<_>>(), ["public.b"]);
    assert_eq!(d.diagrams.keys().collect::<Vec<_>>(), ["diagrams/two.yaml"]);
    assert_eq!(d.single.as_deref(), Some("diagrams/two.yaml"));
    assert!(!render(TEMPLATE, &d).unwrap().contains("mcp:claude"));
    // No main file: the main diagram shows every table; an unknown path is an error.
    fs::remove_file(r.join("diagrams/main.yaml")).unwrap();
    let p = Project::open(r).unwrap();
    assert_eq!(doc_of_diagram(&p, "diagrams/main.yaml").unwrap().tables.len(), 3);
    assert!(doc_of_diagram(&p, "diagrams/none.yaml").is_err());
    assert!(doc(&p).single.is_none());
}
