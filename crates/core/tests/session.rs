use open_schema_core::model::*;
use open_schema_core::ops::{ColumnUpdate, DiagramOp, Edit, ModelOp};
use open_schema_core::project::diagram::Entity;
use open_schema_core::project::Project;
use open_schema_core::session::{Op, Session};
use open_schema_core::sql::{assemble, parse_file};
use std::fs;
use std::path::Path;

const SQL: &str = r#"
CREATE TABLE public.customer (id bigint NOT NULL, email text, price numeric CHECK (price >= 0), total numeric GENERATED ALWAYS AS (price) STORED, PRIMARY KEY (id));
CREATE INDEX customer_email_idx ON public.customer (lower(email)) WHERE email <> '';
CREATE TABLE store.orders (id bigint PRIMARY KEY, customer_id bigint REFERENCES public.customer (id));
"#;

fn session() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/all.sql"), SQL).unwrap();
    let mut p = Project::open(dir.path()).unwrap();
    p.diagrams.insert("diagrams/main.yaml".into(), open_schema_core::project::Diagram::new("Main"));
    let mut s = Session::new(p);
    s.apply(vec![Op::Diagram(DiagramOp::AddEntities { path: "diagrams/main.yaml".into(), entities: vec![entity("public.customer", Some(vec!["id", "email"]))] })], None).unwrap();
    s.save().unwrap();
    (dir, s)
}

fn entity(r: &str, cols: Option<Vec<&str>>) -> Entity {
    Entity { ai: None, table: r.into(), x: 0, y: 0, color: None, columns: cols.map(|c| c.into_iter().map(String::from).collect()) }
}

fn q(s: &str, n: &str) -> QName {
    QName::new(s, n)
}

fn m(op: ModelOp) -> Op {
    Op::Model(op)
}

#[test]
fn rename_table_updates_references_and_files() {
    let (dir, mut s) = session();
    s.apply(vec![m(ModelOp::RenameTable { table: q("public", "customer"), new_name: q("public", "client") })], None).unwrap();
    let t = &s.project.schema.tables[&q("public", "client")];
    assert_eq!(t.annotations[0].raw, "@prior customer");
    assert!(t.indexes[0].definition.contains("ON public.client"));
    assert_eq!(s.project.schema.tables[&q("store", "orders")].foreign_keys[0].ref_table, q("public", "client"));
    assert_eq!(s.project.diagrams["diagrams/main.yaml"].entities[0].table, "public.client");

    let r = s.save().unwrap();
    assert!(r.written.contains(&"schema/public/client.sql".to_string()) && r.deleted.contains(&"schema/public/customer.sql".to_string()), "{r:?}");
    let reopened = Project::open(dir.path()).unwrap();
    assert_eq!(reopened.schema.tables, s.project.schema.tables);

    s.apply(vec![m(ModelOp::RenameTable { table: q("public", "client"), new_name: q("public", "customer") })], None).unwrap();
    assert!(s.project.schema.tables[&q("public", "customer")].annotations.is_empty(), "renaming back drops @prior");
}

#[test]
fn rename_column_rewrites_expressions_indexes_and_fks() {
    let (_dir, mut s) = session();
    s.apply(vec![m(ModelOp::RenameColumn { table: q("public", "customer"), column: "email".into(), new_name: "mail".into() })], None).unwrap();
    s.apply(vec![m(ModelOp::RenameColumn { table: q("public", "customer"), column: "price".into(), new_name: "cost".into() })], None).unwrap();
    s.apply(vec![m(ModelOp::RenameColumn { table: q("public", "customer"), column: "id".into(), new_name: "customer_id".into() })], None).unwrap();
    let t = &s.project.schema.tables[&q("public", "customer")];
    assert_eq!(t.indexes[0].definition, "CREATE INDEX customer_email_idx ON public.customer (lower(mail)) WHERE mail <> ''");
    assert_eq!(t.indexes[0].columns, Vec::<String>::new());
    assert!(t.constraints.iter().any(|c| c.kind == ConstraintKind::Check { expr: "cost >= 0".into() }));
    assert!(t.constraints.iter().any(|c| c.kind == ConstraintKind::PrimaryKey { columns: vec!["customer_id".into()] }));
    assert_eq!(t.columns.iter().find(|c| c.name == "total").unwrap().generated.as_ref().unwrap().expr, "cost", "a bare column reference is renamed too");
    assert_eq!(t.columns.iter().find(|c| c.name == "mail").unwrap().annotations[0].raw, "@prior email");
    assert_eq!(s.project.schema.tables[&q("store", "orders")].foreign_keys[0].ref_columns, ["customer_id"]);
    assert_eq!(s.project.diagrams["diagrams/main.yaml"].entities[0].columns.as_deref(), Some(&["customer_id".to_string(), "mail".to_string()][..]));
}

#[test]
fn a_failing_batch_changes_nothing() {
    let (_dir, mut s) = session();
    let before = s.project.schema.tables.clone();
    let err = s
        .apply(
            vec![
                m(ModelOp::SetComment { table: q("public", "customer"), column: None, comment: Some("ok".into()) }),
                m(ModelOp::AddColumn { table: q("public", "customer"), column: col("x", "not a ( type"), position: None }),
            ],
            None,
        )
        .unwrap_err();
    assert!(err.contains("tipo") || err.contains("syntax"), "{err}");
    assert_eq!(s.project.schema.tables, before);
    assert!(!s.can_redo());
}

fn col(name: &str, ty: &str) -> Column {
    Column { not_null_name: None, native_options: vec![], name: name.into(), data_type: ty.into(), not_null: false, default: None, identity: None, generated: None, collation: None, comment: None, annotations: vec![] }
}

