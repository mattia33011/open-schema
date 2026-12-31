//! Every operation: its effect and every way it can be refused.
use open_schema_core::model::*;
use open_schema_core::ops::*;
use open_schema_core::project::diagram::{Area, Color, Entity, Note};
use open_schema_core::project::Diagram;

fn q(n: &str) -> QName {
    QName::new("public", n)
}

fn col(name: &str, ty: &str) -> Column {
    Column { not_null_name: None, native_options: vec![], name: name.into(), data_type: ty.into(), not_null: false, default: None, identity: None, generated: None, collation: None, comment: None, annotations: vec![] }
}

fn fk(name: &str, cols: &[&str], to: &str, refs: &[&str]) -> ForeignKey {
    ForeignKey {
        name: name.into(),
        columns: cols.iter().map(|s| s.to_string()).collect(),
        ref_table: q(to),
        ref_columns: refs.iter().map(|s| s.to_string()).collect(),
        on_delete: FkAction::NoAction,
        on_update: FkAction::NoAction,
        match_full: false,
        deferrable: false,
        initially_deferred: false,
        not_valid: false,
        comment: None, annotations: vec![],
    }
}

fn state() -> State {
    let mut s = State::default();
    let mut a = Table::new(q("a"));
    a.columns = vec![col("id", "int"), col("x", "text")];
    a.constraints.push(Constraint { native_options: vec![], name: "a_pkey".into(), kind: ConstraintKind::PrimaryKey { columns: vec!["id".into()] }, comment: None, annotations: vec![] });
    let mut b = Table::new(q("b"));
    b.columns = vec![col("id", "int"), col("a_id", "int"), col("parent", "int")];
    b.foreign_keys.push(fk("b_a", &["a_id"], "a", &["id"]));
    b.foreign_keys.push(fk("b_self", &["parent"], "b", &["id"]));
    s.tables.insert(a.name.clone(), a);
    s.tables.insert(b.name.clone(), b);
    let mut d = Diagram::new("D");
    d.entities = vec![Entity { ai: None, table: "public.a".into(), x: 0, y: 0, color: None, columns: None }, Entity { ai: None, table: "public.b".into(), x: 9, y: 9, color: None, columns: None }];
    d.areas = vec![Area { ai: None, name: "Z".into(), color: None, tables: vec!["public.a".into()] }];
    d.notes = vec![Note { ai: None, text: "n".into(), x: 0, y: 0, color: None, attach: Some("public.a".into()) }];
    s.diagrams.insert("diagrams/d.yaml".into(), d);
    s
}

fn ok(s: &mut State, op: ModelOp) {
    apply_model_op(s, op.clone()).unwrap_or_else(|e| panic!("{op:?}: {e}"));
}

fn err(s: &mut State, op: ModelOp) -> String {
    apply_model_op(s, op.clone()).expect_err(&format!("{op:?} should fail"))
}

#[test]
fn tables_create_drop_rename() {
    let mut s = state();
    let mut t = Table::new(q("c"));
    t.columns = vec![col("g", "int")];
    t.columns[0].generated = Some(Generated { expr: "1  +  1".into(), stored: true });
    ok(&mut s, ModelOp::CreateTable { table: t.clone() });
    assert_eq!(s.tables[&q("c")].columns[0].generated.as_ref().unwrap().expr, "1 + 1");
    assert!(err(&mut s, ModelOp::CreateTable { table: t }).contains("already exists"));
    let mut bad = Table::new(q("d"));
    let mut c = col("i", "int");
    c.identity = Some(Identity::Always);
    c.default = Some("1".into());
    bad.columns = vec![c];
    assert!(err(&mut s, ModelOp::CreateTable { table: bad }).contains("IDENTITY"));

    ok(&mut s, ModelOp::RenameTable { table: q("b"), new_name: QName::new("store", "bb") });
    let bb = &s.tables[&QName::new("store", "bb")];
    assert_eq!(bb.foreign_keys[1].ref_table, QName::new("store", "bb"), "self reference follows");
    assert!(bb.annotations.is_empty(), "no @prior across schemas");
    assert!(err(&mut s, ModelOp::RenameTable { table: q("nope"), new_name: q("z") }).contains("does not exist"));

    ok(&mut s, ModelOp::DropTable { table: q("a") });
    assert!(s.tables[&QName::new("store", "bb")].foreign_keys.iter().all(|f| f.ref_table != q("a")));
    let d = &s.diagrams["diagrams/d.yaml"];
    assert!(d.entities.iter().all(|e| e.table != "public.a") && d.areas[0].tables.is_empty());
    assert!(err(&mut s, ModelOp::DropTable { table: q("a") }).contains("does not exist"));
}

