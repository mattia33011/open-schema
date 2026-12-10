//! The documentation export at the SPEC §12 limit: 500 tables / 8,000 columns stay within 3 MB, and
//! hostile model text does not add a script to the real page.
use open_schema_cli::docs;
use open_schema_core::project::Project;
use std::fmt::Write;
use std::fs;

fn big(tables: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::create_dir_all(r.join("schema/public")).unwrap();
    fs::create_dir_all(r.join("diagrams")).unwrap();
    fs::write(r.join("open-schema.yaml"), "name: big\n").unwrap();
    let mut diagram = String::from("diagram: Tutte\nentities:\n");
    for i in 0..tables {
        let mut sql = format!("CREATE TABLE public.table_{i} (\n    id bigint NOT NULL,\n");
        for j in 0..15 {
            writeln!(sql, "    column_{j} {},", if j % 3 == 0 { "integer" } else { "text" }).unwrap();
        }
        sql.push_str("    CONSTRAINT pk PRIMARY KEY (id)\n);\n");
        if i > 0 {
            writeln!(sql, "ALTER TABLE ONLY public.table_{i} ADD CONSTRAINT fk_{i} FOREIGN KEY (column_0) REFERENCES public.table_{}(id);", i / 3).unwrap();
        }
        writeln!(sql, "COMMENT ON TABLE public.table_{i} IS 'Table number {i} with a comment that documents it';").unwrap();
        fs::write(r.join(format!("schema/public/table_{i}.sql")), sql).unwrap();
        writeln!(diagram, "- {{ref: public.table_{i}, x: {}, y: {}}}", (i % 25) * 300, (i / 25) * 400).unwrap();
    }
    fs::write(r.join("diagrams/main.yaml"), diagram).unwrap();
    dir
}

#[test]
fn five_hundred_tables_fit_in_three_megabytes() {
    let dir = big(500);
    let p = Project::open(dir.path()).unwrap();
    assert_eq!(p.schema.tables.len(), 500);
    let json = open_schema_core::export::embed_json(&open_schema_core::export::doc(&p));
    println!("data: {} KB", json.len() / 1024);
    assert!(json.len() < 2_300_000, "{} bytes of data", json.len());
    if docs::TEMPLATE_BUILT {
        let html = docs::html(&p).unwrap();
        println!("file: {} KB", html.len() / 1024);
        assert!(html.len() <= 3_000_000, "{} bytes", html.len());
    }
}

#[test]
fn hostile_text_adds_no_script_to_the_real_page() {
    if !docs::TEMPLATE_BUILT {
        return;
    }
    let dir = big(1);
    fs::write(dir.path().join("schema/public/table_0.sql"), "CREATE TABLE public.table_0 (id bigint);\nCOMMENT ON TABLE public.table_0 IS '</script><script>alert(1)</script><!--';\n").unwrap();
    let p = Project::open(dir.path()).unwrap();
    let clean = docs::html(&Project::open(big(1).path()).unwrap()).unwrap();
    let html = docs::html(&p).unwrap();
    assert_eq!(html.matches("<script").count(), clean.matches("<script").count());
    assert_eq!(html.matches("</script>").count(), clean.matches("</script>").count());
}
