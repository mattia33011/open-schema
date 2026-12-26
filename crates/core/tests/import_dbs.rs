//! `.dbs` import (SPEC §3.5) on the synthetic fixture `fixtures/dbs/shop.dbs` and hostile inputs.
use open_schema_core::import::dbs::{import_dbs, read_dbs};
use open_schema_core::import::{Level, ReportItem};
use open_schema_core::model::Severity;
use open_schema_core::project::Project;
use std::fs;
use std::path::Path;

fn fixture() -> String {
    fs::read_to_string(format!("{}/../../fixtures/dbs/shop.dbs", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn files(root: &Path) -> Vec<String> {
    fn walk(root: &Path, d: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out)
            } else {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
            }
        }
    }
    let mut out = vec![];
    walk(root, root, &mut out);
    out.sort();
    out
}

fn read(root: &Path, f: &str) -> String {
    fs::read_to_string(root.join(f)).unwrap()
}

fn has(report: &[ReportItem], level: Level, object: &str, message: &str) -> bool {
    report.iter().any(|i| i.level == level && i.object == object && i.message.contains(message))
}

/// A minimal model around one table body.
fn model(schema_body: &str) -> String {
    format!(r#"<project name="t" database="PostgreSQL"><schema name="s">{schema_body}</schema></project>"#)
}

#[test]
fn the_fixture_becomes_a_canonical_project() {
    let dir = tempfile::tempdir().unwrap();
    let r = import_dbs(&fixture(), dir.path()).unwrap();
    let root = dir.path();
    assert_eq!(
        files(root),
        [
            "diagrams/old-layout.yaml",
            "diagrams/sales-stock/overview-2.yaml",
            "diagrams/sales-stock/overview.scripts/%2E%2E%2F%2E%2E%2Fescape.sql",
            "diagrams/sales-stock/overview.yaml",
            "open-schema.yaml",
            "schema/_extensions.sql",
            "schema/store/_schema.sql",
            "schema/store/functions/touch.sql",
            "schema/store/order.sql",
            "schema/store/product.sql",
            "schema/store/types/kind.sql",
            "schema/store/views/cheap.sql",
        ]
    );
    assert!(read(root, "open-schema.yaml").starts_with("name: shop\n"));
    let product = read(root, "schema/store/product.sql");
    for want in [
        "-- @prior item\nCREATE TABLE store.product (",
        "  id bigint GENERATED ALWAYS AS IDENTITY NOT NULL,",
        "  -- @prior sku\n  code varchar(20) COLLATE \"C\" NOT NULL,",
        "  price numeric(10,2) DEFAULT 0 NOT NULL,",
        "  weight numeric(8),",
        "  -- @flag red\n  kind store.kind,",
        "  tags text[],",
        "CONSTRAINT product_code_key UNIQUE NULLS NOT DISTINCT (code)",
        "CONSTRAINT product_price_check CHECK (price IS NULL OR price >= 0)",
        "CREATE INDEX product_code_lower_idx ON store.product (lower(code)) WHERE active = true;",
        "CREATE INDEX product_price_idx ON store.product (price DESC) INCLUDE (code);",
        "CREATE INDEX product_tags_idx ON store.product USING gin (tags);",
        "COMMENT ON COLUMN store.product.code IS 'Public code, it''s unique';",
        "IS 'Free attributes\n\nJSON fields: color string, fragile boolean';",
        "ALTER TABLE store.product OWNER TO shop_owner;",
        "CHECK ((weight > 0)) NOT VALID;",
        "CREATE TRIGGER product_touch BEFORE UPDATE ON store.product",
    ] {
        assert!(product.contains(want), "{want}\n---\n{product}");
    }
    assert!(!product.contains("lower(code) text"), "functional columns are not columns");
    assert_eq!(product.matches("product_code_lower_idx").count(), 1);
    let order = read(root, "schema/store/order.sql");
    assert!(order.contains("CREATE TABLE store.\"order\" ("));
    assert!(order.contains("-- @pre-script select 1"));
    assert!(order.contains("REFERENCES store.product (id) ON DELETE CASCADE;"));
    assert_eq!(order.matches("order_product_fkey").count(), 1);
    assert!(order.contains("EXCLUDE USING gist (product_id WITH =, valid WITH &&);"));
    assert_eq!(read(root, "schema/_extensions.sql"), "CREATE EXTENSION IF NOT EXISTS btree_gist;\n\nCREATE EXTENSION IF NOT EXISTS pg_trgm;\n");
    assert!(read(root, "schema/store/_schema.sql").contains("CREATE SEQUENCE store.order_id_seq AS bigint START WITH 1 INCREMENT BY 1;"));
    assert_eq!(read(root, "schema/store/types/kind.sql"), "CREATE TYPE store.kind AS ENUM ('food','tool');\n");
    assert_eq!(read(root, "schema/store/views/cheap.sql"), "CREATE VIEW store.cheap AS SELECT id, code FROM store.product WHERE price < 10;\n");
    assert!(!files(root).iter().any(|f| f.contains("similarity")), "extension functions come with the extension");

    let overview = read(root, "diagrams/sales-stock/overview.yaml");
    assert!(overview.contains("  - { ref: store.product, x: 40, y: 60, color: \"#bed3f4\", columns: [id, code] }"), "{overview}");
    assert!(overview.contains("{ text: Check the code length, x: 300, y: 20, attach: store.product }"));
    assert!(overview.contains("{ text: Orders are kept 10 years, x: 10, y: 400, color: \"#ff0000\" }"));
    let old = read(root, "diagrams/old-layout.yaml");
    assert!(old.contains("{ name: Catalog, color: \"#4fc48d\", tables: [store.product] }") && old.contains("Layout from an older version"));

    for (level, object, msg) in [
        (Level::Lost, "store.product product_partition", "PARTITION"),
        (Level::Info, "store.product product_code_lower_idx", "duplicated"),
        (Level::Info, "store.order order_product_fkey", "duplicated"),
        (Level::Info, "store.gtrgm", "without a script"),
        (Level::Lost, "store.r", "rule"),
        (Level::Info, "pg_catalog", "system"),
        (Level::Info, "Overview: product", "callout without text"),
        (Level::Lost, "Overview: ghost", "without a position"),
        (Level::Info, "", "Synthetic model"),
    ] {
        assert!(has(&r.report, level, object, msg), "{level:?} {object} {msg}: {:#?}", r.report);
    }
    assert!(r.issues.iter().all(|i| i.severity != Severity::Error), "{:?}", r.issues);

    // Reimport: opening and saving again changes nothing, and a second import gives the same files.
    let again = Project::open(root).unwrap().save().unwrap();
    assert!(again.written.is_empty() && again.deleted.is_empty(), "{again:?}");
    let dir2 = tempfile::tempdir().unwrap();
    import_dbs(&fixture(), dir2.path()).unwrap();
    for f in files(root) {
        assert_eq!(read(root, &f), read(dir2.path(), &f), "{f}");
    }
}

#[test]
fn import_needs_an_empty_folder() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("schema")).unwrap();
    fs::write(dir.path().join("schema/legacy.sql"), "-- my notes\nCREATE TABLE public.foo (id int);").unwrap();
    assert!(import_dbs(&fixture(), dir.path()).unwrap_err().contains("is not empty"));
    assert_eq!(read(dir.path(), "schema/legacy.sql"), "-- my notes\nCREATE TABLE public.foo (id int);");
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "x").unwrap();
    assert!(import_dbs(&fixture(), dir.path()).unwrap_err().contains("is not empty"));
    // Hidden entries (a git repository) are fine.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".git")).unwrap();
    import_dbs(&fixture(), dir.path()).unwrap();
    // A folder that does not exist yet is created.
    let dir = tempfile::tempdir().unwrap();
    import_dbs(&fixture(), &dir.path().join("new")).unwrap();
}