#[test]
fn input_is_canonicalised_and_validated() {
    let (_dir, mut s) = session();
    let t = q("public", "customer");
    s.apply(vec![m(ModelOp::AddColumn { table: t.clone(), column: col("born", "timestamp with time zone"), position: Some(1) })], None).unwrap();
    s.apply(vec![m(ModelOp::AlterColumn { table: t.clone(), column: "born".into(), update: ColumnUpdate { default: Some(Edit::Set("NOW( )".into())), ..Default::default() } })], None).unwrap();
    let c = &s.project.schema.tables[&t].columns[1];
    assert_eq!((c.data_type.as_str(), c.default.as_deref()), ("timestamptz", Some("now()")));
    for bad in [
        ModelOp::AddColumn { table: t.clone(), column: col("email", "text"), position: None },
        ModelOp::AlterColumn { table: t.clone(), column: "born".into(), update: ColumnUpdate { default: Some(Edit::Set("1; DROP TABLE x".into())), ..Default::default() } },
        ModelOp::AddIndex { table: t.clone(), name: "customer_pkey".into(), columns: vec!["email".into()], unique: false },
        ModelOp::AddForeignKey { table: t.clone(), foreign_key: fk("f", "nope", q("store", "orders"), "id") },
        ModelOp::RenameTable { table: t.clone(), new_name: q("store", "orders") },
        ModelOp::CreateTable { table: Table::new(q("public", &"x".repeat(64))) },
    ] {
        assert!(s.apply(vec![m(bad.clone())], None).is_err(), "{bad:?} should fail");
    }
}

fn fk(name: &str, col: &str, target: QName, ref_col: &str) -> ForeignKey {
    ForeignKey {
        name: name.into(),
        columns: vec![col.into()],
        ref_table: target,
        ref_columns: vec![ref_col.into()],
        on_delete: FkAction::NoAction,
        on_update: FkAction::NoAction,
        match_full: false,
        deferrable: false,
        initially_deferred: false,
        not_valid: false,
        comment: None, annotations: vec![],
    }
}

#[test]
fn drop_column_removes_what_depends_on_it() {
    let (_dir, mut s) = session();
    s.apply(vec![m(ModelOp::DropColumn { table: q("public", "customer"), column: "id".into() })], None).unwrap();
    let t = &s.project.schema.tables[&q("public", "customer")];
    assert!(!t.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PrimaryKey { .. })));
    assert!(s.project.schema.tables[&q("store", "orders")].foreign_keys.is_empty());
    assert_eq!(s.project.diagrams["diagrams/main.yaml"].entities[0].columns.as_deref(), Some(&["email".to_string()][..]));

    s.apply(vec![m(ModelOp::DropColumn { table: q("public", "customer"), column: "email".into() })], None).unwrap();
    assert!(s.project.schema.tables[&q("public", "customer")].indexes.is_empty(), "expression index on email goes too");
    let err = s.apply(vec![m(ModelOp::DropColumn { table: q("public", "customer"), column: "price".into() })], None).unwrap_err();
    assert!(err.contains("generated"), "{err}");
}

#[test]
fn undo_redo_and_coalescing() {
    let (_dir, mut s) = session();
    let t = q("public", "customer");
    let original = s.project.schema.tables[&t].comment.clone();
    for text in ["a", "ab", "abc"] {
        s.apply(vec![m(ModelOp::SetComment { table: t.clone(), column: None, comment: Some(text.into()) })], Some("typing".into())).unwrap();
    }
    assert_eq!(s.project.schema.tables[&t].comment.as_deref(), Some("abc"));
    s.undo().unwrap();
    assert_eq!(s.project.schema.tables[&t].comment, original, "three keystrokes are one step");
    s.redo().unwrap();
    assert_eq!(s.project.schema.tables[&t].comment.as_deref(), Some("abc"));
    s.undo().unwrap();
    s.undo().unwrap(); // the AddEntities from setup
    assert!(s.project.diagrams["diagrams/main.yaml"].entities.is_empty());
    assert!(s.undo().is_err());
}

#[test]
fn undo_is_refused_after_an_external_change() {
    let (dir, mut s) = session();
    let t = q("public", "customer");
    s.apply(vec![m(ModelOp::SetComment { table: t.clone(), column: None, comment: Some("mine".into()) })], None).unwrap();
    s.save().unwrap();
    assert!(s.reload_from_disk().unwrap().0.is_none(), "own writes are not an external change");

    let path = dir.path().join("schema/public/customer.sql");
    let text = fs::read_to_string(&path).unwrap().replace("'mine'", "'theirs'");
    fs::write(&path, text).unwrap();
    let patch = s.reload_from_disk().unwrap().0.expect("external change detected");
    assert_eq!(patch.tables[0].comment.as_deref(), Some("theirs"));
    let err = s.undo().unwrap_err();
    assert!(err.contains("from outside"), "{err}");
    assert_eq!(s.project.schema.tables[&t].comment.as_deref(), Some("theirs"), "their work is kept");
}

#[test]
fn table_sql_can_be_replaced_as_text() {
    let (_dir, mut s) = session();
    let t = q("store", "orders");
    s.apply(vec![m(ModelOp::SetTableSql { table: t.clone(), sql: "CREATE TABLE store.orders (id bigint, note text); COMMENT ON TABLE store.orders IS 'x';".into() })], None).unwrap();
    assert_eq!(s.project.schema.tables[&t].columns.len(), 2);
    assert_eq!(s.project.schema.tables[&t].comment.as_deref(), Some("x"));
    for bad in ["CREATE TABLE store.other (id int)", "CREATE TABLE store.orders (id int); CREATE VIEW v AS SELECT 1", "CREATE TABLE store.orders (", ""] {
        assert!(s.apply(vec![m(ModelOp::SetTableSql { table: t.clone(), sql: bad.into() })], None).is_err(), "{bad}");
    }
}

#[test]
fn diagram_paths_cannot_escape_the_project() {
    let (_dir, mut s) = session();
    for bad in ["../x.yaml", "diagrams/../../x.yaml", "schema/x.yaml", "diagrams/x.txt", "diagrams\\x.yaml"] {
        assert!(s.apply(vec![Op::Diagram(DiagramOp::CreateDiagram { path: bad.into(), name: "x".into() })], None).is_err(), "{bad}");
    }
    s.apply(vec![Op::Diagram(DiagramOp::CreateDiagram { path: "diagrams/sales/q1.yaml".into(), name: "Q1".into() })], None).unwrap();
    s.save().unwrap();
    assert!(Path::new(&s.project.root).join("diagrams/sales/q1.yaml").exists());
}

// ── Review findings ────────────────────────────────────────────────────────────────────────────

