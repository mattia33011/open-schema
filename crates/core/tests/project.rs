use open_schema_core::model::*;
use open_schema_core::project::{Diagram, Project};
use std::fs;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

const DUMP: &str = r#"
SET statement_timeout = 0;
CREATE SCHEMA store;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE TYPE public.mood AS ENUM ('ok', 'ko');
CREATE TABLE public.customer (id bigint NOT NULL, email text);
-- @flag blue
CREATE TABLE store."Order" (id bigint, customer_id bigint);
ALTER TABLE ONLY public.customer ADD CONSTRAINT customer_pkey PRIMARY KEY (id);
ALTER TABLE store."Order" ADD CONSTRAINT order_customer_fkey FOREIGN KEY (customer_id) REFERENCES public.customer(id);
CREATE INDEX ix_email ON public.customer (email);
CREATE VIEW public.v_orders AS SELECT * FROM store."Order";
CREATE FUNCTION public.touch() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$;
CREATE TRIGGER t_touch BEFORE UPDATE ON public.customer FOR EACH ROW EXECUTE FUNCTION public.touch();
ALTER TABLE public.customer ALTER COLUMN email SET DEFAULT '';
"#;

#[test]
fn create_then_open_an_empty_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::create(dir.path(), "shop").unwrap();
    assert_eq!(p.config.name, "shop");
    assert!(p.schema.tables.is_empty() && p.issues.is_empty());
    assert!(p.save().unwrap().written.is_empty());
    assert!(Project::create(dir.path(), "again").is_err());
}

#[test]
fn a_dump_is_split_into_canonical_files_and_reopens_identically() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/dump.sql", DUMP);

    let mut p = Project::open(root).unwrap();
    assert!(p.issues.iter().all(|i| i.severity != Severity::Error), "{:?}", p.issues);
    let report = p.save().unwrap();
    for f in [
        "schema/public/customer.sql",
        "schema/store/Order.sql",
        "schema/public/views/v_orders.sql",
        "schema/public/functions/touch.sql",
        "schema/public/types/mood.sql",
        "schema/store/_schema.sql",
        "schema/_extensions.sql",
    ] {
        assert!(report.written.contains(&f.to_string()), "{f} not in {:?}", report.written);
    }
    let customer = read(root, "schema/public/customer.sql");
    assert!(customer.contains("CONSTRAINT customer_pkey PRIMARY KEY (id)"), "{customer}");
    assert!(customer.contains("CREATE INDEX ix_email"));
    assert!(customer.contains("CREATE TRIGGER t_touch"), "triggers live in their table file");
    assert!(read(root, "schema/store/Order.sql").starts_with("-- @flag blue\nCREATE TABLE store.\"Order\""));
    let rest = read(root, "schema/dump.sql");
    assert!(rest.contains("SET statement_timeout") && !rest.contains("SET DEFAULT") && !rest.contains("CREATE TABLE"), "{rest}");
    assert!(customer.contains("email text DEFAULT ''"), "ALTER COLUMN SET DEFAULT is folded into the table: {customer}");

    let again = Project::open(root).unwrap();
    assert_eq!(again.schema.tables, p.schema.tables);
    let sqls = |p: &Project| p.schema.opaque.iter().map(|o| o.sql.clone()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(sqls(&again), sqls(&p));

    let mut again = again;
    let second = again.save().unwrap();
    assert!(second.written.is_empty() && second.deleted.is_empty(), "{second:?}");
}

#[test]
fn moved_objects_leave_no_empty_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/misc/two.sql", "create table a (x int);\ncreate table b (y int);");
    let mut p = Project::open(root).unwrap();
    let r = p.save().unwrap();
    assert_eq!(r.deleted, ["schema/misc/two.sql"]);
    assert!(!root.join("schema/misc").exists(), "empty folder removed");
    assert!(root.join("schema/public/a.sql").exists() && root.join("schema/public/b.sql").exists());
}