#[test]
fn rename_table_moves_diagram_notes_and_areas() {
    let mut s = state();
    ok(&mut s, ModelOp::RenameTable { table: q("a"), new_name: q("a2") });
    let d = &s.diagrams["diagrams/d.yaml"];
    assert_eq!(d.notes[0].attach.as_deref(), Some("public.a2"));
    assert_eq!(d.areas[0].tables, ["public.a2"]);
}

#[test]
fn columns() {
    let mut s = state();
    let t = q("a");
    ok(&mut s, ModelOp::AlterColumn {
        table: t.clone(),
        column: "x".into(),
        update: ColumnUpdate {
            data_type: Some("varchar(10)".into()),
            not_null: Some(true),
            default: Some(Edit::Set("'a'".into())),
            identity: None,
            comment: Some(Edit::Set("c".into())),
        },
    });
    let x = &s.tables[&t].columns[1];
    assert_eq!((x.data_type.as_str(), x.not_null, x.default.as_deref(), x.comment.as_deref()), ("varchar(10)", true, Some("'a'"), Some("c")));
    ok(&mut s, ModelOp::AlterColumn { table: t.clone(), column: "x".into(), update: ColumnUpdate { data_type: None, not_null: None, default: Some(Edit::Clear), identity: Some(Edit::Set(Identity::ByDefault)), comment: Some(Edit::Clear) } });
    assert!(s.tables[&t].columns[1].identity.is_some() && s.tables[&t].columns[1].comment.is_none());
    assert!(err(&mut s, ModelOp::AlterColumn { table: t.clone(), column: "nope".into(), update: ColumnUpdate::default() }).contains("does not exist"));

    ok(&mut s, ModelOp::MoveColumn { table: t.clone(), column: "x".into(), position: 0 });
    assert_eq!(s.tables[&t].columns[0].name, "x");
    ok(&mut s, ModelOp::MoveColumn { table: t.clone(), column: "x".into(), position: 99 });
    assert_eq!(s.tables[&t].columns[1].name, "x");
    assert!(err(&mut s, ModelOp::RenameColumn { table: t.clone(), column: "x".into(), new_name: "id".into() }).contains("already exists"));
    ok(&mut s, ModelOp::RenameColumn { table: q("b"), column: "id".into(), new_name: "bid".into() });
    assert_eq!(s.tables[&q("b")].foreign_keys[1].ref_columns, ["bid"], "self FK target follows");
    ok(&mut s, ModelOp::AddColumn { table: t.clone(), column: col("y", "int"), position: Some(0) });
    assert_eq!(s.tables[&t].columns[0].name, "y");
    assert!(err(&mut s, ModelOp::DropColumn { table: t.clone(), column: "nope".into() }).contains("does not exist"));
}