#[test]
fn reload_while_dirty_keeps_the_external_change_and_reports_the_conflict() {
    let (dir, mut s) = session();
    let t = q("public", "customer");
    s.apply(vec![m(ModelOp::SetComment { table: t.clone(), column: None, comment: Some("mine".into()) })], None).unwrap();
    let path = dir.path().join("schema/public/customer.sql");
    let theirs = fs::read_to_string(&path).unwrap() + "\nCREATE TABLE public.z (id int);\n";
    fs::write(&path, &theirs).unwrap();
    let (patch, conflicts) = s.reload_from_disk().unwrap();
    assert_eq!(conflicts, ["schema/public/customer.sql"]);
    assert!(patch.is_some());
    assert_eq!(fs::read_to_string(&path).unwrap(), theirs, "the external edit is on disk");
    assert!(s.project.schema.tables.contains_key(&q("public", "z")));
}

#[test]
fn coalescing_stops_at_a_reload() {
    let (dir, mut s) = session();
    let t = q("public", "customer");
    s.apply(vec![m(ModelOp::SetComment { table: t.clone(), column: None, comment: Some("a".into()) })], Some("k".into())).unwrap();
    s.save().unwrap();
    let path = dir.path().join("schema/public/customer.sql");
    fs::write(&path, fs::read_to_string(&path).unwrap().replace("'a'", "'external'")).unwrap();
    s.reload_from_disk().unwrap();
    s.apply(vec![m(ModelOp::SetComment { table: t.clone(), column: None, comment: Some("b".into()) })], Some("k".into())).unwrap();
    s.undo().unwrap();
    assert_eq!(s.project.schema.tables[&t].comment.as_deref(), Some("external"), "undo goes back to the reloaded state, not past it");
}

#[test]
fn edits_to_an_invalid_diagram_are_refused() {
    let (dir, mut s) = session();
    fs::write(dir.path().join("diagrams/main.yaml"), "diagram: [unclosed").unwrap();
    s.reload_from_disk().unwrap();
    let err = s
        .apply(vec![Op::Diagram(DiagramOp::CreateDiagram { path: "diagrams/main.yaml".into(), name: "x".into() })], None)
        .unwrap_err();
    assert!(err.contains("is not valid"), "{err}");
}

#[test]
fn rename_and_drop_reach_plain_and_include_index_columns() {
    let (_dir, mut s) = session();
    let t = q("public", "customer");
    s.apply(vec![m(ModelOp::AddIndex { table: t.clone(), name: "customer_mail_idx".into(), columns: vec!["email".into()], unique: false })], None).unwrap();
    s.apply(vec![m(ModelOp::SetTableSql { table: t.clone(), sql: open_schema_core::sql::write_table(&s.project.schema.tables[&t]) + "CREATE INDEX customer_cover ON public.customer (id) INCLUDE (price);\n" })], None).unwrap();
    s.apply(vec![m(ModelOp::RenameColumn { table: t.clone(), column: "email".into(), new_name: "mail".into() })], None).unwrap();
    let ix = s.project.schema.tables[&t].indexes.iter().find(|i| i.name == "customer_mail_idx").unwrap().clone();
    assert_eq!(ix.definition, "CREATE INDEX customer_mail_idx ON public.customer (mail)");
    s.apply(vec![m(ModelOp::RenameColumn { table: t.clone(), column: "price".into(), new_name: "cost".into() })], None).unwrap();
    let cover = s.project.schema.tables[&t].indexes.iter().find(|i| i.name == "customer_cover").unwrap().definition.clone();
    assert!(cover.contains("INCLUDE (cost)"), "{cover}");
    s.apply(vec![m(ModelOp::DropColumn { table: t.clone(), column: "total".into() })], None).unwrap();
    s.apply(vec![m(ModelOp::DropColumn { table: t.clone(), column: "cost".into() })], None).unwrap();
    assert!(!s.project.schema.tables[&t].indexes.iter().any(|i| i.name == "customer_cover"), "INCLUDE-only use drops the index too");
}

#[test]
fn diagram_paths_are_normalised_and_unique() {
    let (_dir, mut s) = session();
    for alias in ["diagrams/./main.yaml", "diagrams//main.yaml", "diagrams/Main.yaml", "diagrams/a b?.yaml"] {
        assert!(s.apply(vec![Op::Diagram(DiagramOp::CreateDiagram { path: alias.into(), name: "x".into() })], None).is_err(), "{alias}");
    }
}

#[test]
fn every_edit_must_survive_a_round_trip_through_sql() {
    let (_dir, mut s) = session();
    let mut evil = open_schema_core::model::Table::new(q("public", "evil"));
    evil.indexes.push(Index { name: "i".into(), unique: false, columns: vec![], definition: "CREATE INDEX i ON public.evil (id); DROP SCHEMA public CASCADE".into(), comment: None, annotations: vec![] });
    assert!(s.apply(vec![m(ModelOp::CreateTable { table: evil })], None).is_err());
    assert!(s.apply(vec![m(ModelOp::CreateTable { table: Table::new(q("", "x")) })], None).is_err(), "empty schema");
    let t = q("public", "customer");
    for bad in [vec![Annotation::new("no at sign")], vec![Annotation::new("@note  ")]] {
        let r = s.apply(vec![m(ModelOp::SetAnnotations { table: t.clone(), column: None, annotations: bad.clone() })], None);
        assert!(r.is_err() || s.project.schema.tables[&t].annotations == bad, "{bad:?} would not survive a reload");
    }
    assert!(s.apply(vec![m(ModelOp::SetComment { table: t.clone(), column: None, comment: Some("a\0b".into()) })], None).is_err());
    let mut c = col("x", "text");
    c.collation = Some("\"C\" ; DROP TABLE t".into());
    assert!(s.apply(vec![m(ModelOp::AddColumn { table: t.clone(), column: c, position: None })], None).is_err());
}

#[test]
fn view_result_and_flags() {
    let (dir, mut s) = session();
    assert!(!s.is_dirty());
    let v = s.view();
    assert_eq!((v.name.as_str(), v.tables.len(), v.can_undo, v.can_redo), ("t", 2, true, false));
    assert_eq!(v.root, dir.path().to_string_lossy());
    let r = s.apply(vec![m(ModelOp::SetComment { table: q("public", "customer"), column: None, comment: Some("x".into()) })], None).unwrap();
    assert!(s.is_dirty());
    let res = s.result(r);
    assert!(res.can_undo && !res.can_redo && res.patch.tables.len() == 1);
    let none = s.apply(vec![m(ModelOp::SetComment { table: q("public", "customer"), column: None, comment: Some("x".into()) })], None).unwrap();
    assert!(none.tables.is_empty(), "a no-op edit produces an empty patch");
}