#[test]
fn only_postgres_models_and_plain_xml() {
    assert!(read_dbs(r#"<project name="c" database="Cassandra"/>"#).unwrap_err().contains("Cassandra"));
    assert!(read_dbs("<model/>").unwrap_err().contains("<project>"));
    assert!(read_dbs("<project").is_err());
    let laughs = r#"<?xml version="1.0"?><!DOCTYPE p [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><project name="&b;" database="PostgreSQL"/>"#;
    assert!(read_dbs(laughs).is_err(), "DTDs are refused");
}

#[test]
fn text_from_the_model_cannot_add_statements() {
    let hostile = [
        r#"<table name="t"><column name="a" type="int"><defo>1); DROP TABLE victim; --</defo></column></table>"#,
        r#"<table name="t"><column name="a" type="int"/><constraint name="c" type="CHECK" options=""><string>a > 0)); DROP TABLE victim; --</string></constraint></table>"#,
        r#"<table name="t"><column name="a" type="int"/><index name="i" unique="NORMAL" options="; DROP TABLE victim"><column name="a"/></index></table>"#,
        r#"<table name="t"><column name="a" type="int"/><index name="i" unique="NORMAL"><column name="a" options="); DROP TABLE victim; --"/></index></table>"#,
        r#"<view name="v"><view_script>CREATE VIEW ${name} AS SELECT 1; DROP TABLE victim</view_script></view>"#,
        r#"<function name="f"><string>DROP TABLE victim</string></function>"#,
        r#"<trigger name="tr" table="t"><string>DROP TABLE victim</string></trigger>"#,
        r#"<udt name="u"><udt_script>CREATE DOMAIN ${name} int; DROP TABLE victim</udt_script></udt>"#,
        r#"<sequence name="q" options="START 1; DROP TABLE victim"/>"#,
        r#"<table name="t"><column name="a" type="int"/></table><table name="u"><column name="a" type="int"/><index name="i" unique="NORMAL" options="WHERE true; ALTER TABLE s.t ADD COLUMN x int"><column name="a"/></index></table>"#,
    ];
    for body in hostile {
        let m = read_dbs(&model(body)).unwrap();
        let all: String = m.files.values().cloned().collect();
        assert!(!all.contains("DROP TABLE") && !all.contains("ADD COLUMN x"), "{body}\n{all}");
        assert!(m.report.iter().any(|i| i.level == Level::Lost), "{body}: {:?}", m.report);
    }
    // Names are quoted, never spliced.
    let m = read_dbs(&model(r#"<table name="x&quot;; DROP TABLE victim; --"><column name="a" type="int"/></table>"#)).unwrap();
    assert!(m.files.values().any(|f| f.contains(r#"CREATE TABLE s."x""; DROP TABLE victim; --" ("#)), "{:?}", m.files);
}

#[test]
fn smaller_conversions() {
    let m = read_dbs(&model(
        r#"<table name="t">
            <column name="a" type="int"><column_options>DEFERRABLE</column_options></column>
            <column name="b" type="varchar"/>
            <column name="c" type="char" length="3"/>
            <column name="d" type="date" length="0"/>
            <fk name="f1" to_schema="s" to_table="t" delete_action="setNull" update_action="restrict"><fk_column name="a" pk="a"/></fk>
            <fk name="f2" to_schema="s" to_table="t" delete_action="setDefault" update_action="noAction"><fk_column name="a" pk="a"/></fk>
            <index name="k" unique="NORMAL"><column name="a"/></index>
            <constraint name="x" type="FOREIGN"><string>a</string></constraint>
            <pre_script>SET ROLE "Owner";</pre_script>
          </table>
          <table name="u"><column name="a" type="int"/><index name="k" unique="NORMAL"><column name="b"/></index>
            <pre_script>select 1;
select 2</pre_script></table>"#,
    ))
    .unwrap();
    let t = &m.files["schema/s/t.sql"];
    for want in ["a int,", "b varchar,", "c char(3),", "d date", "ON DELETE SET NULL ON UPDATE RESTRICT;", "ON DELETE SET DEFAULT;", "OWNER TO \"Owner\";"] {
        assert!(t.contains(want), "{want}\n{t}");
    }
    assert!(has(&m.report, Level::Lost, "s.t.a", "DEFERRABLE"));
    assert!(has(&m.report, Level::Lost, "s.t x", "FOREIGN"));
    assert!(has(&m.report, Level::Lost, "s.u k", "already used"));
    assert!(has(&m.report, Level::Lost, "s.u", "multi-line"));
}

#[test]
fn diagrams_get_unique_slugs_and_safe_script_names() {
    let m = read_dbs(
        r#"<project name="t" database="PostgreSQL">
          <diagram_group name="!!"><diagram name="A b"><script name="x"><string>1</string></script><script name="X"><string>2</string></script></diagram><diagram name="a-B"/></diagram_group>
          <layout name=""><entity schema="s" name="t" x="a" y="1"/></layout>
        </project>"#,
    )
    .unwrap();
    let keys: Vec<&str> = m.files.keys().map(String::as_str).collect();
    assert_eq!(keys, ["diagrams/diagramma.yaml", "diagrams/diagramma/a-b-2.yaml", "diagrams/diagramma/a-b.scripts/X-2.sql", "diagrams/diagramma/a-b.scripts/x.sql", "diagrams/diagramma/a-b.yaml"]);
    assert!(has(&m.report, Level::Lost, ": t", "without a position"));
}

#[test]
fn several_databases_are_merged_with_a_warning() {
    let m = read_dbs(r#"<project name="t" database="PostgreSQL"><schema name="a" catalogname="x"/><schema name="b" catalogname="y"/></project>"#).unwrap();
    assert!(has(&m.report, Level::Warning, "", "2 database"));
}

#[test]
fn public_schema_single_database_and_triggers_without_their_table() {
    let m = read_dbs(r#"<project name="t" database="PostgreSQL"><schema name="public" catalogname="db"><comment>c</comment>
        <trigger name="tr" table="elsewhere"><string>CREATE TRIGGER tr AFTER INSERT ON public.elsewhere FOR EACH ROW EXECUTE FUNCTION public.f()</string></trigger>
      </schema></project>"#).unwrap();
    assert!(!m.report.iter().any(|i| i.message.contains("databases in the model")));
    assert!(!m.files.values().any(|f| f.contains("CREATE SCHEMA public")), "{:?}", m.files);
    assert!(m.files.contains_key("schema/public/objects/trigger/tr.sql"), "{:?}", m.files.keys());
}

#[test]
fn chunks_and_colors() {
    let m = read_dbs(&model(r#"<table name="t"><column name="a" type="int"/></table><view name="v"><view_script>CREATE VIEW ${name} AS SELECT 1</view_script></view>"#)).unwrap();
    assert!(m.files.values().all(|f| !f.starts_with('\n')), "{:?}", m.files);
    let m = read_dbs(r#"<project name="t" database="PostgreSQL"><layout name="L"><entity schema="s" name="a" x="1" y="1" color="12345"/><entity schema="s" name="b" x="1" y="1" color="zzzzzz"/></layout></project>"#).unwrap();
    assert!(!m.files["diagrams/l.yaml"].contains("color"), "{}", m.files["diagrams/l.yaml"]);
}