#[test]
fn constraints_fks_indexes() {
    let mut s = state();
    let t = q("a");
    let pk = |n: &str, cols: &[&str]| Constraint { native_options: vec![], name: n.into(), kind: ConstraintKind::PrimaryKey { columns: cols.iter().map(|c| c.to_string()).collect() }, comment: None, annotations: vec![] };
    assert!(err(&mut s, ModelOp::AddConstraint { table: t.clone(), constraint: pk("p2", &["x"]) }).contains("primary key"));
    assert!(err(&mut s, ModelOp::AddConstraint { table: t.clone(), constraint: pk("a_pkey", &["x"]) }).contains("already used"));
    ok(&mut s, ModelOp::AddConstraint { table: t.clone(), constraint: Constraint { native_options: vec![], name: "u".into(), kind: ConstraintKind::Unique { columns: vec!["x".into()], nulls_not_distinct: true }, comment: None, annotations: vec![] } });
    assert!(err(&mut s, ModelOp::AddConstraint { table: t.clone(), constraint: Constraint { native_options: vec![], name: "u2".into(), kind: ConstraintKind::Unique { columns: vec![], nulls_not_distinct: false }, comment: None, annotations: vec![] } }).contains("At least one"));
    ok(&mut s, ModelOp::AddConstraint { table: t.clone(), constraint: Constraint { native_options: vec![], name: "ck".into(), kind: ConstraintKind::Check { expr: "ID  >  0".into() }, comment: None, annotations: vec![] } });
    assert!(s.tables[&t].constraints.iter().any(|c| c.kind == ConstraintKind::Check { expr: "id > 0".into() }));
    ok(&mut s, ModelOp::DropConstraint { table: t.clone(), name: "a_pkey".into() });
    ok(&mut s, ModelOp::AddConstraint { table: t.clone(), constraint: pk("a_pkey", &["id"]) });
    assert!(err(&mut s, ModelOp::DropConstraint { table: t.clone(), name: "nope".into() }).contains("does not exist"));

    assert!(err(&mut s, ModelOp::AddForeignKey { table: q("b"), foreign_key: fk("f", &["a_id"], "nope", &["id"]) }).contains("does not exist"));
    assert!(err(&mut s, ModelOp::AddForeignKey { table: q("b"), foreign_key: fk("f", &["a_id", "id"], "a", &["id"]) }).contains("differ in number"));
    assert!(err(&mut s, ModelOp::AddForeignKey { table: q("b"), foreign_key: fk("b_a", &["a_id"], "a", &[]) }).contains("already used"));
    ok(&mut s, ModelOp::AddForeignKey { table: q("b"), foreign_key: fk("f", &["a_id"], "a", &[]) });
    ok(&mut s, ModelOp::DropForeignKey { table: q("b"), name: "f".into() });
    assert!(err(&mut s, ModelOp::DropForeignKey { table: q("b"), name: "f".into() }).contains("does not exist"));

    ok(&mut s, ModelOp::AddIndex { table: t.clone(), name: "ix".into(), columns: vec!["x".into()], unique: true });
    assert!(s.tables[&t].indexes[0].unique);
    assert!(err(&mut s, ModelOp::AddIndex { table: t.clone(), name: "ix".into(), columns: vec!["x".into()], unique: false }).contains("already used"));
    ok(&mut s, ModelOp::DropIndex { table: t.clone(), name: "ix".into() });
    assert!(err(&mut s, ModelOp::DropIndex { table: t.clone(), name: "ix".into() }).contains("does not exist"));
}

#[test]
fn comments_annotations_and_sql_text() {
    let mut s = state();
    let t = q("a");
    ok(&mut s, ModelOp::SetComment { table: t.clone(), column: Some("x".into()), comment: Some("c".into()) });
    ok(&mut s, ModelOp::SetComment { table: t.clone(), column: None, comment: Some(String::new()) });
    assert!(s.tables[&t].comment.is_none(), "empty means none");
    ok(&mut s, ModelOp::SetAnnotations { table: t.clone(), column: Some("x".into()), annotations: vec![Annotation::new("@flag red")] });
    assert!(err(&mut s, ModelOp::SetAnnotations { table: t.clone(), column: None, annotations: vec![Annotation::new("@note a\nb")] }).contains("single line"));
    assert!(err(&mut s, ModelOp::SetTableSql { table: q("nope"), sql: "CREATE TABLE nope (a int)".into() }).contains("does not exist"));
    assert!(err(&mut s, ModelOp::SetTableSql { table: t.clone(), sql: "CREATE INDEX i ON missing (a)".into() }).contains("does not exist"));
}