#[test]
fn undo_and_redo_of_creations_and_diagrams() {
    let (_dir, mut s) = session();
    let t = Table::new(q("public", "fresh"));
    s.apply(vec![m(ModelOp::CreateTable { table: t }), Op::Diagram(DiagramOp::CreateDiagram { path: "diagrams/x.yaml".into(), name: "x".into() })], None).unwrap();
    let p = s.undo().unwrap();
    assert_eq!((p.removed_tables.len(), p.removed_diagrams.len()), (1, 1));
    assert!(!s.project.schema.tables.contains_key(&q("public", "fresh")) && !s.project.diagrams.contains_key("diagrams/x.yaml"));
    s.redo().unwrap();
    assert!(s.project.diagrams.contains_key("diagrams/x.yaml"));
    for (x, y) in [(1, 1), (2, 2)] {
        s.apply(vec![Op::Diagram(DiagramOp::MoveEntities { path: "diagrams/main.yaml".into(), moves: vec![("public.customer".into(), x, y)] })], Some("drag".into())).unwrap();
    }
    s.undo().unwrap();
    assert_eq!(s.project.diagrams["diagrams/main.yaml"].entities[0].x, 0, "the drag is one step");
    s.redo().unwrap();
    // A redo whose object changed meanwhile is refused too.
    s.undo().unwrap();
    s.project.diagrams.get_mut("diagrams/main.yaml").unwrap().entities[0].x = 77;
    assert!(s.redo().unwrap_err().contains("from outside"));
    assert!(s.can_redo(), "the step is kept");
}

#[test]
fn an_edit_that_reads_back_differently_is_refused_even_without_leftovers() {
    let (_dir, mut s) = session();
    let mut t = Table::new(q("public", "renamed_on_read"));
    t.columns.push(col("id", "integer"));
    // Valid SQL for this very table, but under another name: the index would come back as `j`.
    t.indexes.push(Index { name: "i".into(), unique: false, columns: vec!["id".into()], definition: "CREATE INDEX j ON public.renamed_on_read USING btree (id)".into(), comment: None, annotations: vec![] });
    assert!(s.apply(vec![m(ModelOp::CreateTable { table: t })], None).is_err());
}

#[test]
fn a_fresh_session_has_nothing_to_undo() {
    let (dir, _s) = session();
    let s = Session::new(Project::open(dir.path()).unwrap());
    assert!(!s.can_undo() && !s.can_redo());
}

#[test]
fn an_edit_after_redo_is_its_own_step() {
    let (_dir, mut s) = session();
    let t = q("public", "customer");
    let comment = |c: &str| vec![m(ModelOp::SetComment { table: t.clone(), column: None, comment: Some(c.into()) })];
    s.apply(comment("one"), Some("k".into())).unwrap();
    s.undo().unwrap();
    s.redo().unwrap();
    s.apply(comment("two"), Some("k".into())).unwrap();
    s.undo().unwrap();
    assert_eq!(s.project.schema.tables[&t].comment.as_deref(), Some("one"));
}

#[test]
fn reload_reports_changes_to_diagrams_or_opaque_objects_alone() {
    let (dir, mut s) = session();
    fs::write(dir.path().join("diagrams/other.yaml"), open_schema_core::project::Diagram::new("Other").to_yaml()).unwrap();
    let (patch, _) = s.reload_from_disk().unwrap();
    assert!(patch.unwrap().diagrams.contains_key("diagrams/other.yaml"));
    fs::write(dir.path().join("schema/v.sql"), "CREATE VIEW public.v AS SELECT 1 AS a;\nCOMMENT ON VIEW public.v IS 'c';\n").unwrap();
    let (patch, _) = s.reload_from_disk().unwrap();
    assert!(patch.is_some());
    // The tree lists the view once, not its COMMENT.
    let objects = s.view().objects;
    assert_eq!(objects.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), ["view"]);
    assert!(s.reload_from_disk().unwrap().0.is_none());
}

#[test]
fn emptied_schema_folders_go_but_schema_itself_stays() {
    let (dir, mut s) = session();
    assert!(dir.path().join("schema/store").is_dir());
    s.apply(vec![m(ModelOp::DropTable { table: q("store", "orders") }), m(ModelOp::DropTable { table: q("public", "customer") })], None).unwrap();
    s.save().unwrap();
    assert!(!dir.path().join("schema/store").exists());
    assert!(dir.path().join("schema").is_dir());
}

#[test]
fn every_change_brings_the_current_issues() {
    let (_dir, mut s) = session();
    let t = q("public", "customer");
    let p = s.apply(vec![m(ModelOp::AlterColumn { table: t.clone(), column: "email".into(), update: ColumnUpdate { data_type: Some("datetime".into()), ..Default::default() } })], None).unwrap();
    let issues = p.issues.unwrap();
    assert!(issues.iter().any(|i| i.code == "unknown-type" && i.object.as_deref() == Some("public.customer.email")), "{issues:#?}");
    assert!(s.view().issues.iter().any(|i| i.code == "unknown-type"));
    let p = s.undo().unwrap();
    assert!(!p.issues.unwrap().iter().any(|i| i.code == "unknown-type"));
}

#[test]
fn moved_and_deleted_diagrams_reach_the_disk_and_undo() {
    let (dir, mut s) = session();
    let d = |op| Op::Diagram(op);
    s.apply(vec![d(DiagramOp::RenameDiagram { path: "diagrams/main.yaml".into(), name: "Tutto".into(), new_path: Some("diagrams/folder/all.yaml".into()) })], None).unwrap();
    s.save().unwrap();
    assert!(!dir.path().join("diagrams/main.yaml").exists());
    assert!(fs::read_to_string(dir.path().join("diagrams/folder/all.yaml")).unwrap().starts_with("diagram: Tutto"));
    s.apply(vec![d(DiagramOp::DeleteDiagram { path: "diagrams/folder/all.yaml".into() })], None).unwrap();
    s.save().unwrap();
    assert!(!dir.path().join("diagrams/folder/all.yaml").exists());
    s.undo().unwrap();
    s.undo().unwrap();
    s.save().unwrap();
    assert!(dir.path().join("diagrams/main.yaml").exists());
}

