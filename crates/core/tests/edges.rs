//! Small edge cases across modules.
use open_schema_core::model::*;
use open_schema_core::project::diagram::{Area, Color, Entity, Note, Show};
use open_schema_core::project::layout::{decode, render_schema};
use open_schema_core::project::{Diagram, Project};
use open_schema_core::sql::pg::{normalize_type, quote_ident};
use open_schema_core::sql::rewrite::{canonical_expr, canonical_type};
use std::collections::BTreeSet;

#[test]
fn diagram_show_modes_colors_and_escapes() {
    for (show, word) in [(Show::Keys, "keys"), (Show::Names, "names")] {
        let mut d = Diagram::new("D");
        d.show = show;
        d.areas.push(Area { ai: None, name: "a\\b\tc\rd".into(), color: Some(Color("#000000".into())), tables: vec![] });
        d.notes.push(Note { ai: None, text: "x\u{1}".into(), x: 0, y: 0, color: Some(Color("#ffffff".into())), attach: None });
        let y = d.to_yaml();
        assert!(y.contains(&format!("show: {word}")));
        assert_eq!(Diagram::parse(&y).unwrap(), d, "{y}");
    }
    assert!(Diagram::parse("diagram: x\nentities:\n  - { ref: a.b, x: 0, y: 0, color: [1] }\n").is_err());
    let e = Entity { ai: None, table: "a.b".into(), x: 0, y: 0, color: Some(Color("#abcdef".into())), columns: None };
    let mut d = Diagram::new("D");
    d.entities.push(e);
    assert!(d.to_yaml().contains("color: \"#abcdef\""));
}

#[test]
fn types_names_and_expressions_edges() {
    assert_eq!(normalize_type("time with time zone"), "timetz");
    assert_eq!(normalize_type("time(3) with time zone"), "timetz(3)");
    assert_eq!(quote_ident(""), "\"\"");
    assert_eq!(quote_ident("a\0b"), "\"a\0b\"", "unscannable input is quoted, not passed to the scanner as a plain name");
    assert!(canonical_type("int DEFAULT 1").is_err());
    assert!(canonical_type("int, b int").is_err());
    assert!(canonical_expr("1 AS x").is_err());
    assert!(canonical_expr("").is_err());
    assert_eq!(Annotation::new("@").value(), "");
    assert_eq!(decode("%zz"), None);
}

#[test]
fn many_case_collisions_get_increasing_suffixes() {
    let mut schema = Schema::default();
    for n in ["User", "user", "USER"] {
        schema.tables.insert(QName::new("public", n), Table::new(QName::new("public", n)));
    }
    let files: BTreeSet<String> = render_schema(&schema, &BTreeSet::new()).into_keys().collect();
    assert_eq!(files, ["schema/public/USER.sql", "schema/public/User~2.sql", "schema/public/user~3.sql"].map(String::from).into());
}

#[test]
fn functions_in_defaults_are_created_before_tables_even_when_unused_ones_exist() {
    let (stmts, _) = open_schema_core::sql::parse_file(
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$; CREATE FUNCTION g() RETURNS int LANGUAGE sql AS $$ SELECT 2 $$; CREATE TABLE t (a int DEFAULT f());",
    )
    .unwrap();
    let (schema, _) = open_schema_core::sql::assemble(vec![("x.sql".into(), stmts)]);
    let s = open_schema_core::ddl::full_script(&schema).unwrap().join("\n");
    assert!(s.find("FUNCTION f()").unwrap() < s.find("CREATE TABLE").unwrap());
    assert!(s.find("FUNCTION g()").unwrap() > s.find("CREATE TABLE").unwrap());
}

#[test]
fn a_project_without_schema_or_diagrams_folders_opens() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("open-schema.yaml"), "name: bare\n").unwrap();
    let p = Project::open(dir.path()).unwrap();
    assert!(p.schema.tables.is_empty() && p.diagrams.is_empty());
    assert!(Project::open(dir.path().join("missing")).is_err());
}

#[test]
fn unknown_diagram_keys_survive_a_rewrite() {
    let src = "diagram: D\nlayers:\n  - { name: x, visible: false }\nzoom_hint: 2\n";
    let d = Diagram::parse(src).unwrap();
    let out = d.to_yaml();
    assert_eq!(Diagram::parse(&out).unwrap(), d, "{out}");
    assert!(out.contains("zoom_hint: 2") && out.contains("layers:"));
}

#[test]
fn only_control_characters_are_escaped_in_quoted_yaml() {
    let mut d = Diagram::new("D");
    d.notes.push(Note { ai: None, text: "a b\u{1f}".into(), x: 0, y: 0, color: None, attach: None });
    let y = d.to_yaml();
    assert!(y.contains(r#""a b\u001f""#), "{y}");
}

#[test]
fn opaque_tables_get_their_own_file_unless_it_is_blocked() {
    let mut schema = Schema::default();
    let o = |kind: &str, name: &str, sql: &str| Opaque { kind: kind.into(), name: Some(QName::new("public", name)), sql: sql.into(), annotations: vec![], source: Some("schema/dump.sql".into()) };
    schema.opaque.push(o("table", "log", "CREATE TABLE public.log (id int) PARTITION BY RANGE (id)"));
    schema.opaque.push(o("table-part", "log", "ALTER TABLE public.log OWNER TO x"));
    schema.opaque.push(o("view", "v", "CREATE VIEW public.v AS SELECT 1"));
    let files = render_schema(&schema, &BTreeSet::new());
    assert_eq!(files.keys().collect::<Vec<_>>(), ["schema/public/log.sql", "schema/public/views/v.sql"]);
    assert!(files["schema/public/log.sql"].contains("OWNER TO x"));
    let blocked = BTreeSet::from(["schema/public/views/v.sql".to_string()]);
    let files = render_schema(&schema, &blocked);
    assert_eq!(files.keys().collect::<Vec<_>>(), ["schema/dump.sql", "schema/public/log.sql"]);
}

#[test]
fn file_names_decode() {
    assert_eq!(decode("a%41b").as_deref(), Some("aAb"));
    assert_eq!(decode("%4"), None);
}