#[test]
fn diagram_operations() {
    let mut s = state();
    let p = "diagrams/d.yaml".to_string();
    let e = |t: &str| Entity { ai: None, table: t.into(), x: 1, y: 2, color: None, columns: None };
    assert!(apply_diagram_op(&mut s, DiagramOp::AddEntities { path: p.clone(), entities: vec![e("public.a")] }).unwrap_err().contains("already"));
    apply_diagram_op(&mut s, DiagramOp::MoveEntities { path: p.clone(), moves: vec![("public.a".into(), 5, 6)] }).unwrap();
    assert!(apply_diagram_op(&mut s, DiagramOp::MoveEntities { path: p.clone(), moves: vec![("public.z".into(), 5, 6)] }).is_err());
    apply_diagram_op(&mut s, DiagramOp::SetEntityColor { path: p.clone(), table: "public.a".into(), color: Some(Color("#ffffff".into())) }).unwrap();
    assert!(apply_diagram_op(&mut s, DiagramOp::SetEntityColor { path: p.clone(), table: "public.z".into(), color: None }).is_err());
    apply_diagram_op(&mut s, DiagramOp::RemoveEntities { path: p.clone(), tables: vec!["public.b".into()] }).unwrap();
    apply_diagram_op(&mut s, DiagramOp::AddNote { path: p.clone(), note: Note { ai: None, text: "t".into(), x: 0, y: 0, color: None, attach: None } }).unwrap();
    let d = &s.diagrams[&p];
    assert_eq!((d.entities.len(), d.entities[0].x, d.notes.len()), (1, 5, 2));
    let note = d.notes[0].clone();
    assert!(apply_diagram_op(&mut s, DiagramOp::AddNote { path: "diagrams/nope.yaml".into(), note }).is_err());
}

#[test]
fn names_are_one_to_63_bytes_without_nul() {
    let mut s = state();
    let rename = |to: &str| ModelOp::RenameColumn { table: q("a"), column: "x".into(), new_name: to.into() };
    for bad in ["", "a\0", &"n".repeat(64)] {
        assert!(err(&mut s, rename(bad)).contains("Invalid name"), "{bad:?}");
    }
    ok(&mut s, rename(&"n".repeat(63)));
}

#[test]
fn annotation_keys() {
    for (raw, key) in [("@ab-1", Some("ab-1")), ("@a", Some("a")), ("@1a", None), ("@-a", None), ("@aB", None), ("@a_b", None)] {
        assert_eq!(Annotation::new(raw).key(), key, "{raw}");
    }
}

#[test]
fn renames_keep_other_annotations_and_newest_prior_first() {
    let mut s = state();
    let anns = |s: &State, n: &str| s.tables[&q(n)].annotations.iter().map(|a| a.raw.clone()).collect::<Vec<_>>();
    ok(&mut s, ModelOp::SetAnnotations { table: q("a"), column: None, annotations: vec![Annotation::new("@note n"), Annotation::new("@prior old")] });
    ok(&mut s, ModelOp::RenameTable { table: q("a"), new_name: q("c") });
    assert_eq!(anns(&s, "c"), ["@note n", "@prior a", "@prior old"]);
    // Back to a name it had: that entry and the newer ones go, the note stays.
    ok(&mut s, ModelOp::RenameTable { table: q("c"), new_name: q("old") });
    assert_eq!(anns(&s, "old"), ["@note n"]);
}

#[test]
fn renaming_a_table_retargets_only_its_own_self_references() {
    let mut s = state();
    ok(&mut s, ModelOp::RenameTable { table: q("b"), new_name: q("bb") });
    let fks = &s.tables[&q("bb")].foreign_keys;
    assert_eq!((fks[0].name.as_str(), &fks[0].ref_table), ("b_a", &q("a")));
    assert_eq!((fks[1].name.as_str(), &fks[1].ref_table), ("b_self", &q("bb")));
}