#[test]
fn invalid_files_are_reported_and_never_touched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    let broken = "create tabel public.a (x int";
    write(root, "schema/public/a.sql", broken);
    write(root, "schema/other.sql", "create table public.a (x int);");
    let mut p = Project::open(root).unwrap();
    assert!(p.issues.iter().any(|i| i.code == "invalid-file" && i.file.as_deref() == Some("schema/public/a.sql")));
    assert_eq!(p.check_sql_files().unwrap_err(), "Invalid SQL files, to correct first: schema/public/a.sql");
    let r = p.save().unwrap();
    assert!(!r.written.contains(&"schema/public/a.sql".to_string()) && !r.deleted.contains(&"schema/other.sql".to_string()), "{r:?}");
    assert_eq!(read(root, "schema/public/a.sql"), broken);
    assert_eq!(read(root, "schema/other.sql").trim(), "CREATE TABLE public.a (\n  x integer\n);", "the valid table stays in its file while the canonical path is blocked");
    let reopened = Project::open(root).unwrap();
    assert!(reopened.schema.tables.contains_key(&QName::new("public", "a")), "nothing lost");
}

#[test]
fn diagrams_follow_renames_and_report_orphans() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/public/supplier.sql", "-- @prior vendor\ncreate table supplier (id int);");
    let mut d = Diagram::new("Vendite");
    d.entities.push(serde_norway::from_str("{ ref: public.vendor, x: 10, y: 20 }").unwrap());
    d.entities.push(serde_norway::from_str("{ ref: public.gone, x: 0, y: 0, color: \"#ff0000\" }").unwrap());
    write(root, "diagrams/vendite.yaml", &d.to_yaml());

    let mut p = Project::open(root).unwrap();
    let refs: Vec<_> = p.diagrams["diagrams/vendite.yaml"].entities.iter().map(|e| e.table.clone()).collect();
    assert_eq!(refs, ["public.gone", "public.supplier"]); // files are written sorted by ref
    assert!(p.issues.iter().any(|i| i.code == "orphan-entity" && i.message.contains("public.gone")));
    p.save().unwrap();
    let text = read(root, "diagrams/vendite.yaml");
    assert!(text.contains("ref: public.supplier") && text.contains("ref: public.gone"), "orphans are kept: {text}");
}

#[test]
fn config_text_is_kept_when_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    let text = "# il mio progetto\nname: shop\nlint:\n  no-comment: off\n";
    write(root, "open-schema.yaml", text);
    let mut p = Project::open(root).unwrap();
    p.save().unwrap();
    assert_eq!(read(root, "open-schema.yaml"), text);
    p.config.manage_grants = true;
    p.save().unwrap();
    let new = read(root, "open-schema.yaml");
    assert!(new.contains("manage_grants") && new.contains("no-comment"), "{new}");
}

#[test]
fn files_named_after_a_dialect_are_read_like_any_other() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    let sql = "CREATE TABLE public.orders (id integer);\n";
    write(root, "schema/public/orders.mysql.sql", sql);
    let p = Project::open(root).unwrap();
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    assert_eq!(p.schema.tables.keys().map(|q| q.to_string()).collect::<Vec<_>>(), ["public.orders"]);
    assert_eq!(read(root, "schema/public/orders.mysql.sql"), sql, "opening changes nothing");
}

#[test]
fn fixtures_are_already_canonical() {
    for (dir, name) in [("fixtures", "shop"), ("fixtures", "pagila"), ("fixtures", "adventureworks"), ("examples", "library"), ("examples", "clinic"), ("examples", "school"), ("examples", "recipes")] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir).join(name);
        let p = Project::open(&root).unwrap();
        assert!(p.issues.iter().all(|i| i.severity != Severity::Error), "{name}: {:?}", p.issues);
        for (path, content) in p.render() {
            assert_eq!(read(&root, &path), content, "{name}/{path} is not canonical");
        }
    }
}

#[test]
fn empty_and_comment_only_files_do_not_crash() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/empty.sql", "");
    write(root, "schema/blank.sql", "  \n\t\n");
    write(root, "schema/notes.sql", "-- just a note\n");
    let mut p = Project::open(root).unwrap();
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    p.save().unwrap();
}

// ── Review findings (data loss) ────────────────────────────────────────────────────────────────

#[test]
fn save_never_overwrites_a_file_changed_outside() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/public/t.sql", "CREATE TABLE public.t (\n  id integer\n);\n");
    let mut p = Project::open(root).unwrap();
    p.schema.tables.get_mut(&QName::new("public", "t")).unwrap().comment = Some("mine".into());
    let theirs = "CREATE TABLE public.t (\n  id integer\n);\nCREATE TABLE public.z (id int);\n";
    write(root, "schema/public/t.sql", theirs); // an editor or git changed it meanwhile
    let r = p.save().unwrap();
    assert_eq!(r.conflicts, ["schema/public/t.sql"], "{r:?}");
    assert_eq!(read(root, "schema/public/t.sql"), theirs);
}