#[test]
fn a_rename_updates_keys_indexes_diagrams_and_flags_objects_kept_as_text() {
    let (dir, mut s) = session();
    fs::write(dir.path().join("schema/v.sql"), "CREATE VIEW public.v_customer AS SELECT id FROM public.customer;\n").unwrap();
    s.reload_from_disk().unwrap();
    let p = s.apply(vec![m(ModelOp::RenameTable { table: q("public", "customer"), new_name: q("public", "client") })], None).unwrap();
    let t = &s.project.schema.tables;
    assert_eq!(t[&q("store", "orders")].foreign_keys[0].ref_table, q("public", "client"));
    assert!(t[&q("public", "client")].indexes[0].definition.contains("ON public.client"));
    assert!(s.project.diagrams["diagrams/main.yaml"].entities.iter().any(|e| e.table == "public.client"));
    let stale: Vec<_> = p.issues.unwrap().into_iter().filter(|i| i.code == "stale-reference").collect();
    assert_eq!(stale.len(), 1, "{stale:#?}");
    assert_eq!((stale[0].object.as_deref(), stale[0].fix.as_deref()), (Some("public.v_customer"), Some("public.client")));
    // Fixing the view by hand clears the warning.
    s.save().unwrap();
    fs::write(dir.path().join("schema/public/views/v_customer.sql"), "CREATE VIEW public.v_customer AS SELECT id FROM public.client;\n").unwrap();
    s.reload_from_disk().unwrap();
    assert!(!s.view().issues.iter().any(|i| i.code == "stale-reference"));
}

#[test]
fn orphan_entities_follow_the_current_diagrams() {
    let (_dir, mut s) = session();
    let ghost = Entity { ai: None, table: "public.ghost".into(), x: 0, y: 0, color: None, columns: None };
    s.apply(vec![Op::Diagram(DiagramOp::CreateDiagram { path: "diagrams/x.yaml".into(), name: "X".into() }), Op::Diagram(DiagramOp::AddEntities { path: "diagrams/x.yaml".into(), entities: vec![ghost] })], None).unwrap();
    assert!(s.view().issues.iter().any(|i| i.code == "orphan-entity" && i.object.as_deref() == Some("public.ghost")));
    let p = s.apply(vec![Op::Diagram(DiagramOp::DeleteDiagram { path: "diagrams/x.yaml".into() })], None).unwrap();
    assert!(!p.issues.unwrap().iter().any(|i| i.code == "orphan-entity"));
}

#[test]
fn reload_sees_a_changed_view_text() {
    let (dir, mut s) = session();
    fs::write(dir.path().join("schema/v.sql"), "CREATE VIEW public.v AS SELECT 1 AS a;\n").unwrap();
    s.reload_from_disk().unwrap();
    s.save().unwrap();
    fs::write(dir.path().join("schema/public/views/v.sql"), "CREATE VIEW public.v AS SELECT 2 AS a;\n").unwrap();
    let (patch, _) = s.reload_from_disk().unwrap();
    assert!(patch.is_some_and(|p| p.objects.is_some()));
}

#[test]
fn file_issues_stay_next_to_the_live_ones() {
    let (dir, mut s) = session();
    fs::write(dir.path().join("schema/broken.sql"), "CREATE TABLE (").unwrap();
    s.reload_from_disk().unwrap();
    assert!(s.view().issues.iter().any(|i| i.code == "invalid-file"));
}

#[test]
fn a_pull_with_local_edits_accepts_what_came_with_git_and_marks_only_the_local_edit() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    let file = dir.path().join("schema/all.sql");
    let base = "CREATE TABLE public.t (id bigint, a text);\n";
    fs::write(&file, base).unwrap();
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    let old = s.state();
    // Files now: a column from a pull (b) and an uncommitted local one (c).
    fs::write(&file, base.replace("a text", "a text, b text")).unwrap();
    s.reload_from_disk().unwrap();
    let new = s.state();
    fs::write(&file, base.replace("a text", "a text, b text, c text")).unwrap();
    s.reload_from_disk().unwrap();
    s.accept_range(&old, &new).unwrap();
    s.mark_external().unwrap();
    let items = s.review();
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(format!("{:?}", items[0].target).contains("\"c\"") && items[0].mark.as_ref().unwrap().from == "esterna");
    assert!(s.accepted().unwrap().tables[&q("public", "t")].columns.iter().any(|c| c.name == "b"));
    // The same range again changes nothing; a session without an Accepted state ignores it.
    s.accept_range(&new, &new).unwrap();
    Session::new(Project::open(dir.path()).unwrap()).accept_range(&old, &new).unwrap();
}

#[test]
fn rename_onto_a_file_created_outside() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    let tables = dir.path().join("schema/public");
    fs::create_dir_all(&tables).unwrap();
    fs::write(tables.join("a.sql"), "CREATE TABLE public.a (id int PRIMARY KEY, precious text);").unwrap();
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    s.save().unwrap();

    // In the app: a → b. Before the save, someone else (git pull, editor, agent) creates b.sql.
    s.apply(vec![m(ModelOp::RenameTable { table: q("public", "a"), new_name: q("public", "b") })], None).unwrap();
    fs::write(tables.join("b.sql"), "CREATE TABLE public.b (other int PRIMARY KEY);").unwrap();
    assert_eq!(s.save().unwrap().conflicts, ["schema/public/b.sql"]);
    assert!(fs::read_to_string(tables.join("a.sql")).unwrap().contains("precious"));

    // The conflict is reported again on reload, and both tables are there.
    let (_, conflicts) = s.reload_from_disk().unwrap();
    assert_eq!(conflicts, ["schema/public/b.sql"]);
    assert!(s.project.schema.tables.contains_key(&q("public", "a")) && s.project.schema.tables.contains_key(&q("public", "b")));
}