#[test]
fn dropping_a_column_drops_exactly_what_uses_it() {
    let mut s = state();
    ok(&mut s, ModelOp::AddConstraint { table: q("a"), constraint: Constraint { native_options: vec![], name: "a_x_key".into(), kind: ConstraintKind::Unique { columns: vec!["x".into()], nulls_not_distinct: false }, comment: None, annotations: vec![] } });
    for (name, expr) in [("a_x_check", "x <> ''"), ("a_id_check", "id > 0")] {
        ok(&mut s, ModelOp::AddConstraint { table: q("a"), constraint: Constraint { native_options: vec![], name: name.into(), kind: ConstraintKind::Check { expr: expr.into() }, comment: None, annotations: vec![] } });
    }
    ok(&mut s, ModelOp::AddIndex { table: q("a"), name: "a_x_ix".into(), columns: vec!["x".into()], unique: false });
    ok(&mut s, ModelOp::AddIndex { table: q("a"), name: "a_id_ix".into(), columns: vec!["id".into()], unique: false });
    ok(&mut s, ModelOp::AddColumn { table: q("b"), column: col("ax", "text"), position: None });
    ok(&mut s, ModelOp::AddForeignKey { table: q("b"), foreign_key: fk("b_ax", &["ax"], "a", &["x"]) });
    ok(&mut s, ModelOp::AddForeignKey { table: q("a"), foreign_key: fk("a_x_self", &["x"], "a", &["id"]) });
    ok(&mut s, ModelOp::DropColumn { table: q("a"), column: "x".into() });
    let a = &s.tables[&q("a")];
    assert_eq!(a.constraints.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["a_pkey", "a_id_check"]);
    assert_eq!(a.indexes.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["a_id_ix"]);
    assert!(a.foreign_keys.is_empty());
    let b = &s.tables[&q("b")];
    assert_eq!(b.foreign_keys.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b_a", "b_self"]);
}

#[test]
fn dropping_a_foreign_key_keeps_the_others() {
    let mut s = state();
    ok(&mut s, ModelOp::DropForeignKey { table: q("b"), name: "b_a".into() });
    assert_eq!(s.tables[&q("b")].foreign_keys.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b_self"]);
}

#[test]
fn a_removed_entity_can_be_added_back_once() {
    let mut s = state();
    let p = "diagrams/d.yaml".to_string();
    let add = || DiagramOp::AddEntities { path: p.clone(), entities: vec![Entity { ai: None, table: "public.b".into(), x: 1, y: 1, color: None, columns: None }] };
    apply_diagram_op(&mut s, DiagramOp::RemoveEntities { path: p.clone(), tables: vec!["public.b".into()] }).unwrap();
    apply_diagram_op(&mut s, add()).unwrap();
    assert!(apply_diagram_op(&mut s, add()).unwrap_err().contains("already in the diagram"));
}

#[test]
fn diagram_management() {
    use open_schema_core::project::diagram::Show;
    let mut s = state();
    let p = "diagrams/d.yaml".to_string();
    let op = |s: &mut State, o: DiagramOp| apply_diagram_op(s, o);
    // Rename and move to a folder; refused onto a taken path or with an empty name.
    op(&mut s, DiagramOp::CreateDiagram { path: "diagrams/x.yaml".into(), name: "X".into() }).unwrap();
    assert!(op(&mut s, DiagramOp::RenameDiagram { path: p.clone(), name: "N".into(), new_path: Some("diagrams/X.yaml".into()) }).unwrap_err().contains("already exists"));
    assert!(s.diagrams.contains_key(&p), "a refused move keeps the diagram");
    assert!(op(&mut s, DiagramOp::RenameDiagram { path: p.clone(), name: " ".into(), new_path: None }).is_err());
    assert!(op(&mut s, DiagramOp::RenameDiagram { path: p.clone(), name: "N".into(), new_path: Some("elsewhere/a.yaml".into()) }).is_err());
    op(&mut s, DiagramOp::RenameDiagram { path: p.clone(), name: "Vendite".into(), new_path: None }).unwrap();
    assert_eq!(s.diagrams[&p].name, "Vendite");
    let moved = "diagrams/sales/vendite.yaml".to_string();
    op(&mut s, DiagramOp::RenameDiagram { path: p.clone(), name: "Vendite".into(), new_path: Some(moved.clone()) }).unwrap();
    assert!(!s.diagrams.contains_key(&p) && s.diagrams[&moved].entities.len() == 2);
    assert!(op(&mut s, DiagramOp::RenameDiagram { path: p.clone(), name: "x".into(), new_path: None }).is_err());

    op(&mut s, DiagramOp::SetShow { path: moved.clone(), show: Show::Keys }).unwrap();
    op(&mut s, DiagramOp::SetEntityColumns { path: moved.clone(), table: "public.a".into(), columns: Some(vec!["id".into()]) }).unwrap();
    assert!(op(&mut s, DiagramOp::SetEntityColumns { path: moved.clone(), table: "public.zz".into(), columns: None }).is_err());
    let d = &s.diagrams[&moved];
    assert_eq!((d.show, d.entities[0].columns.clone()), (Show::Keys, Some(vec!["id".to_string()])));

    // Areas by name.
    let area = |n: &str| Area { ai: None, name: n.into(), color: None, tables: vec!["public.b".into()] };
    op(&mut s, DiagramOp::AddArea { path: moved.clone(), area: area("Ordini") }).unwrap();
    assert!(op(&mut s, DiagramOp::AddArea { path: moved.clone(), area: area("Ordini") }).is_err());
    assert!(op(&mut s, DiagramOp::AddArea { path: moved.clone(), area: area(" ") }).is_err());
    assert!(op(&mut s, DiagramOp::UpdateArea { path: moved.clone(), name: "Ordini".into(), area: area("Z") }).unwrap_err().contains("already exists"));
    op(&mut s, DiagramOp::UpdateArea { path: moved.clone(), name: "Ordini".into(), area: area("Vendite") }).unwrap();
    assert!(op(&mut s, DiagramOp::UpdateArea { path: moved.clone(), name: "Nope".into(), area: area("Q") }).is_err());
    assert!(op(&mut s, DiagramOp::UpdateArea { path: moved.clone(), name: "Vendite".into(), area: area("") }).is_err());
    op(&mut s, DiagramOp::RemoveArea { path: moved.clone(), name: "Vendite".into() }).unwrap();
    assert!(op(&mut s, DiagramOp::RemoveArea { path: moved.clone(), name: "Vendite".into() }).is_err());
    assert_eq!(s.diagrams[&moved].areas.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Z"]);

    // Notes by index.
    let note = |t: &str| Note { ai: None, text: t.into(), x: 1, y: 2, color: None, attach: None };
    op(&mut s, DiagramOp::UpdateNote { path: moved.clone(), index: 0, note: note("nuova") }).unwrap();
    assert_eq!(s.diagrams[&moved].notes[0].text, "nuova");
    assert!(op(&mut s, DiagramOp::UpdateNote { path: moved.clone(), index: 9, note: note("x") }).is_err());
    assert!(op(&mut s, DiagramOp::RemoveNote { path: moved.clone(), index: 1 }).is_err());
    op(&mut s, DiagramOp::RemoveNote { path: moved.clone(), index: 0 }).unwrap();
    assert!(s.diagrams[&moved].notes.is_empty());

    op(&mut s, DiagramOp::DeleteDiagram { path: moved.clone() }).unwrap();
    assert!(op(&mut s, DiagramOp::DeleteDiagram { path: moved }).is_err());
}

#[test]
fn areas_hold_only_tables_on_the_diagram() {
    let mut s = state();
    let p = "diagrams/d.yaml".to_string();
    let area = |tables: &[&str]| Area { ai: None, name: "A".into(), color: None, tables: tables.iter().map(|t| t.to_string()).collect() };
    assert!(apply_diagram_op(&mut s, DiagramOp::AddArea { path: p.clone(), area: area(&["public.zz"]) }).unwrap_err().contains("is not in the diagram"));
    apply_diagram_op(&mut s, DiagramOp::AddArea { path: p.clone(), area: area(&["public.a", "public.b"]) }).unwrap();
    assert!(apply_diagram_op(&mut s, DiagramOp::UpdateArea { path: p.clone(), name: "A".into(), area: area(&["public.zz"]) }).is_err());
    apply_diagram_op(&mut s, DiagramOp::RemoveEntities { path: p.clone(), tables: vec!["public.b".into()] }).unwrap();
    assert_eq!(s.diagrams[&p].areas[0].tables, ["public.a"]);
    // Two areas with the same name (hand edited): one is removed at a time.
    s.diagrams.get_mut(&p).unwrap().areas.push(area(&["public.a"]));
    apply_diagram_op(&mut s, DiagramOp::RemoveArea { path: p.clone(), name: "A".into() }).unwrap();
    assert_eq!(s.diagrams[&p].areas.iter().filter(|a| a.name == "A").count(), 1);
}

#[test]
fn auto_layout_puts_referenced_tables_left() {
    let mut s = state();
    let mut c = Table::new(q("c"));
    c.columns = vec![col("b_id", "int")];
    c.foreign_keys.push(fk("c_b", &["b_id"], "b", &["id"]));
    let mut d2 = Table::new(q("d"));
    d2.columns = vec![col("x", "int")];
    // A cycle with c must still end.
    d2.foreign_keys.push(fk("d_c", &["x"], "c", &["b_id"]));
    c.foreign_keys.push(fk("c_d", &["b_id"], "d", &["x"]));
    s.tables.insert(c.name.clone(), c);
    s.tables.insert(d2.name.clone(), d2);
    let p = "diagrams/d.yaml".to_string();
    let e = |t: &str, cols: Option<Vec<String>>| Entity { ai: None, table: t.into(), x: 5, y: 5, color: None, columns: cols };
    s.diagrams.get_mut(&p).unwrap().entities.extend([e("public.c", None), e("public.d", None), e("public.gone", None), e("public.a2", Some(vec!["id".into()]))]);
    apply_diagram_op(&mut s, DiagramOp::AutoLayout { path: p.clone() }).unwrap();
    let at: Vec<(String, i32, i32)> = s.diagrams[&p].entities.iter().map(|e| (e.table.clone(), e.x, e.y)).collect();
    let get = |t: &str| at.iter().find(|x| x.0 == t).map(|x| (x.1, x.2)).unwrap();
    assert_eq!(get("public.a").0, 0, "nothing referenced: first column");
    assert_eq!(get("public.b").0, 320, "self reference ignored");
    assert!(get("public.c").0 > get("public.b").0 && get("public.d").0 > 0);
    assert_eq!(get("public.gone"), (0, 144), "unknown tables count as 4 rows, under a");
    assert_eq!(get("public.a2"), (0, 144 + 188), "visible columns decide the height");
    assert!(apply_diagram_op(&mut s, DiagramOp::AutoLayout { path: "diagrams/nope.yaml".into() }).is_err());
}

#[test]
fn auto_layout_follows_long_chains() {
    // a -> b -> c: names in the opposite order of the chain need more than one pass.
    let mut s = State::default();
    for (n, to) in [("a", Some("b")), ("b", Some("c")), ("c", None)] {
        let mut t = Table::new(q(n));
        t.columns = vec![col("id", "int")];
        if let Some(to) = to {
            t.foreign_keys.push(fk(&format!("{n}_fk"), &["id"], to, &["id"]));
        }
        s.tables.insert(t.name.clone(), t);
    }
    let mut d = Diagram::new("D");
    d.entities = ["a", "b", "c"].iter().map(|n| Entity { ai: None, table: format!("public.{n}"), x: 0, y: 0, color: None, columns: None }).collect();
    s.diagrams.insert("diagrams/d.yaml".into(), d);
    apply_diagram_op(&mut s, DiagramOp::AutoLayout { path: "diagrams/d.yaml".into() }).unwrap();
    let xs: Vec<i32> = s.diagrams["diagrams/d.yaml"].entities.iter().map(|e| e.x).collect();
    assert_eq!(xs, [640, 320, 0]);
}