#[test]
fn save_never_deletes_a_file_changed_outside() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/two.sql", "create table a (x int);");
    let mut p = Project::open(root).unwrap();
    write(root, "schema/two.sql", "create table a (x int);\ncreate table b (y int);");
    let r = p.save().unwrap();
    assert!(r.conflicts.contains(&"schema/two.sql".to_string()), "{r:?}");
    assert!(read(root, "schema/two.sql").contains("table b"));
}

#[test]
fn config_changed_outside_is_not_reverted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    let mut p = Project::open(root).unwrap();
    let theirs = "name: shop\nenvironments:\n- {name: prod, protected: true}\n";
    write(root, "open-schema.yaml", theirs);
    p.save().unwrap();
    assert_eq!(read(root, "open-schema.yaml"), theirs);
}

#[test]
fn files_without_statements_are_never_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/public/draft.sql", "-- CREATE TABLE draft (id int);\n");
    write(root, "schema/public/new.sql", "");
    write(root, "schema/public/a.sql", "create table a (x int);");
    let mut p = Project::open(root).unwrap();
    p.schema.tables.get_mut(&QName::new("public", "a")).unwrap().comment = Some("x".into());
    let r = p.save().unwrap();
    assert!(r.deleted.is_empty(), "{r:?}");
    assert_eq!(read(root, "schema/public/draft.sql"), "-- CREATE TABLE draft (id int);\n");
    assert!(root.join("schema/public/new.sql").exists());
}

#[test]
fn case_only_renames_keep_the_table_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/public/Users.sql", "create table \"Users\" (x int);");
    let mut p = Project::open(root).unwrap();
    let mut t = p.schema.tables.remove(&QName::new("public", "Users")).unwrap();
    t.name = QName::new("public", "users");
    p.schema.tables.insert(t.name.clone(), t);
    p.save().unwrap();
    let names: Vec<String> = fs::read_dir(root.join("schema/public")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["users.sql"]);
    assert!(Project::open(root).unwrap().schema.tables.contains_key(&QName::new("public", "users")));
}

#[test]
fn windows_device_names_are_escaped() {
    for n in ["nul", "CON", "aux", "com1", "LPT9", "con.x"] {
        let e = open_schema_core::project::layout::encode(n);
        let stem = e.split('.').next().unwrap().to_ascii_lowercase();
        assert!(!["con", "prn", "aux", "nul"].contains(&stem.as_str()) && !(stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt"))), "{n} → {e}");
        assert_eq!(open_schema_core::project::layout::decode(&e).as_deref(), Some(n));
    }
}

#[test]
fn unreadable_files_are_invalid_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    fs::write(root.join("schema/latin1.sql"), b"create table t (x int); -- \xe8\n").unwrap();
    let p = Project::open(root).unwrap();
    assert!(p.issues.iter().any(|i| i.code == "invalid-file" && i.file.as_deref() == Some("schema/latin1.sql")));
}

#[test]
fn a_diagram_at_an_invalid_path_is_never_written_and_equal_disk_content_is_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "diagrams/bad.yaml", "diagram: [unclosed");
    write(root, "schema/public/a.sql", "create table a (x int);");
    let mut p = Project::open(root).unwrap();
    p.diagrams.insert("diagrams/bad.yaml".into(), Diagram::new("bad"));
    // Someone already wrote exactly the canonical content: nothing to write, no conflict.
    let canonical = p.render()["schema/public/a.sql"].clone();
    write(root, "schema/public/a.sql", &canonical);
    let r = p.save().unwrap();
    assert_eq!(r.skipped, ["diagrams/bad.yaml"]);
    assert!(r.written.is_empty() && r.conflicts.is_empty(), "{r:?}");
    assert_eq!(read(root, "diagrams/bad.yaml"), "diagram: [unclosed");
    assert_eq!(p.known_content("schema/public/a.sql"), Some(canonical.as_str()));
}