#[test]
fn a_dropped_table_does_not_come_back_after_a_conflict_on_another() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    let tables = dir.path().join("schema/public");
    fs::create_dir_all(&tables).unwrap();
    fs::write(tables.join("a.sql"), "CREATE TABLE public.a (precious text);").unwrap();
    fs::write(tables.join("c.sql"), "CREATE TABLE public.c (y int);").unwrap();
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    s.apply(vec![m(ModelOp::RenameTable { table: q("public", "a"), new_name: q("public", "b") })], None).unwrap();
    s.apply(vec![m(ModelOp::DropTable { table: q("public", "c") })], None).unwrap();
    fs::write(tables.join("b.sql"), "CREATE TABLE public.b (other int);").unwrap();
    assert_eq!(s.save().unwrap().conflicts, ["schema/public/b.sql"]);
    s.reload_from_disk().unwrap();
    assert!(s.project.schema.tables.contains_key(&q("public", "a")));
    assert!(!s.project.schema.tables.contains_key(&q("public", "c")));
}

/// A Project with the given files under `schema/`.
fn files(files: &[(&str, &str)]) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    for (path, sql) in files {
        let path = dir.path().join("schema").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, sql).unwrap();
    }
    let s = Session::new(Project::open(dir.path()).unwrap());
    (dir, s)
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap_or_default()
}

fn drop_table(name: &str) -> Op {
    m(ModelOp::DropTable { table: q("public", name) })
}

fn rename_table(from: &str, to: &str) -> Op {
    m(ModelOp::RenameTable { table: q("public", from), new_name: q("public", to) })
}

fn outside(root: &Path, path: &str, sql: &str) {
    fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    fs::write(root.join(path), sql).unwrap();
}

fn has(s: &Session, name: &str) -> bool {
    s.project.schema.tables.contains_key(&q("public", name))
}

#[test]
fn a_drop_from_a_file_with_several_tables_holds_while_another_of_them_is_in_conflict() {
    let dump = "SET statement_timeout = 0;\n\n-- kept by hand\nCREATE TABLE public.a (precious text);\n\n-- @flag old\nCREATE TABLE public.c (y int PRIMARY KEY);\nCREATE INDEX c_y_idx ON public.c (y);\nCOMMENT ON TABLE public.c IS 'gone; all of it';\n\n-- @flag keep\nCREATE TABLE public.e (z int);\n";
    let (dir, mut s) = files(&[("dump.sql", dump)]);
    s.apply(vec![rename_table("a", "b"), drop_table("c")], None).unwrap();
    outside(dir.path(), "schema/public/b.sql", "CREATE TABLE public.b (other int);");
    let r = s.save().unwrap();
    assert_eq!(r.conflicts, ["schema/public/b.sql"], "{r:?}");
    let left = read(dir.path(), "schema/dump.sql");
    assert!(left.contains("precious") && left.contains("-- kept by hand") && left.contains("public.e") && left.contains("SET statement_timeout"), "{left}");
    assert!(!left.contains("public.c") && !left.contains("@flag old") && left.contains("@flag keep"), "{left}");
    s.reload_from_disk().unwrap();
    assert!(has(&s, "a") && has(&s, "b") && has(&s, "e") && !has(&s, "c"));
}

/// The cut would be wrong here (the statements are not in the file as they are read): the file is
/// kept whole.
#[test]
fn a_held_file_that_cannot_be_cut_exactly_is_kept_whole() {
    let dump = "create schema s create table a (precious text) create table c (y int);";
    let (dir, mut s) = files(&[("dump.sql", dump)]);
    let n = |t: &str| q("s", t);
    s.apply(vec![m(ModelOp::RenameTable { table: n("a"), new_name: n("b") }), m(ModelOp::DropTable { table: n("c") })], None).unwrap();
    outside(dir.path(), "schema/s/b.sql", "CREATE TABLE s.b (other int);");
    assert_eq!(s.save().unwrap().conflicts, ["schema/s/b.sql"]);
    assert_eq!(read(dir.path(), "schema/dump.sql"), dump);
}

#[test]
fn a_drop_holds_when_a_table_of_the_same_file_is_split_into_a_conflict() {
    let (dir, mut s) = files(&[("dump.sql", "CREATE TABLE public.a (precious text);\nCREATE TABLE public.c (y int);\n")]);
    s.apply(vec![drop_table("c")], None).unwrap();
    outside(dir.path(), "schema/public/a.sql", "CREATE TABLE public.a (other int);");
    assert_eq!(s.save().unwrap().conflicts, ["schema/public/a.sql"]);
    s.reload_from_disk().unwrap();
    assert!(read(dir.path(), "schema/dump.sql").contains("precious"));
    assert!(!has(&s, "c"));
}

#[test]
fn a_table_that_moves_to_a_file_in_conflict_stays_while_a_dropped_one_goes() {
    let (dir, mut s) = files(&[("public/a.sql", "CREATE TABLE public.a (precious text);"), ("public/c.sql", "CREATE TABLE public.c (y int);"), ("public/e.sql", "CREATE TABLE public.e (kept int);")]);
    // `e` gets the name of `c`, which was dropped, and `a` one whose file appears outside.
    s.apply(vec![drop_table("c"), rename_table("e", "c"), rename_table("a", "b")], None).unwrap();
    outside(dir.path(), "schema/public/b.sql", "CREATE TABLE public.b (other int);");
    let r = s.save().unwrap();
    assert_eq!(r.conflicts, ["schema/public/b.sql"], "{r:?}");
    // The table renamed with success leaves its old file.
    assert_eq!(r.deleted, ["schema/public/e.sql"], "{r:?}");
    assert!(read(dir.path(), "schema/public/c.sql").contains("kept"));
    assert!(read(dir.path(), "schema/public/a.sql").contains("precious"));
}

