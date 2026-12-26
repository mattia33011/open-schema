//! Importing converted DDL into an open Project: conflicts, objects, one undo step.
use open_schema_core::import::foreign::{convert, NameStyle, SourceDialect};
#[allow(unused_imports)]
use open_schema_core::import::plan::Plan;
use open_schema_core::import::plan::{plan, Placement, Resolution};
use open_schema_core::model::QName;
use open_schema_core::ops::ModelOp;
use open_schema_core::project::{Diagram, Project};
use open_schema_core::session::{Op, Session};
use std::collections::BTreeMap;
use std::fs;

const PROJECT: &str = "CREATE TABLE public.customer (id bigint PRIMARY KEY, name text);\nCREATE TABLE public.invoice (id bigint, customer_id bigint REFERENCES public.customer (id));\n";
const MYSQL: &str = "CREATE TABLE customer (id bigint PRIMARY KEY, name text, email varchar(100), KEY customer_email (email));
CREATE TABLE orders (id bigint PRIMARY KEY, customer_id bigint, CONSTRAINT orders_customer FOREIGN KEY (customer_id) REFERENCES customer (id));
CREATE VIEW recent AS SELECT id FROM orders;";

fn session() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/all.sql"), PROJECT).unwrap();
    let mut p = Project::open(dir.path()).unwrap();
    p.diagrams.insert("diagrams/main.yaml".into(), Diagram::new("Main"));
    let mut s = Session::new(p);
    s.save().unwrap();
    (dir, s)
}

fn accepted(sql: &str) -> String {
    convert(sql, SourceDialect::Mysql, "public", NameStyle::default()).statements.iter().map(|s| s.postgres.clone()).collect::<Vec<_>>().join("\n")
}

fn q(n: &str) -> QName {
    QName::new("public", n)
}

#[test]
fn conflicts_are_renamed_by_default_and_everything_is_one_undo_step() {
    let (dir, mut s) = session();
    let before = s.project.schema.clone();
    let at = Placement { diagram: "diagrams/main.yaml".into(), x: 100, y: 50 };
    let ops = plan(&s.project.schema, &accepted(MYSQL), &BTreeMap::new(), Some(&at)).unwrap().ops;
    s.apply(ops, None).unwrap();
    let t = &s.project.schema.tables;
    assert!(t.contains_key(&q("customer_imported")) && t.contains_key(&q("orders")));
    assert_eq!(t[&q("orders")].foreign_keys[0].ref_table, q("customer_imported"));
    assert!(t[&q("customer_imported")].indexes[0].definition.contains("ON public.customer_imported"));
    assert_eq!(t[&q("customer")], before.tables[&q("customer")], "the Project's table is untouched");
    assert!(s.project.schema.opaque.iter().any(|o| o.kind == "view"));
    let d = &s.project.diagrams["diagrams/main.yaml"];
    assert_eq!(d.entities.iter().map(|e| (e.table.as_str(), e.x, e.y)).collect::<Vec<_>>(), [("public.customer_imported", 100, 50), ("public.orders", 400, 50)]);

    // Saved, read back after an outside change, and still undone in one step.
    s.save().unwrap();
    assert!(dir.path().join("schema/public/views/recent.sql").exists());
    fs::write(dir.path().join("diagrams/other.yaml"), Diagram::new("Other").to_yaml()).unwrap();
    s.reload_from_disk().unwrap();
    let p = s.undo().unwrap();
    assert!(p.objects.is_some());
    assert_eq!(s.project.schema.tables, before.tables);
    assert!(s.project.schema.opaque.is_empty());
    s.redo().unwrap();
    assert!(s.project.schema.tables.contains_key(&q("orders")));
}

#[test]
fn replace_merge_and_skip() {
    let (_dir, mut s) = session();
    let sql = accepted(MYSQL);
    let r = |x: Resolution| BTreeMap::from([("public.customer".to_string(), x)]);

    let ops = plan(&s.project.schema, &sql, &r(Resolution::Merge), None).unwrap().ops;
    s.apply(ops, None).unwrap();
    let cols: Vec<_> = s.project.schema.tables[&q("customer")].columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["id", "name", "email"]);
    s.undo().unwrap();

    let ops = plan(&s.project.schema, &sql, &r(Resolution::Replace), None).unwrap().ops;
    s.apply(ops, None).unwrap();
    assert_eq!(s.project.schema.tables[&q("customer")].indexes.len(), 1);
    assert_eq!(s.project.schema.tables[&q("invoice")].foreign_keys.len(), 1, "FKs towards a replaced table stay");
    s.undo().unwrap();

    let ops = plan(&s.project.schema, &sql, &r(Resolution::Skip), None).unwrap().ops;
    assert!(ops.iter().all(|o| !matches!(o, Op::Model(ModelOp::CreateTable { table }) if table.name.name.starts_with("customer"))));
    s.apply(ops, None).unwrap();
    assert_eq!(s.project.schema.tables[&q("orders")].foreign_keys[0].ref_table, q("customer"));
}