#[test]
fn files_changed_on_disk_are_found_before_saving() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    std::fs::write(dir.path().join("schema/a.sql"), "CREATE TABLE public.a (x int);\nCREATE TABLE public.b (y int);\n").unwrap();
    let mut p = Project::open(dir.path()).unwrap();
    p.save().unwrap();
    let mut p = Project::open(dir.path()).unwrap();
    assert!(p.changed_on_disk().is_empty());
    p.schema.tables.get_mut(&open_schema_core::model::QName::new("public", "a")).unwrap().comment = Some("c".into());
    p.schema.tables.remove(&open_schema_core::model::QName::new("public", "b"));
    std::fs::write(dir.path().join("schema/public/a.sql"), "CREATE TABLE public.a (z int);\n").unwrap();
    std::fs::write(dir.path().join("schema/public/b.sql"), "CREATE TABLE public.b (w int);\n").unwrap();
    assert_eq!(p.changed_on_disk(), ["schema/public/b.sql", "schema/public/a.sql"]);
}

fn rename_table(p: &mut Project, from: &str, to: &str) {
    let mut t = p.schema.tables.remove(&QName::new("public", from)).unwrap();
    t.name = QName::new("public", to);
    p.schema.tables.insert(t.name.clone(), t);
}

#[test]
fn a_rename_onto_a_file_created_outside_keeps_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/public/a.sql", "CREATE TABLE public.a (id int PRIMARY KEY, precious text);");
    let mut p = Project::open(root).unwrap();
    rename_table(&mut p, "a", "b");
    write(root, "schema/public/b.sql", "CREATE TABLE public.b (other int PRIMARY KEY);");
    let r = p.save().unwrap();
    assert_eq!(r.conflicts, ["schema/public/b.sql"], "{r:?}");
    assert!(r.deleted.is_empty(), "{r:?}");
    assert!(read(root, "schema/public/a.sql").contains("precious"));
}

/// Where case is ignored the two spellings are one file, so this cannot happen.
#[test]
fn a_case_only_rename_onto_a_file_created_outside_keeps_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/public/Users.sql", "CREATE TABLE public.\"Users\" (precious text);");
    if root.join("schema/public/users.sql").exists() {
        return;
    }
    let mut p = Project::open(root).unwrap();
    rename_table(&mut p, "Users", "users");
    write(root, "schema/public/users.sql", "CREATE TABLE public.users (other int);");
    let r = p.save().unwrap();
    assert_eq!(r.conflicts, ["schema/public/users.sql"], "{r:?}");
    assert!(read(root, "schema/public/Users.sql").contains("precious"));
}

/// The old file also holds statements that stay in it, so it is rewritten rather than deleted.
#[test]
fn a_conflict_never_takes_a_table_out_of_a_file_that_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    let dump = "SET statement_timeout = 0;\nCREATE TABLE public.a (precious text);\n";
    write(root, "schema/dump.sql", dump);
    let mut p = Project::open(root).unwrap();
    rename_table(&mut p, "a", "b");
    write(root, "schema/public/b.sql", "CREATE TABLE public.b (other int);");
    let r = p.save().unwrap();
    assert_eq!(r.conflicts, ["schema/public/b.sql"], "{r:?}");
    assert_eq!(read(root, "schema/dump.sql"), dump);

    // Once the other file is gone, the same save goes through.
    fs::remove_file(root.join("schema/public/b.sql")).unwrap();
    let r = p.save().unwrap();
    assert!(r.conflicts.is_empty(), "{r:?}");
    assert!(read(root, "schema/public/b.sql").contains("precious"));
    assert!(!read(root, "schema/dump.sql").contains("precious"));
}

#[test]
fn a_conflict_on_one_table_does_not_hold_back_edits_to_another() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    write(root, "schema/public/a.sql", "CREATE TABLE public.a (x int);");
    write(root, "schema/public/c.sql", "CREATE TABLE public.c (y int);");
    let mut p = Project::open(root).unwrap();
    rename_table(&mut p, "a", "b");
    p.schema.tables.get_mut(&QName::new("public", "c")).unwrap().comment = Some("mine".into());
    write(root, "schema/public/b.sql", "CREATE TABLE public.b (other int);");
    let r = p.save().unwrap();
    assert_eq!(r.conflicts, ["schema/public/b.sql"], "{r:?}");
    assert!(read(root, "schema/public/c.sql").contains("mine"));
}