/// `a` goes to `b`, which cannot be written, and `c` takes its name: `a.sql` must not be rewritten.
#[test]
fn a_name_taken_over_does_not_overwrite_the_table_that_had_it() {
    let (dir, mut s) = files(&[("public/a.sql", "CREATE TABLE public.a (precious text);"), ("public/c.sql", "CREATE TABLE public.c (y int);")]);
    s.apply(vec![rename_table("a", "b"), rename_table("c", "a")], None).unwrap();
    outside(dir.path(), "schema/public/b.sql", "CREATE TABLE public.b (other int);");
    assert_eq!(s.save().unwrap().conflicts, ["schema/public/b.sql"]);
    assert!(read(dir.path(), "schema/public/a.sql").contains("precious"));
    assert!(read(dir.path(), "schema/public/c.sql").contains("y int"));

    // Once the other file is gone, the same save goes through.
    fs::remove_file(dir.path().join("schema/public/b.sql")).unwrap();
    assert!(s.save().unwrap().conflicts.is_empty());
    assert!(read(dir.path(), "schema/public/b.sql").contains("precious"));
    assert!(read(dir.path(), "schema/public/a.sql").contains("y int"));
    assert!(!dir.path().join("schema/public/c.sql").exists());
}

#[test]
fn tables_that_swap_names_are_saved() {
    let (dir, mut s) = files(&[("public/a.sql", "CREATE TABLE public.a (one int);"), ("public/c.sql", "CREATE TABLE public.c (two int);")]);
    s.apply(vec![rename_table("a", "t"), rename_table("c", "a"), rename_table("t", "c")], None).unwrap();
    s.save().unwrap();
    assert!(read(dir.path(), "schema/public/a.sql").contains("two"));
    assert!(read(dir.path(), "schema/public/c.sql").contains("one"));
}

#[test]
fn an_undone_drop_is_no_longer_a_drop() {
    let (dir, mut s) = files(&[("public/c.sql", "CREATE TABLE public.c (precious text);")]);
    s.apply(vec![drop_table("c")], None).unwrap();
    s.undo().unwrap();
    s.apply(vec![rename_table("c", "d")], None).unwrap();
    outside(dir.path(), "schema/public/d.sql", "CREATE TABLE public.d (other int);");
    assert_eq!(s.save().unwrap().conflicts, ["schema/public/d.sql"]);
    assert!(read(dir.path(), "schema/public/c.sql").contains("precious"));
}

/// Grants and views are kept as text: they stay, or move only once their new file is written.
#[test]
fn a_drop_with_views_and_grants_around_a_conflict() {
    let (dir, mut s) = files(&[("dump.sql", "CREATE TABLE public.a (precious text);\nCREATE VIEW public.v AS SELECT 1;\nGRANT SELECT ON public.a TO reader;\n"), ("public/c.sql", "CREATE TABLE public.c (y int);\nGRANT SELECT ON public.c TO reader;\n")]);
    s.apply(vec![drop_table("c")], None).unwrap();
    outside(dir.path(), "schema/public/views/v.sql", "CREATE VIEW public.v AS SELECT 2;");
    assert_eq!(s.save().unwrap().conflicts, ["schema/public/views/v.sql"]);
    assert!(read(dir.path(), "schema/dump.sql").contains("SELECT 1"));
    let c = read(dir.path(), "schema/public/c.sql");
    assert!(!c.contains("CREATE TABLE") && c.contains("GRANT SELECT ON public.c"), "{c}");
}

#[test]
fn a_deleted_diagram_does_not_come_back_after_a_conflict_on_another() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    for name in ["gone", "moved"] {
        outside(dir.path(), &format!("diagrams/{name}.yaml"), &format!("diagram: {name}\n"));
    }
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    let d = |op| Op::Diagram(op);
    s.apply(vec![d(DiagramOp::DeleteDiagram { path: "diagrams/gone.yaml".into() }), d(DiagramOp::RenameDiagram { path: "diagrams/moved.yaml".into(), name: "moved".into(), new_path: Some("diagrams/new.yaml".into()) })], None).unwrap();
    outside(dir.path(), "diagrams/new.yaml", "diagram: theirs\n");
    assert_eq!(s.save().unwrap().conflicts, ["diagrams/new.yaml"]);
    s.reload_from_disk().unwrap();
    assert_eq!(s.project.diagrams.keys().collect::<Vec<_>>(), ["diagrams/moved.yaml", "diagrams/new.yaml"]);
}

/// A diagram goes to a file that cannot be written and another takes its path: the file is kept.
#[test]
fn a_diagram_path_taken_over_does_not_overwrite_the_diagram_that_had_it() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    for name in ["one", "two"] {
        outside(dir.path(), &format!("diagrams/{name}.yaml"), &format!("diagram: {name}\n"));
    }
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    let rename = |from: &str, to: &str, name: &str| Op::Diagram(DiagramOp::RenameDiagram { path: format!("diagrams/{from}.yaml"), name: name.into(), new_path: Some(format!("diagrams/{to}.yaml")) });
    s.apply(vec![rename("one", "three", "one"), rename("two", "one", "two")], None).unwrap();
    outside(dir.path(), "diagrams/three.yaml", "diagram: theirs\n");
    assert_eq!(s.save().unwrap().conflicts, ["diagrams/three.yaml"]);
    assert!(read(dir.path(), "diagrams/one.yaml").contains("one"));
    assert!(read(dir.path(), "diagrams/two.yaml").contains("two"));
}

fn create(name: &str, col: &str) -> Op {
    let sql = format!("CREATE TABLE public.{name} ({col} int);");
    let table = assemble(vec![(String::new(), parse_file(&sql).unwrap().0)]).0.tables.into_values().next().unwrap();
    m(ModelOp::CreateTable { table })
}

/// A save that was only half done, then a new table with a name that save freed (`first` dropped it
/// or gave it away): the new table is not the old one, and its file must not go.
#[test]
fn a_name_freed_by_a_half_done_save_can_be_used_again() {
    for first in [drop_table("c"), rename_table("c", "e")] {
        let (dir, mut s) = files(&[("public/a.sql", "CREATE TABLE public.a (x int);"), ("public/c.sql", "CREATE TABLE public.c (y int);")]);
        s.apply(vec![rename_table("a", "b"), first], None).unwrap();
        outside(dir.path(), "schema/public/b.sql", "CREATE TABLE public.b (other int);");
        assert_eq!(s.save().unwrap().conflicts, ["schema/public/b.sql"]);
        s.apply(vec![create("c", "precious")], None).unwrap();
        assert_eq!(s.save().unwrap().written, ["schema/public/c.sql"]);
        s.apply(vec![rename_table("c", "d")], None).unwrap();
        outside(dir.path(), "schema/public/d.sql", "CREATE TABLE public.d (other int);");
        assert_eq!(s.save().unwrap().conflicts, ["schema/public/b.sql", "schema/public/d.sql"]);
        assert!(read(dir.path(), "schema/public/c.sql").contains("precious"));
        // And once dropped it goes, although the other conflicts are still there.
        s.apply(vec![drop_table("d")], None).unwrap();
        s.save().unwrap();
        assert!(!dir.path().join("schema/public/c.sql").exists());
    }
}