#[test]
fn renamed_names_stay_free() {
    let (_dir, mut s) = session();
    s.apply(vec![Op::Model(ModelOp::CreateTable { table: open_schema_core::model::Table::new(q("customer_imported")) })], None).unwrap();
    let ops = plan(&s.project.schema, &accepted(MYSQL), &BTreeMap::new(), None).unwrap().ops;
    s.apply(ops, None).unwrap();
    assert!(s.project.schema.tables.contains_key(&q("customer_imported_2")));
}

#[test]
fn only_whole_objects_can_be_added() {
    let (_dir, mut s) = session();
    let add = |sql: &str| vec![Op::Model(ModelOp::AddObjects { sql: sql.into() })];
    assert!(s.apply(add("GRANT SELECT ON public.customer TO x;"), None).unwrap_err().contains("not allowed"));
    assert!(s.apply(add("CREATE TABLE public.x (a int);"), None).is_err());
    assert!(s.apply(add("CREATE VIEW public.v AS SELECT 1;\nCREATE VIEW public.v AS SELECT 2;"), None).is_err());
    assert!(s.apply(add("CREATE VIEW public.v AS SELECT 1; garbage"), None).is_err());
    s.apply(add("CREATE VIEW public.v AS SELECT 1;"), None).unwrap();
    assert!(s.apply(add("CREATE VIEW public.v AS SELECT 2;"), None).unwrap_err().contains("already exists"));
    s.apply(add("CREATE FUNCTION public.f() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$;\nCREATE FUNCTION public.f(int) RETURNS int LANGUAGE sql AS $$ SELECT 1 $$;"), None).unwrap();
    assert!(plan(&s.project.schema, "CREATE TABLE public.a (x int); CREATE TABLE public.a (y int);", &BTreeMap::new(), None).is_err());
    assert!(plan(&s.project.schema, "garbage", &BTreeMap::new(), None).is_err());
}

fn apply_import(s: &mut Session, sql: &str, r: &[(&str, Resolution)]) -> Vec<String> {
    let res: BTreeMap<String, Resolution> = r.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let p = plan(&s.project.schema, &accepted(sql), &res, None).unwrap();
    s.apply(p.ops, None).unwrap();
    p.skipped
}

#[test]
fn objects_follow_renamed_tables_and_skip_what_is_not_imported() {
    let src = "CREATE TABLE customer (id bigint PRIMARY KEY, updated_at timestamp DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP);
CREATE VIEW recent_customers AS SELECT customer.id FROM customer;";
    let c = convert(src, SourceDialect::Mysql, "public", NameStyle::default());
    let with_alt = format!("{}\n{}", accepted(src), c.statements[0].alternatives[0].sql);
    let (_dir, mut s) = session();
    let p = plan(&s.project.schema, &with_alt, &BTreeMap::new(), None).unwrap();
    s.apply(p.ops, None).unwrap();
    let text: Vec<String> = s.project.schema.opaque.iter().map(|o| o.sql.clone()).collect();
    assert!(text.iter().any(|t| t.contains("ON public.customer_imported FOR EACH ROW")), "{text:?}");
    assert!(text.iter().any(|t| t.contains("SELECT customer_imported.id FROM customer_imported")), "{text:?}");

    // Skip: the trigger of a table that is not imported stays out.
    let (_dir, mut s) = session();
    let res = BTreeMap::from([("public.customer".to_string(), Resolution::Skip)]);
    let p = plan(&s.project.schema, &with_alt, &res, None).unwrap();
    assert!(p.skipped.iter().any(|x| x.starts_with("trigger")), "{:?}", p.skipped);
    s.apply(p.ops, None).unwrap();
    assert!(s.project.schema.opaque.iter().all(|o| o.kind != "trigger"));
}

#[test]
fn imported_relations_get_free_names() {
    let (_dir, mut s) = session();
    // The Project has customer with customer_pkey; the import brings a customer with the same key
    // name, an index named like an existing table, and a new table whose index name is taken.
    apply_import(&mut s, "CREATE TABLE invoice_idx (id int);", &[]);
    apply_import(
        &mut s,
        "CREATE TABLE customer (id bigint, CONSTRAINT customer_pkey PRIMARY KEY (id), KEY invoice (id));
         CREATE TABLE other (id int, KEY invoice_idx (id));",
        &[],
    );
    let t = &s.project.schema.tables;
    let ci = &t[&q("customer_imported")];
    assert_eq!(ci.constraints[0].name, "customer_imported_pkey");
    assert_eq!(ci.indexes[0].name, "customer_imported_invoice");
    assert!(ci.indexes[0].definition.starts_with("CREATE INDEX customer_imported_invoice ON public.customer_imported"), "{}", ci.indexes[0].definition);
    assert_eq!(t[&q("other")].indexes[0].name, "other_invoice_idx");
}