/// Spaces and `\r` inside a string or the body of a function are part of the object.
#[test]
fn text_kept_as_it_is_does_not_change_when_saved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    let body = "$$  \nSELECT 'a  \né';\t\r\n$$";
    let sql = format!("CREATE FUNCTION public.f(a text DEFAULT 'x \ny')  \n  RETURNS text LANGUAGE sql \n AS {body};\nCREATE VIEW public.v AS -- c  \n SELECT 1 AS a,  \n  'b  \nc' AS b, 'd \ne' AS c;\n");
    write(root, "schema/all.sql", &sql);
    let mut p = Project::open(root).unwrap();
    p.save().unwrap();
    assert_eq!(read(root, "schema/public/functions/f.sql"), format!("CREATE FUNCTION public.f(a text DEFAULT 'x \ny')\n  RETURNS text LANGUAGE sql\n AS {body};\n"));
    assert_eq!(read(root, "schema/public/views/v.sql"), "CREATE VIEW public.v AS -- c\n SELECT 1 AS a,\n  'b  \nc' AS b, 'd \ne' AS c;\n");
    let mut again = Project::open(root).unwrap();
    assert!(again.save().unwrap().written.is_empty());
    assert!(again.schema.opaque.iter().any(|o| o.sql.contains(body)));
}

/// Git on Windows may write every line end as `\r\n`: the objects are the same.
#[test]
fn a_file_with_windows_line_ends_is_read_as_committed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Project::create(root, "shop").unwrap();
    let files = [("schema/public/functions/f.sql", "CREATE FUNCTION public.f() RETURNS int LANGUAGE sql AS $$\nSELECT 1\n$$;\n"), ("schema/public/a.sql", "CREATE TABLE public.a (\n  id integer\n);\n\nCOMMENT ON TABLE public.a IS 'x\ny';\n")];
    files.iter().for_each(|(p, t)| write(root, p, t));
    let committed = Project::open(root).unwrap().schema;
    files.iter().for_each(|(p, t)| write(root, p, &t.replace('\n', "\r\n")));
    let read = Project::open(root).unwrap().schema;
    assert_eq!((read.tables, read.opaque), (committed.tables, committed.opaque));
}

/// Some Windows editors put a byte order mark at the start of a file.
#[test]
fn a_byte_order_mark_is_not_part_of_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let put = |path: &str, text: &str| fs::write(dir.path().join(path), format!("\u{feff}{text}")).unwrap();
    let get = |path: &str| fs::read_to_string(dir.path().join(path)).unwrap();
    for d in ["schema/public", "diagrams"] {
        fs::create_dir_all(dir.path().join(d)).unwrap();
    }
    put("open-schema.yaml", "name: shop\n");
    put("diagrams/main.yaml", "diagram: Main\nentities:\n- {ref: public.a, x: 0, y: 0}\n");
    put("schema/public/a.sql", "-- @note first\nCREATE TABLE public.a (id int);\nCREATE VIEW public.v AS SELECT '\u{feff}' AS x;\n");
    put("schema/public/empty.sql", "");
    let mut p = Project::open(dir.path()).unwrap();
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    let q = QName::new("public", "a");
    assert_eq!((p.config.name.as_str(), p.schema.tables[&q].annotations.len(), p.diagrams["diagrams/main.yaml"].entities.len()), ("shop", 1, 1));
    assert!(p.changed_on_disk().is_empty());

    // The files that are written lose the mark, one that does not change keeps it.
    p.save().unwrap();
    assert!(get("schema/public/a.sql").starts_with("-- @note first\nCREATE TABLE") && get("diagrams/main.yaml").starts_with("diagram"));
    assert_eq!(get("open-schema.yaml"), "\u{feff}name: shop\n");
    let mut again = Project::open(dir.path()).unwrap();
    assert_eq!((&again.schema.tables, &again.diagrams), (&p.schema.tables, &p.diagrams));
    assert!(again.schema.opaque[0].sql.contains("'\u{feff}'"), "in a value it stays");
    assert!(again.save().unwrap().written.is_empty());
    again.config.name = "other".into();
    again.save().unwrap();
    assert_eq!(get("open-schema.yaml").matches('\u{feff}').count(), 0);
    assert!(Project::open(dir.path()).unwrap().issues.is_empty());
}