#[test]
fn a_diagram_path_freed_by_a_half_done_save_can_be_used_again() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    for name in ["a", "c"] {
        outside(dir.path(), &format!("diagrams/{name}.yaml"), &format!("diagram: {name}\n"));
    }
    let path = |n: &str| format!("diagrams/{n}.yaml");
    let rename = |from: &str, to: &str, name: &str| Op::Diagram(DiagramOp::RenameDiagram { path: path(from), name: name.into(), new_path: Some(path(to)) });
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    s.apply(vec![rename("a", "b", "a"), Op::Diagram(DiagramOp::DeleteDiagram { path: path("c") })], None).unwrap();
    outside(dir.path(), "diagrams/b.yaml", "diagram: theirs\n");
    s.save().unwrap();
    s.apply(vec![Op::Diagram(DiagramOp::CreateDiagram { path: path("c"), name: "precious".into() })], None).unwrap();
    s.save().unwrap();
    s.apply(vec![rename("c", "d", "precious")], None).unwrap();
    outside(dir.path(), "diagrams/d.yaml", "diagram: theirs\n");
    s.save().unwrap();
    assert!(read(dir.path(), "diagrams/c.yaml").contains("precious"));
}

/// Random edits, saves, reloads and files that appear or go outside. A table that is in the Project
/// and was on disk before a save is on disk after it, and a table that was removed does not come
/// back when the folder is read again (not checked while a table is defined twice: then a file is kept
/// when in doubt). The first column of each table says which one it is.
#[test]
fn no_save_loses_a_table_or_brings_one_back() {
    fn texts(dir: &Path) -> String {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
        entries.map(|p| if p.is_dir() { texts(&p) } else { fs::read_to_string(p).unwrap() }).collect()
    }
    fn keys(s: &Session) -> Vec<String> {
        s.project.schema.tables.values().map(|t| t.columns[0].name.clone()).collect()
    }
    let names = ["a", "b", "c", "d", "e"];
    for seed in 1..=200u64 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut pick = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        let (dir, mut s) = files(&[("dump.sql", "CREATE TABLE public.a (k1_ int);\nCREATE TABLE public.b (k2_ int);\n"), ("public/c.sql", "CREATE TABLE public.c (k3_ int);")]);
        let (mut next, mut log) = (3, vec![]);
        for _ in 0..30 {
            let mut op = || match pick(4) {
                0 => {
                    next += 1;
                    create(names[pick(5)], &format!("k{next}_"))
                }
                1 => drop_table(names[pick(5)]),
                _ => rename_table(names[pick(5)], names[pick(5)]),
            };
            let (one, two) = (op(), op());
            let file = format!("schema/public/{}.sql", names[pick(5)]);
            let theirs = read(dir.path(), &file).contains("theirs");
            let action = pick(11);
            let what = match action {
                0..=3 => format!("{one:?} {}", s.apply(vec![one.clone()], None).is_ok()),
                4 => format!("{one:?} {two:?} {}", s.apply(vec![one.clone(), two.clone()], None).is_ok()),
                5 => format!("undo {}", s.undo().is_ok()),
                6 => format!("redo {}", s.redo().is_ok()),
                7 if theirs => format!("- {file} {:?}", fs::remove_file(dir.path().join(&file))),
                7 if !dir.path().join(&file).exists() => {
                    outside(dir.path(), &file, "CREATE TABLE public.theirs (o int);");
                    format!("+ {file}")
                }
                _ => {
                    let (before, held) = (texts(&dir.path().join("schema")), keys(&s));
                    let twice = !s.project.schema.opaque.is_empty();
                    let what = if action == 8 { format!("reload {:?}", s.reload_from_disk().unwrap().1) } else { format!("{:?}", s.save().unwrap()) };
                    log.push(what);
                    let after = texts(&dir.path().join("schema"));
                    let lost = held.iter().find(|k| before.contains(*k) && !after.contains(*k));
                    let back = keys(&s).into_iter().find(|k| k != "o" && !held.contains(k) && !twice);
                    assert!(lost.is_none() && back.is_none(), "seed {seed}: lost {lost:?}, back {back:?}\n{}", log.join("\n"));
                    continue;
                }
            };
            log.push(format!("{what} -> {:?}", s.project.schema.tables.iter().map(|(n, t)| format!("{}={}", n.name, t.columns[0].name)).collect::<Vec<_>>()));
        }
    }
}

/// What has no file of its own goes to `_other.sql`: when that one is not valid SQL, to another one.
#[test]
fn an_object_without_a_file_is_saved_next_to_an_invalid_one() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "x").unwrap();
    let write = |p: &str, t: &str| {
        let f = dir.path().join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    };
    write("schema/_other.sql", "CREATE TABEL nope;");
    write("schema/public/views/v.sql", "CREATE VIEW public.v AS SELECT 1 AS a;");
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    let sql = "CREATE TRIGGER g INSTEAD OF INSERT ON public.v FOR EACH ROW EXECUTE FUNCTION public.f(); CREATE TRIGGER h INSTEAD OF DELETE ON public.v FOR EACH ROW EXECUTE FUNCTION public.f();";
    s.apply(vec![Op::Model(ModelOp::AddObjects { sql: sql.into() })], None).unwrap();
    let r = s.save().unwrap();
    assert!(r.skipped.is_empty() && r.written.contains(&"schema/_other~2.sql".to_string()) && !r.written.contains(&"schema/_other~3.sql".to_string()), "{r:?}");
    assert_eq!(std::fs::read_to_string(dir.path().join("schema/_other.sql")).unwrap(), "CREATE TABEL nope;");
    let mut again = Project::open(dir.path()).unwrap();
    assert_eq!(again.schema.opaque.iter().filter(|o| o.kind == "trigger").count(), 2);
    assert!(again.save().unwrap().written.is_empty());
}