#[test]
fn views_already_in_the_project_are_left_out() {
    let (_dir, mut s) = session();
    let src = "CREATE TABLE orders (id int); CREATE VIEW recent AS SELECT id FROM orders;";
    assert!(apply_import(&mut s, src, &[]).is_empty());
    let skipped = apply_import(&mut s, src, &[("public.orders", Resolution::Skip)]);
    assert_eq!(skipped, ["view public.recent"]);
    let skipped = apply_import(&mut s, "CREATE VIEW customer AS SELECT 1 AS x;", &[]);
    assert_eq!(skipped, ["view public.customer"]);
}

#[test]
fn more_planner_corners() {
    let (_dir, mut s) = session();
    // Third free name, a new table's own index name taken, grid wrapping, qualified references.
    for n in ["customer_imported", "customer_imported_2"] {
        s.apply(vec![Op::Model(ModelOp::CreateTable { table: open_schema_core::model::Table::new(q(n)) })], None).unwrap();
    }
    apply_import(&mut s, "CREATE TABLE other_idx (id int);", &[]);
    let at = Placement { diagram: "diagrams/main.yaml".into(), x: 0, y: 0 };
    let sql = accepted("CREATE TABLE customer (id bigint PRIMARY KEY); CREATE TABLE other (id int, KEY other_idx (id)); CREATE TABLE a1 (x int); CREATE TABLE a2 (x int); CREATE TABLE a3 (x int);
CREATE VIEW cv AS SELECT public.customer.id FROM public.customer JOIN other o ON o.id = customer.id WHERE o.customer IS NULL;");
    let p = plan(&s.project.schema, &sql, &BTreeMap::new(), Some(&at)).unwrap();
    s.apply(p.ops, None).unwrap();
    let t = &s.project.schema.tables;
    assert!(t.contains_key(&q("customer_imported_3")));
    assert_eq!(t[&q("other")].indexes[0].name, "other_other_idx");
    let d = &s.project.diagrams["diagrams/main.yaml"];
    let pos: Vec<(i32, i32)> = d.entities.iter().map(|e| (e.x, e.y)).collect();
    assert!(pos.contains(&(0, 240)), "{pos:?}");
    let view = s.project.schema.opaque.iter().find(|o| o.kind == "view").unwrap();
    assert!(view.sql.contains("SELECT public.customer_imported_3.id FROM public.customer_imported_3 JOIN other"), "{}", view.sql);
    assert!(view.sql.contains("ON o.id = customer_imported_3.id WHERE o.customer IS NULL"), "{}", view.sql);

    // Types and extensions the Project already has are left out; other views of the same kind are fine.
    let raw = |s: &mut Session, sql: &str| {
        let p = plan(&s.project.schema, sql, &BTreeMap::new(), None).unwrap();
        s.apply(p.ops, None).unwrap();
        p.skipped
    };
    assert!(raw(&mut s, "CREATE TYPE public.k AS ENUM ('a'); CREATE EXTENSION IF NOT EXISTS pg_trgm;").is_empty());
    assert_eq!(raw(&mut s, "CREATE TYPE public.k AS ENUM ('a'); CREATE EXTENSION IF NOT EXISTS pg_trgm; CREATE VIEW public.v2 AS SELECT 1;"), ["type public.k", "extension .pg_trgm"]);
}

#[test]
fn add_objects_tolerates_warnings_and_other_names() {
    let (_dir, mut s) = session();
    let add = |sql: &str| vec![Op::Model(ModelOp::AddObjects { sql: sql.into() })];
    s.apply(add("-- @Bad annotation\nCREATE VIEW public.v1 AS SELECT 1;"), None).unwrap();
    s.apply(add("CREATE VIEW public.v2 AS SELECT 2;"), None).unwrap();
}

#[test]
fn add_objects_checks_kinds_and_names() {
    let (_dir, mut s) = session();
    let add = |sql: &str| vec![Op::Model(ModelOp::AddObjects { sql: sql.into() })];
    assert!(s.apply(add("CREATE RULE r AS ON INSERT TO public.customer DO NOTHING;"), None).unwrap_err().contains("not allowed"));
    s.apply(add("CREATE TYPE public.k AS ENUM ('a');"), None).unwrap();
    assert!(s.apply(add("CREATE TYPE public.k AS ENUM ('b');"), None).unwrap_err().contains("already exists"));
    s.apply(add("CREATE FUNCTION public.k() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$;"), None).unwrap();
}

#[test]
fn add_objects_refuses_tables_even_mixed_with_views() {
    let (_dir, mut s) = session();
    let add = |sql: &str| vec![Op::Model(ModelOp::AddObjects { sql: sql.into() })];
    assert!(s.apply(add("CREATE TABLE public.x (a int);\nCREATE VIEW public.vx AS SELECT 1;"), None).is_err());
    assert!(s.apply(add("CREATE TABLE public.pp (id int) PARTITION BY RANGE (id);"), None).unwrap_err().contains("not allowed"));
}
