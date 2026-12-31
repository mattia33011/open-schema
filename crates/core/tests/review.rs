//! AI mark and review (SPEC §7.4): marks, Changes to review, Accept / Reject, Accepted state.

use open_schema_core::model::*;
use open_schema_core::ops::{ColumnUpdate, DiagramOp, ModelOp};
use open_schema_core::project::diagram::{Area, Entity, Note};
use open_schema_core::project::{Diagram, Project};
use open_schema_core::review::{
    self, AiMark, Change, ReviewItem, ReviewOp, Target, agent_origin, iso_utc,
};
use open_schema_core::session::{Op, Session};
use std::fs;
use std::time::{Duration, UNIX_EPOCH};

const SQL: &str = r#"
CREATE TABLE public.customer (id bigint NOT NULL, email text, name text, PRIMARY KEY (id));
CREATE INDEX customer_email_idx ON public.customer (email);
CREATE TABLE public.orders (id bigint PRIMARY KEY, customer_id bigint REFERENCES public.customer (id));
CREATE VIEW public.v AS SELECT 1 AS x;
"#;
const MAIN: &str = "diagrams/main.yaml";

fn setup() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/all.sql"), SQL).unwrap();
    fs::write(
        dir.path().join(MAIN),
        "diagram: Main\nentities:\n  - { ref: public.customer, x: 0, y: 0 }\n",
    )
    .unwrap();
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    s.save().unwrap();
    (dir, s)
}

fn q(n: &str) -> QName {
    QName::new("public", n)
}

fn m(op: ModelOp) -> Op {
    Op::Model(op)
}

fn agent() -> AiMark {
    AiMark {
        from: "mcp:claude".into(),
        at: "2026-11-14T10:00:00Z".into(),
    }
}

fn col(name: &str, ty: &str) -> Column {
    Column {
        not_null_name: None,
            native_options: vec![],
        name: name.into(),
        data_type: ty.into(),
        not_null: false,
        default: None,
        identity: None,
        generated: None,
        collation: None,
        comment: None,
        annotations: vec![],
    }
}

fn column(t: &str, c: &str) -> Target {
    Target::Column {
        table: q(t),
        name: c.into(),
    }
}

fn kinds(items: &[ReviewItem]) -> Vec<(Target, Change)> {
    items.iter().map(|i| (i.target.clone(), i.change)).collect()
}

fn cols(s: &Session, t: &str) -> Vec<String> {
    s.project.schema.tables[&q(t)]
        .columns
        .iter()
        .map(|c| c.name.clone())
        .collect()
}

fn marked(a: &[Annotation]) -> bool {
    a.iter().any(|x| x.key() == Some("ai"))
}

#[test]
fn a_new_project_is_accepted_and_ignored_by_git() {
    let (dir, s) = setup();
    assert!(s.review().is_empty());
    assert_eq!(
        fs::read_to_string(dir.path().join(".open-schema/.gitignore")).unwrap(),
        "*\n"
    );
    assert!(
        dir.path()
            .join(".open-schema/accepted/schema/public/customer.sql")
            .is_file()
    );
    assert!(
        dir.path()
            .join(".open-schema/accepted/diagrams/main.yaml")
            .is_file()
    );
}

#[test]
fn agent_column_is_marked_and_can_be_accepted_with_undo() {
    let (dir, mut s) = setup();
    let p = s
        .apply_marked(
            vec![m(ModelOp::AddColumn {
                table: q("customer"),
                column: col("coupon", "text"),
                position: None,
            })],
            &agent(),
        )
        .unwrap();
    assert_eq!(
        kinds(p.review.as_ref().unwrap()),
        vec![(column("customer", "coupon"), Change::Added)]
    );
    let item = &p.review.unwrap()[0];
    assert_eq!(item.mark, Some(agent()));
    assert_eq!(item.after.as_deref(), Some("coupon text"));
    assert!(!s.can_undo(), "agent edits are rejected, not undone");
    s.save().unwrap();
    let file = fs::read_to_string(dir.path().join("schema/public/customer.sql")).unwrap();
    assert!(
        file.contains("  -- @ai mcp:claude 2026-11-14T10:00:00Z\n  coupon text"),
        "{file}"
    );

    s.apply(
        vec![Op::Review(ReviewOp::Accept {
            targets: vec![column("customer", "coupon")],
        })],
        None,
    )
    .unwrap();
    assert!(s.review().is_empty());
    assert!(!marked(
        &s.project.schema.tables[&q("customer")].columns[3].annotations
    ));
    s.save().unwrap();
    assert!(
        fs::read_to_string(
            dir.path()
                .join(".open-schema/accepted/schema/public/customer.sql")
        )
        .unwrap()
        .contains("coupon text")
    );

    s.undo().unwrap();
    assert_eq!(
        kinds(&s.review()),
        vec![(column("customer", "coupon"), Change::Added)]
    );
    s.save().unwrap();
    assert!(
        !fs::read_to_string(
            dir.path()
                .join(".open-schema/accepted/schema/public/customer.sql")
        )
        .unwrap()
        .contains("coupon")
    );
    s.redo().unwrap();
    assert!(s.review().is_empty());
}

#[test]
fn rejecting_an_added_column_removes_it_and_undo_brings_it_back() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::AddColumn {
            table: q("customer"),
            column: col("coupon", "text"),
            position: None,
        })],
        &agent(),
    )
    .unwrap();
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: vec![column("customer", "coupon")],
        })],
        None,
    )
    .unwrap();
    assert_eq!(cols(&s, "customer"), ["id", "email", "name"]);
    assert!(s.review().is_empty());
    s.undo().unwrap();
    assert_eq!(cols(&s, "customer"), ["id", "email", "name", "coupon"]);
    assert_eq!(s.review().len(), 1);
}

#[test]
fn modified_and_removed_columns_are_restored_in_place() {
    let (_d, mut s) = setup();
    let alter = ColumnUpdate {
        data_type: Some("varchar(10)".into()),
        ..Default::default()
    };
    s.apply_marked(
        vec![
            m(ModelOp::AlterColumn {
                table: q("customer"),
                column: "name".into(),
                update: alter,
            }),
            m(ModelOp::DropColumn {
                table: q("customer"),
                column: "email".into(),
            }),
        ],
        &agent(),
    )
    .unwrap();
    let items = s.review();
    assert_eq!(
        kinds(&items),
        vec![
            (column("customer", "name"), Change::Modified),
            (column("customer", "email"), Change::Removed),
            (
                Target::Index {
                    table: q("customer"),
                    name: "customer_email_idx".into()
                },
                Change::Removed
            )
        ]
    );
    assert_eq!(items[0].before.as_deref(), Some("name text"));
    assert_eq!(items[0].after.as_deref(), Some("name varchar(10)"));
    assert_eq!(items[1].mark, None);
    let targets = items.iter().map(|i| i.target.clone()).collect();
    s.apply(vec![Op::Review(ReviewOp::Reject { targets })], None)
        .unwrap();
    assert_eq!(cols(&s, "customer"), ["id", "email", "name"]);
    let t = &s.project.schema.tables[&q("customer")];
    assert_eq!(t.columns[2].data_type, "text");
    assert!(!marked(&t.columns[2].annotations));
    assert_eq!(t.indexes.len(), 1);
    assert!(s.review().is_empty());
}

#[test]
fn renamed_column_is_one_change_and_reject_renames_back() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::RenameColumn {
            table: q("customer"),
            column: "email".into(),
            new_name: "mail".into(),
        })],
        &agent(),
    )
    .unwrap();
    let items = s.review();
    assert_eq!(
        kinds(&items)[0],
        (column("customer", "mail"), Change::Modified),
        "{items:?}"
    );
    assert!(!items.iter().any(|i| i.change == Change::Removed));
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: items.iter().map(|i| i.target.clone()).collect(),
        })],
        None,
    )
    .unwrap();
    let t = &s.project.schema.tables[&q("customer")];
    assert_eq!(t.columns[1].name, "email");
    assert!(
        t.columns[1].annotations.is_empty(),
        "{:?}",
        t.columns[1].annotations
    );
    assert!(t.indexes[0].definition.contains("(email)"));
    assert!(s.review().is_empty());
}

#[test]
fn accepting_a_rename_moves_the_accepted_object() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::RenameColumn {
            table: q("customer"),
            column: "email".into(),
            new_name: "mail".into(),
        })],
        &agent(),
    )
    .unwrap();
    let targets = s.review().into_iter().map(|i| i.target).collect();
    s.apply(vec![Op::Review(ReviewOp::Accept { targets })], None)
        .unwrap();
    assert!(s.review().is_empty());
    let acc = &s.accepted().unwrap().tables[&q("customer")];
    assert_eq!(
        acc.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["id", "mail", "name"]
    );
}

#[test]
fn renamed_table_is_one_change_and_reject_restores_references() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::RenameTable {
            table: q("customer"),
            new_name: q("client"),
        })],
        &agent(),
    )
    .unwrap();
    let items = s.review();
    assert!(
        items.iter().all(|i| i.change == Change::Modified),
        "{items:?}"
    );
    assert!(
        items
            .iter()
            .any(|i| i.target == Target::Table { table: q("client") })
    );
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: items.into_iter().map(|i| i.target).collect(),
        })],
        None,
    )
    .unwrap();
    assert!(s.project.schema.tables.contains_key(&q("customer")));
    assert!(
        s.project.schema.tables[&q("customer")]
            .annotations
            .is_empty()
    );
    assert_eq!(
        s.project.schema.tables[&q("orders")].foreign_keys[0].ref_table,
        q("customer")
    );
    assert_eq!(
        s.project.diagrams[MAIN].entities[0].table,
        "public.customer"
    );
    assert!(s.review().is_empty(), "{:?}", s.review());
}

#[test]
fn accepting_a_renamed_table_keeps_its_accepted_parts() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::RenameTable {
            table: q("customer"),
            new_name: q("client"),
        })],
        &agent(),
    )
    .unwrap();
    s.apply_marked(
        vec![m(ModelOp::AddColumn {
            table: q("client"),
            column: col("coupon", "text"),
            position: None,
        })],
        &agent(),
    )
    .unwrap();
    s.apply(
        vec![Op::Review(ReviewOp::Accept {
            targets: vec![Target::Table { table: q("client") }],
        })],
        None,
    )
    .unwrap();
    let acc = s.accepted().unwrap();
    assert!(acc.tables.contains_key(&q("client")) && !acc.tables.contains_key(&q("customer")));
    assert_eq!(
        acc.tables[&q("client")].columns.len(),
        3,
        "coupon is still to review"
    );
    let left = kinds(&s.review());
    assert!(
        left.contains(&(column("client", "coupon"), Change::Added)),
        "{left:?}"
    );
}

#[test]
fn new_table_is_one_change_and_reject_drops_it() {
    let (dir, mut s) = setup();
    let mut t = Table::new(q("coupon"));
    t.columns.push(col("code", "text"));
    s.apply_marked(vec![m(ModelOp::CreateTable { table: t })], &agent())
        .unwrap();
    let items = s.review();
    assert_eq!(
        kinds(&items),
        vec![(Target::Table { table: q("coupon") }, Change::Added)]
    );
    assert!(
        items[0]
            .after
            .as_ref()
            .unwrap()
            .contains("CREATE TABLE public.coupon")
    );
    assert!(!items[0].after.as_ref().unwrap().contains("@ai"));
    s.save().unwrap();
    let file = fs::read_to_string(dir.path().join("schema/public/coupon.sql")).unwrap();
    assert!(file.starts_with("-- @ai mcp:claude"), "{file}");
    assert_eq!(file.matches("@ai").count(), 1, "only the table is marked");

    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: vec![Target::Table { table: q("coupon") }],
        })],
        None,
    )
    .unwrap();
    assert!(!s.project.schema.tables.contains_key(&q("coupon")));
    s.undo().unwrap();
    s.apply(
        vec![Op::Review(ReviewOp::Accept {
            targets: vec![Target::Table { table: q("coupon") }],
        })],
        None,
    )
    .unwrap();
    assert!(s.accepted().unwrap().tables.contains_key(&q("coupon")));
    assert!(s.review().is_empty());
}

#[test]
fn removed_table_is_restored_whole() {
    let (_d, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::DropTable { table: q("orders") })], &agent())
        .unwrap();
    assert_eq!(
        kinds(&s.review()),
        vec![(Target::Table { table: q("orders") }, Change::Removed)]
    );
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: vec![Target::Table { table: q("orders") }],
        })],
        None,
    )
    .unwrap();
    assert_eq!(s.project.schema.tables[&q("orders")].foreign_keys.len(), 1);
    s.apply_marked(vec![m(ModelOp::DropTable { table: q("orders") })], &agent())
        .unwrap();
    s.apply(
        vec![Op::Review(ReviewOp::Accept {
            targets: vec![Target::Table { table: q("orders") }],
        })],
        None,
    )
    .unwrap();
    assert!(!s.accepted().unwrap().tables.contains_key(&q("orders")));
    assert!(s.review().is_empty());
}

#[test]
fn mark_survives_ui_edits_and_ui_edits_are_accepted() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::AddColumn {
            table: q("customer"),
            column: col("coupon", "text"),
            position: None,
        })],
        &agent(),
    )
    .unwrap();
    let alter = |c: &str| {
        m(ModelOp::AlterColumn {
            table: q("customer"),
            column: c.into(),
            update: ColumnUpdate {
                not_null: Some(true),
                ..Default::default()
            },
        })
    };
    s.apply(vec![alter("coupon"), alter("name")], None).unwrap();
    let t = &s.project.schema.tables[&q("customer")];
    assert!(marked(&t.columns[3].annotations), "the mark stays");
    assert_eq!(
        kinds(&s.review()),
        vec![(column("customer", "coupon"), Change::Added)]
    );
    let acc = &s.accepted().unwrap().tables[&q("customer")];
    assert!(
        acc.columns[2].not_null,
        "UI edit of an unmarked column is accepted"
    );
    assert_eq!(acc.columns.len(), 3);
    s.undo().unwrap();
    assert!(
        !s.accepted().unwrap().tables[&q("customer")].columns[2].not_null,
        "undo reverts the Accepted state too"
    );
}

#[test]
fn ui_create_and_rename_are_accepted() {
    let (_d, mut s) = setup();
    let mut t = Table::new(q("tag"));
    t.columns.push(col("id", "bigint"));
    s.apply(
        vec![
            m(ModelOp::CreateTable { table: t }),
            m(ModelOp::RenameColumn {
                table: q("customer"),
                column: "email".into(),
                new_name: "mail".into(),
            }),
        ],
        None,
    )
    .unwrap();
    assert!(s.review().is_empty());
    let acc = s.accepted().unwrap();
    assert!(acc.tables.contains_key(&q("tag")));
    assert_eq!(acc.tables[&q("customer")].columns[1].name, "mail");
    assert_eq!(acc.tables[&q("customer")].indexes.len(), 1);
}

#[test]
fn agent_reverting_its_change_removes_the_mark() {
    let (_d, mut s) = setup();
    let set = |ty: &str| {
        m(ModelOp::AlterColumn {
            table: q("customer"),
            column: "name".into(),
            update: ColumnUpdate {
                data_type: Some(ty.into()),
                ..Default::default()
            },
        })
    };
    s.apply_marked(vec![set("varchar(5)")], &agent()).unwrap();
    assert_eq!(s.review().len(), 1);
    s.apply_marked(vec![set("text")], &agent()).unwrap();
    assert!(s.review().is_empty());
    assert!(!marked(
        &s.project.schema.tables[&q("customer")].columns[2].annotations
    ));
}

#[test]
fn external_edits_are_marked_without_taking_agent_marks() {
    let (dir, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::AddColumn {
            table: q("customer"),
            column: col("coupon", "text"),
            position: None,
        })],
        &agent(),
    )
    .unwrap();
    s.save().unwrap();
    let path = dir.path().join("schema/public/orders.sql");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("customer_id bigint", "customer_id integer");
    fs::write(&path, text).unwrap();
    let path = dir.path().join("schema/public/customer.sql");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("coupon text", "coupon varchar(9)");
    fs::write(&path, text).unwrap();
    s.reload_from_disk().unwrap();
    assert_eq!(s.review().len(), 1, "unmarked edits are not listed yet");
    let p = s.mark_external().unwrap().unwrap();
    let items = p.review.unwrap();
    let ext = items
        .iter()
        .find(|i| i.target == column("orders", "customer_id"))
        .unwrap();
    assert_eq!(ext.mark.as_ref().unwrap().from, "esterna");
    assert_eq!(
        items
            .iter()
            .find(|i| i.target == column("customer", "coupon"))
            .unwrap()
            .mark,
        Some(agent())
    );
    assert!(s.mark_external().unwrap().is_none(), "nothing left to mark");
}

#[test]
fn realign_accepts_unmarked_files_and_keeps_marked_ones() {
    let (dir, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::AddColumn {
            table: q("customer"),
            column: col("coupon", "text"),
            position: None,
        })],
        &agent(),
    )
    .unwrap();
    s.save().unwrap();
    let path = dir.path().join("schema/public/orders.sql");
    fs::write(
        &path,
        fs::read_to_string(&path)
            .unwrap()
            .replace("customer_id bigint", "customer_id integer"),
    )
    .unwrap();
    s.reload_from_disk().unwrap();
    let p = s.realign_accepted().unwrap().unwrap();
    assert_eq!(
        kinds(&p.review.unwrap()),
        vec![(column("customer", "coupon"), Change::Added)]
    );
    assert!(
        s.mark_external().unwrap().is_none(),
        "pulled changes are not marked"
    );
    assert!(s.realign_accepted().unwrap().is_none());
}

#[test]
fn diagram_items_are_marked_and_reviewed() {
    let (dir, mut s) = setup();
    let note = Note {
        text: "rivedere".into(),
        x: 5,
        y: 5,
        color: None,
        attach: None,
        ai: None,
    };
    let area = Area {
        name: "Vendite".into(),
        color: None,
        tables: vec!["public.customer".into()],
        ai: None,
    };
    let entity = Entity {
        table: "public.orders".into(),
        x: 300,
        y: 0,
        color: None,
        columns: None,
        ai: None,
    };
    s.apply_marked(
        vec![
            Op::Diagram(DiagramOp::AddEntities {
                path: MAIN.into(),
                entities: vec![entity],
            }),
            Op::Diagram(DiagramOp::AddNote {
                path: MAIN.into(),
                note,
            }),
            Op::Diagram(DiagramOp::AddArea {
                path: MAIN.into(),
                area,
            }),
            Op::Diagram(DiagramOp::MoveEntities {
                path: MAIN.into(),
                moves: vec![("public.customer".into(), 10, 10)],
            }),
        ],
        &agent(),
    )
    .unwrap();
    s.save().unwrap();
    let yaml = fs::read_to_string(dir.path().join(MAIN)).unwrap();
    assert!(yaml.contains(r#"ref: public.orders, x: 300, y: 0, ai: { from: "mcp:claude", at: "2026-11-14T10:00:00Z" }"#), "{yaml}");
    assert_eq!(Diagram::parse(&yaml).unwrap(), s.project.diagrams[MAIN]);
    let items = s.review();
    assert_eq!(items.len(), 4, "{items:?}");
    assert!(items.iter().all(|i| i.mark.is_some()));
    let note_t = Target::Note {
        path: MAIN.into(),
        text: "rivedere".into(),
        x: 5,
        y: 5,
    };
    let moved = Target::Entity {
        path: MAIN.into(),
        table: "public.customer".into(),
    };
    assert_eq!(
        items.iter().find(|i| i.target == moved).unwrap().change,
        Change::Modified
    );
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: vec![
                note_t,
                moved.clone(),
                Target::Area {
                    path: MAIN.into(),
                    name: "Vendite".into(),
                },
            ],
        })],
        None,
    )
    .unwrap();
    let d = &s.project.diagrams[MAIN];
    assert!(d.notes.is_empty() && d.areas.is_empty());
    assert_eq!((d.entities[0].x, d.entities[0].ai.clone()), (0, None));
    s.apply(
        vec![Op::Review(ReviewOp::Accept {
            targets: vec![Target::Entity {
                path: MAIN.into(),
                table: "public.orders".into(),
            }],
        })],
        None,
    )
    .unwrap();
    assert!(s.review().is_empty());
}

#[test]
fn new_diagram_is_one_change() {
    let (_d, mut s) = setup();
    let path = "diagrams/sales.yaml";
    let e = Entity {
        table: "public.orders".into(),
        x: 0,
        y: 0,
        color: None,
        columns: None,
        ai: None,
    };
    s.apply_marked(
        vec![
            Op::Diagram(DiagramOp::CreateDiagram {
                path: path.into(),
                name: "Sales".into(),
            }),
            Op::Diagram(DiagramOp::AddEntities {
                path: path.into(),
                entities: vec![e],
            }),
        ],
        &agent(),
    )
    .unwrap();
    assert_eq!(
        kinds(&s.review()),
        vec![(Target::Diagram { path: path.into() }, Change::Added)]
    );
    assert!(s.project.diagrams[path].entities[0].ai.is_none());
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: vec![Target::Diagram { path: path.into() }],
        })],
        None,
    )
    .unwrap();
    assert!(!s.project.diagrams.contains_key(path));
    s.apply_marked(
        vec![Op::Diagram(DiagramOp::RenameDiagram {
            path: MAIN.into(),
            name: "Tutto".into(),
            new_path: None,
        })],
        &agent(),
    )
    .unwrap();
    assert_eq!(
        kinds(&s.review()),
        vec![(Target::Diagram { path: MAIN.into() }, Change::Modified)]
    );
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: vec![Target::Diagram { path: MAIN.into() }],
        })],
        None,
    )
    .unwrap();
    assert_eq!(s.project.diagrams[MAIN].name, "Main");
    assert_eq!(s.project.diagrams[MAIN].entities.len(), 1);
}

#[test]
fn objects_kept_as_text_are_reviewed() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::AddObjects {
            sql: "CREATE VIEW public.w AS SELECT 2 AS y;".into(),
        })],
        &agent(),
    )
    .unwrap();
    let w = Target::Object {
        object: "view".into(),
        name: q("w"),
    };
    assert_eq!(kinds(&s.review()), vec![(w.clone(), Change::Added)]);
    s.apply(
        vec![Op::Review(ReviewOp::Reject { targets: vec![w] })],
        None,
    )
    .unwrap();
    assert!(s.review().is_empty());
    assert!(
        !s.project
            .schema
            .opaque
            .iter()
            .any(|o| o.name == Some(q("w")))
    );
}

#[test]
fn accepted_state_survives_reopening_and_is_rebuilt_when_broken() {
    let (dir, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::DropColumn {
            table: q("customer"),
            column: "name".into(),
        })],
        &agent(),
    )
    .unwrap();
    s.save().unwrap();
    let again = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    assert_eq!(
        kinds(&again.review()),
        vec![(column("customer", "name"), Change::Removed)]
    );
    fs::write(
        dir.path()
            .join(".open-schema/accepted/schema/public/customer.sql"),
        "CREATE TABLE (",
    )
    .unwrap();
    let rebuilt = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    assert!(rebuilt.review().is_empty());
    assert!(
        fs::read_to_string(
            dir.path()
                .join(".open-schema/accepted/schema/public/customer.sql")
        )
        .unwrap()
        .starts_with("CREATE TABLE public.customer")
    );
}

#[test]
fn committed_marks_stay_to_review_on_first_open() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/all.sql"), "CREATE TABLE public.a (\n  -- @ai mcp:codex 2026-01-01T00:00:00Z\n  x int\n);\n-- @ai esterna 2026-01-01T00:00:00Z\nCREATE TABLE public.b (y int);").unwrap();
    let s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    let items = s.review();
    assert_eq!(
        kinds(&items),
        vec![
            (Target::Table { table: q("b") }, Change::Added),
            (column("a", "x"), Change::Added)
        ]
    );
    assert_eq!(items[1].mark.as_ref().unwrap().from, "mcp:codex");
    assert_eq!(review::assisted_by(&s.state()), ["codex"]);
}

#[test]
fn review_is_refused_to_agents_and_without_accepted_state() {
    let (_d, mut s) = setup();
    let op = || Op::Review(ReviewOp::Accept { targets: vec![] });
    assert!(s.apply_marked(vec![op()], &agent()).is_err());
    let mut plain = Session::new(s.project.clone());
    assert!(plain.apply(vec![op()], None).is_err());
    // Targets already handled by an earlier one of the batch are skipped.
    assert_eq!(
        s.apply(
            vec![Op::Review(ReviewOp::Reject {
                targets: vec![column("customer", "nope")]
            })],
            None
        )
        .unwrap(),
        Default::default()
    );
    assert_eq!(
        s.apply(
            vec![Op::Review(ReviewOp::Accept {
                targets: vec![column("customer", "nope")]
            })],
            None
        )
        .unwrap(),
        Default::default()
    );
    assert!(plain.review().is_empty());
}

#[test]
fn origins_and_times_are_safe_labels() {
    assert_eq!(agent_origin("Claude Code"), "mcp:claude-code");
    assert_eq!(agent_origin("x\n@ai evil"), "mcp:x--ai-evil");
    assert_eq!(agent_origin("  "), "mcp:agente");
    assert_eq!(agent_origin(&"a".repeat(99)).len(), 44);
    assert_eq!(iso_utc(UNIX_EPOCH), "1970-01-01T00:00:00Z");
    assert_eq!(
        iso_utc(UNIX_EPOCH + Duration::from_secs(951_782_400)),
        "2000-02-29T00:00:00Z"
    );
    assert_eq!(
        iso_utc(UNIX_EPOCH + Duration::from_secs(1_794_657_599)),
        "2026-11-14T11:59:59Z"
    );
    assert_eq!(AiMark::now("esterna").at.len(), 20);
}

#[test]
fn rejecting_only_the_table_rename_clears_the_follow_up_marks() {
    let (_d, mut s) = setup();
    s.apply_marked(
        vec![m(ModelOp::RenameTable {
            table: q("customer"),
            new_name: q("client"),
        })],
        &agent(),
    )
    .unwrap();
    s.apply(
        vec![Op::Review(ReviewOp::Reject {
            targets: vec![Target::Table { table: q("client") }],
        })],
        None,
    )
    .unwrap();
    assert!(s.review().is_empty(), "{:?}", s.review());
    let t = &s.project.schema.tables[&q("customer")];
    assert!(!marked(&t.indexes[0].annotations));
    assert!(s.project.diagrams[MAIN].entities[0].ai.is_none());
}

#[test]
fn every_kind_of_table_part_can_be_rejected_and_accepted() {
    let (_d, mut s) = setup();
    let check = Constraint { native_options: vec![], name: "email_ck".into(), kind: ConstraintKind::Check { expr: "email <> ''".into() }, comment: None, annotations: vec![] };
    let fk = ForeignKey { name: "self_fk".into(), columns: vec!["id".into()], ref_table: q("customer"), ref_columns: vec!["id".into()], on_delete: FkAction::NoAction, on_update: FkAction::NoAction, match_full: false, deferrable: false, initially_deferred: false, not_valid: false, comment: None, annotations: vec![] };
    let entity = Entity { table: "public.orders".into(), x: 9, y: 9, color: None, columns: None, ai: None };
    let ops = || {
        vec![
            m(ModelOp::AddConstraint { table: q("customer"), constraint: check.clone() }),
            m(ModelOp::AddForeignKey { table: q("customer"), foreign_key: fk.clone() }),
            m(ModelOp::AddIndex { table: q("customer"), name: "name_idx".into(), columns: vec!["name".into()], unique: false }),
            Op::Diagram(DiagramOp::AddEntities { path: MAIN.into(), entities: vec![entity.clone()] }),
        ]
    };
    s.apply_marked(ops(), &agent()).unwrap();
    let items = s.review();
    assert_eq!(items.len(), 4, "{items:?}");
    assert!(items.iter().any(|i| i.after.as_deref() == Some("CONSTRAINT email_ck CHECK (email <> '')")), "{items:?}");
    let targets: Vec<Target> = items.iter().map(|i| i.target.clone()).collect();
    s.apply(vec![Op::Review(ReviewOp::Reject { targets: targets.clone() })], None).unwrap();
    let t = &s.project.schema.tables[&q("customer")];
    assert!(t.constraints.len() == 1 && t.foreign_keys.is_empty() && t.indexes.len() == 1);
    assert_eq!(s.project.diagrams[MAIN].entities.len(), 1);
    s.apply_marked(ops(), &agent()).unwrap();
    s.apply(vec![Op::Review(ReviewOp::Accept { targets })], None).unwrap();
    assert!(s.review().is_empty());
    let acc = &s.accepted().unwrap().tables[&q("customer")];
    assert!(acc.constraints.len() == 2 && acc.foreign_keys.len() == 1 && acc.indexes.len() == 2);
}

#[test]
fn a_column_renamed_inside_a_renamed_table_is_accepted_and_rejected() {
    let (_d, mut s) = setup();
    let batch = || vec![m(ModelOp::RenameTable { table: q("customer"), new_name: q("client") }), m(ModelOp::RenameColumn { table: q("client"), column: "email".into(), new_name: "mail".into() })];
    s.apply_marked(batch(), &agent()).unwrap();
    s.apply(vec![Op::Review(ReviewOp::Accept { targets: vec![column("client", "mail")] })], None).unwrap();
    let acc = s.accepted().unwrap();
    assert_eq!(acc.tables[&q("client")].columns[1].name, "mail", "the accepted table follows both renames");
    s.undo().unwrap();
    s.apply(vec![Op::Review(ReviewOp::Reject { targets: vec![column("client", "mail")] })], None).unwrap();
    let t = &s.project.schema.tables[&q("customer")];
    assert_eq!(t.columns[1].name, "email", "the table goes back too, to reach the column");
}

#[test]
fn undo_of_a_review_restores_objects_and_diagrams() {
    let (_d, mut s) = setup();
    let e = Entity { table: "public.orders".into(), x: 1, y: 1, color: None, columns: None, ai: None };
    s.apply_marked(vec![m(ModelOp::AddObjects { sql: "CREATE VIEW public.w AS SELECT 2 AS y;".into() }), Op::Diagram(DiagramOp::AddEntities { path: MAIN.into(), entities: vec![e] })], &agent()).unwrap();
    let targets: Vec<Target> = s.review().into_iter().map(|i| i.target).collect();
    s.apply(vec![Op::Review(ReviewOp::Reject { targets })], None).unwrap();
    assert!(s.review().is_empty());
    s.undo().unwrap();
    assert_eq!(s.review().len(), 2);
    s.redo().unwrap();
    assert!(s.review().is_empty());
}

#[test]
fn accepted_removals_leave_the_store() {
    let (dir, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::DropTable { table: q("orders") })], &agent()).unwrap();
    s.apply(vec![Op::Review(ReviewOp::Accept { targets: vec![Target::Table { table: q("orders") }] })], None).unwrap();
    s.save().unwrap();
    assert!(!dir.path().join(".open-schema/accepted/schema/public/orders.sql").exists());
    fs::write(dir.path().join(".open-schema/accepted/open-schema.yaml"), "name: [").unwrap();
    assert!(Session::with_review(Project::open(dir.path()).unwrap()).unwrap().review().is_empty(), "unreadable store: rebuilt");
}

#[test]
fn describes_every_target() {
    let p = "diagrams/x.yaml".to_string();
    let all = [
        Target::Table { table: q("t") },
        Target::Object { object: "view".into(), name: q("v") },
        Target::Diagram { path: p.clone() },
        Target::Column { table: q("t"), name: "c".into() },
        Target::Entity { path: p.clone(), table: "public.t".into() },
        Target::Area { path: p.clone(), name: "A".into() },
        Target::Note { path: p, text: "n".into(), x: 0, y: 0 },
    ];
    let d: Vec<String> = all.iter().map(review::describe).collect();
    assert_eq!(d, ["public.t", "public.v", "diagrams/x.yaml", "public.t.c", "diagrams/x.yaml: public.t", "diagrams/x.yaml: A", "diagrams/x.yaml: n"]);
}

#[test]
fn an_agent_cannot_remove_its_own_mark() {
    let (_d, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::AddColumn { table: q("customer"), column: col("coupon", "text"), position: None })], &agent()).unwrap();
    let later = AiMark { from: "mcp:claude".into(), at: "2026-11-14T11:00:00Z".into() };
    s.apply_marked(vec![m(ModelOp::SetAnnotations { table: q("customer"), column: Some("coupon".into()), annotations: vec![] })], &later).unwrap();
    assert_eq!(s.review()[0].mark, Some(later), "marked again by the batch that removed the mark");
    s.apply_marked(vec![m(ModelOp::SetAnnotations { table: q("customer"), column: None, annotations: vec![Annotation::new("@note x")] })], &agent()).unwrap();
    assert!(s.review().iter().any(|i| i.target == Target::Table { table: q("customer") }), "the table's own change is marked too");
}

#[test]
fn accepting_a_new_table_clears_the_marks_of_its_parts() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/a.sql"), "-- @ai mcp:x t\nCREATE TABLE public.c (\n  -- @ai mcp:x t\n  w int\n);\n").unwrap();
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    s.apply(vec![Op::Review(ReviewOp::Accept { targets: vec![Target::Table { table: q("c") }] })], None).unwrap();
    assert!(s.review().is_empty(), "{:?}", s.review());
    assert!(!marked(&s.project.schema.tables[&q("c")].columns[0].annotations));
}

#[test]
fn accepting_a_new_object_removes_its_mark() {
    let (_d, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::AddObjects { sql: "CREATE VIEW public.w AS SELECT 2 AS y;".into() })], &agent()).unwrap();
    s.apply(vec![Op::Review(ReviewOp::Accept { targets: vec![Target::Object { object: "view".into(), name: q("w") }] })], None).unwrap();
    assert!(s.review().is_empty(), "{:?}", s.review());
    assert!(s.project.schema.opaque.iter().all(|o| !o.annotations.iter().any(|a| a.key() == Some("ai"))));
}

#[test]
fn far_dates_and_kept_characters() {
    assert_eq!(iso_utc(UNIX_EPOCH + Duration::from_secs(4_107_542_400)), "2100-03-01T00:00:00Z");
    assert_eq!(iso_utc(UNIX_EPOCH + Duration::from_secs(4_107_542_399)), "2100-02-28T23:59:59Z");
    assert_eq!(iso_utc(UNIX_EPOCH + Duration::from_secs(13_574_563_200)), "2400-02-29T00:00:00Z");
    assert_eq!(agent_origin("gpt-5.codex"), "mcp:gpt-5.codex");
}

#[test]
fn restored_parts_go_back_to_their_place() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(
        dir.path().join("schema/a.sql"),
        "CREATE TABLE public.p (id int PRIMARY KEY);\nCREATE TABLE public.t (a int, b int, c int, CONSTRAINT k1 UNIQUE (a), CONSTRAINT k2 UNIQUE (b), CONSTRAINT k3 UNIQUE (c),\n FOREIGN KEY (a) REFERENCES public.p, FOREIGN KEY (b) REFERENCES public.p, FOREIGN KEY (c) REFERENCES public.p);\nCREATE INDEX i1 ON public.t (a);\nCREATE INDEX i2 ON public.t (b);\nCREATE INDEX i3 ON public.t (c);\n",
    )
    .unwrap();
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    let before = s.project.schema.tables[&q("t")].clone();
    let t = q("t");
    s.apply_marked(
        vec![
            m(ModelOp::DropConstraint { table: t.clone(), name: "k2".into() }),
            m(ModelOp::DropForeignKey { table: t.clone(), name: before.foreign_keys[1].name.clone() }),
            m(ModelOp::DropIndex { table: t.clone(), name: "i2".into() }),
            m(ModelOp::DropColumn { table: t.clone(), column: "b".into() }),
        ],
        &agent(),
    )
    .unwrap();
    let targets: Vec<Target> = s.review().into_iter().map(|i| i.target).collect();
    s.apply(vec![Op::Review(ReviewOp::Reject { targets })], None).unwrap();
    assert_eq!(s.project.schema.tables[&t], before);
}

#[test]
fn layout_and_file_moves_are_not_changes() {
    let (dir, mut s) = setup();
    let area = Area { name: "A".into(), color: None, tables: vec!["public.customer".into(), "public.orders".into()], ai: None };
    let orders = Entity { table: "public.orders".into(), x: 0, y: 0, color: None, columns: None, ai: None };
    s.apply(vec![Op::Diagram(DiagramOp::AddEntities { path: MAIN.into(), entities: vec![orders] }), Op::Diagram(DiagramOp::AddArea { path: MAIN.into(), area })], None).unwrap();
    s.save().unwrap();
    // The same view moved to another file, the area's tables listed in another order.
    let views = dir.path().join("schema/public/views");
    let file = fs::read_dir(&views).unwrap().next().unwrap().unwrap().path();
    fs::rename(&file, dir.path().join("schema/other.sql")).unwrap();
    let y = fs::read_to_string(dir.path().join(MAIN)).unwrap().replace("tables: [public.customer, public.orders]", "tables: [public.orders, public.customer]");
    fs::write(dir.path().join(MAIN), y).unwrap();
    s.reload_from_disk().unwrap();
    assert!(s.mark_external().unwrap().is_none(), "{:?}", s.review());
}

#[test]
fn notes_are_told_apart_by_position_too() {
    let (_d, mut s) = setup();
    let note = |x| Note { text: "same".into(), x, y: 0, color: None, attach: None, ai: None };
    s.apply(vec![Op::Diagram(DiagramOp::AddNote { path: MAIN.into(), note: note(1) })], None).unwrap();
    s.apply_marked(vec![Op::Diagram(DiagramOp::AddNote { path: MAIN.into(), note: note(2) })], &agent()).unwrap();
    s.apply(vec![Op::Review(ReviewOp::Reject { targets: vec![Target::Note { path: MAIN.into(), text: "same".into(), x: 2, y: 0 }] })], None).unwrap();
    assert_eq!(s.project.diagrams[MAIN].notes, vec![note(1)]);
}

#[test]
fn objects_of_another_kind_are_other_objects() {
    let (_d, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::AddObjects { sql: "CREATE SEQUENCE public.v;".into() })], &agent()).unwrap();
    assert_eq!(kinds(&s.review()), vec![(Target::Object { object: "sequence".into(), name: q("v") }, Change::Added)]);
}

#[test]
fn accepting_a_new_diagram_or_table_takes_all_its_parts() {
    let (dir, mut s) = setup();
    fs::write(dir.path().join("diagrams/new.yaml"), "diagram: N\nai: { from: \"mcp:x\", at: \"t\" }\nentities:\n  - { ref: public.orders, x: 0, y: 0, ai: { from: \"mcp:x\", at: \"t\" } }\n").unwrap();
    s.reload_from_disk().unwrap();
    let mut t = Table::new(q("coupon"));
    t.columns.push(col("code", "text"));
    s.apply_marked(vec![m(ModelOp::CreateTable { table: t })], &agent()).unwrap();
    s.apply(vec![Op::Review(ReviewOp::Accept { targets: vec![Target::Diagram { path: "diagrams/new.yaml".into() }, Target::Table { table: q("coupon") }] })], None).unwrap();
    assert!(s.review().is_empty(), "{:?}", s.review());
    let acc = s.accepted().unwrap();
    assert_eq!(acc.tables[&q("coupon")].columns.len(), 1);
    assert_eq!(acc.diagrams["diagrams/new.yaml"].entities.len(), 1);
    assert!(s.project.diagrams["diagrams/new.yaml"].entities[0].ai.is_none());
}

#[test]
fn diagram_items_show_as_yaml() {
    let (_d, mut s) = setup();
    let e = Entity { table: "public.orders".into(), x: 7, y: 8, color: None, columns: None, ai: None };
    s.apply_marked(vec![Op::Diagram(DiagramOp::AddEntities { path: MAIN.into(), entities: vec![e] })], &agent()).unwrap();
    assert_eq!(s.review()[0].after.as_deref(), Some("ref: public.orders\nx: 7\ny: 8\n"));
}

#[test]
fn sessions_without_review_never_mark_nor_track() {
    let (_d, s0) = setup();
    let mut s = Session::new(s0.project.clone());
    s.apply_marked(vec![m(ModelOp::AddColumn { table: q("customer"), column: col("coupon", "text"), position: None })], &agent()).unwrap();
    assert!(!marked(&s.project.schema.tables[&q("customer")].columns[3].annotations));
    s.apply(vec![m(ModelOp::DropColumn { table: q("customer"), column: "coupon".into() })], None).unwrap();
    assert!(s.accepted().is_none() && s.review().is_empty());
}

#[test]
fn ui_renames_keep_pending_changes_under_the_new_name() {
    // A deletion by the agent survives a UI rename of its table.
    let (_d, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::DropColumn { table: q("customer"), column: "name".into() })], &agent()).unwrap();
    s.apply(vec![m(ModelOp::RenameTable { table: q("customer"), new_name: q("client") })], None).unwrap();
    assert_eq!(kinds(&s.review()), vec![(column("client", "name"), Change::Removed)]);
    s.apply(vec![Op::Review(ReviewOp::Reject { targets: vec![column("client", "name")] })], None).unwrap();
    assert_eq!(cols(&s, "client"), ["id", "email", "name"]);

    // A modification survives a UI rename of the table, and Reject restores it.
    let (_d, mut s) = setup();
    let alter = ColumnUpdate { data_type: Some("varchar(5)".into()), ..Default::default() };
    s.apply_marked(vec![m(ModelOp::AlterColumn { table: q("customer"), column: "email".into(), update: alter.clone() })], &agent()).unwrap();
    s.apply(vec![m(ModelOp::RenameTable { table: q("customer"), new_name: q("client") })], None).unwrap();
    assert_eq!(kinds(&s.review()), vec![(column("client", "email"), Change::Modified)]);
    s.apply(vec![Op::Review(ReviewOp::Reject { targets: vec![column("client", "email")] })], None).unwrap();
    assert_eq!(s.project.schema.tables[&q("client")].columns[1].data_type, "text");

    // Same with a UI rename of the column itself.
    let (_d, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::AlterColumn { table: q("customer"), column: "email".into(), update: alter })], &agent()).unwrap();
    s.apply(vec![m(ModelOp::RenameColumn { table: q("customer"), column: "email".into(), new_name: "mail".into() })], None).unwrap();
    assert_eq!(kinds(&s.review()), vec![(column("customer", "mail"), Change::Modified)]);
    s.apply(vec![Op::Review(ReviewOp::Reject { targets: vec![column("customer", "mail")] })], None).unwrap();
    let t = &s.project.schema.tables[&q("customer")];
    assert_eq!((t.columns[1].name.as_str(), t.columns[1].data_type.as_str()), ("mail", "text"), "the UI rename stays, the agent's type goes");
}

#[test]
fn git_realign_never_accepts_deletions() {
    let (dir, mut s) = setup();
    s.apply_marked(vec![m(ModelOp::DropColumn { table: q("customer"), column: "name".into() }), m(ModelOp::DropTable { table: q("orders") })], &agent()).unwrap();
    s.save().unwrap();
    s.reload_from_disk().unwrap();
    s.realign_accepted().unwrap();
    assert_eq!(s.review().len(), 2, "an agent committing its own work does not accept it: {:?}", s.review());
    drop(dir);
}

#[test]
fn a_prior_name_still_in_use_is_not_a_rename() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/a.sql"), "CREATE TABLE public.a (x int);\n").unwrap();
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    // Hand-written: b claims to be the old a, while a is still there.
    fs::write(dir.path().join("schema/b.sql"), "-- @prior a\nCREATE TABLE public.b (\n  -- @prior x\n  y int\n);\n").unwrap();
    s.reload_from_disk().unwrap();
    s.mark_external().unwrap();
    assert_eq!(kinds(&s.review()), vec![(Target::Table { table: q("b") }, Change::Added)]);
}

#[test]
fn marked_parts_of_an_unmarked_new_table_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/a.sql"), "CREATE TABLE public.a (x int);\n").unwrap();
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    // A table the Accepted state lacks without being marked (a broken store, a hand edit).
    s.apply(vec![m(ModelOp::CreateTable { table: Table::new(q("n")) })], None).unwrap();
    let mut acc_only = s.accepted().unwrap().clone();
    acc_only.tables.remove(&q("n"));
    let mut cur = s.state();
    let mut c = col("w", "int");
    c.annotations.push(Annotation::new("@ai mcp:x t"));
    cur.tables.get_mut(&q("n")).unwrap().columns.push(c);
    assert_eq!(kinds(&review::items(&cur, &acc_only)), vec![(column("n", "w"), Change::Added)]);
}

#[test]
fn stale_priors_on_new_objects_are_not_renames() {
    let (_d, mut s) = setup();
    let mut t = Table::new(q("fresh"));
    t.annotations.push(Annotation::new("@prior ghost"));
    let mut c = col("x", "int");
    c.annotations.push(Annotation::new("@prior ghost_col"));
    t.columns.push(c.clone());
    let mut c2 = col("y", "int");
    c2.annotations.push(Annotation::new("@prior ghost_col"));
    s.apply(vec![m(ModelOp::CreateTable { table: t }), m(ModelOp::AddColumn { table: q("customer"), column: c2, position: Some(0) })], None).unwrap();
    assert!(s.review().is_empty());
    let acc = s.accepted().unwrap();
    assert_eq!(acc.tables[&q("fresh")].columns.len(), 1, "a new table is accepted with its columns");
    assert_eq!(acc.tables[&q("customer")].columns[0].name, "y", "in its place");
    s.apply(vec![m(ModelOp::DropColumn { table: q("customer"), column: "name".into() })], None).unwrap();
    assert!(!s.accepted().unwrap().tables[&q("customer")].columns.iter().any(|c| c.name == "name"), "UI deletions are accepted");
    assert!(s.review().is_empty());
}

#[test]
fn table_and_column_renamed_in_one_ui_batch_keep_the_pending_change() {
    let (_d, mut s) = setup();
    let alter = ColumnUpdate { data_type: Some("varchar(5)".into()), ..Default::default() };
    s.apply_marked(vec![m(ModelOp::AlterColumn { table: q("customer"), column: "email".into(), update: alter })], &agent()).unwrap();
    s.apply(vec![m(ModelOp::RenameTable { table: q("customer"), new_name: q("client") }), m(ModelOp::RenameColumn { table: q("client"), column: "email".into(), new_name: "mail".into() })], None).unwrap();
    assert_eq!(kinds(&s.review()), vec![(column("client", "mail"), Change::Modified)]);
    s.apply(vec![Op::Review(ReviewOp::Reject { targets: vec![column("client", "mail")] })], None).unwrap();
    let t = &s.project.schema.tables[&q("client")];
    assert_eq!((t.columns[1].name.as_str(), t.columns[1].data_type.as_str()), ("mail", "text"));
}

/// What the app does when files change outside it: reload, then mark after a quiet time. Returns
/// whether it wrote files, which wakes the other windows on the same Project.
fn watcher(s: &mut Session) -> bool {
    s.reload_from_disk().unwrap();
    let wrote = s.mark_external().unwrap().is_some();
    if wrote {
        s.save().unwrap();
    }
    wrote
}

#[test]
fn accepting_in_one_window_settles_in_the_others() {
    let (dir, mut a) = setup();
    let open = || Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    let (mut b, mut mcp) = (open(), open());
    let table = Table { columns: vec![col("id", "bigint")], ..Table::new(q("coupon")) };
    mcp.apply_marked(vec![m(ModelOp::CreateTable { table })], &agent()).unwrap();
    mcp.save().unwrap();
    assert!(!watcher(&mut a) && !watcher(&mut b), "the agent's mark is kept");
    let targets: Vec<Target> = a.review().into_iter().map(|i| i.target).collect();
    assert_eq!(targets, [Target::Table { table: q("coupon") }]);
    a.apply(vec![Op::Review(ReviewOp::Accept { targets })], None).unwrap();
    a.save().unwrap();
    // The other window used to mark the table again, the first one to clear it, forever.
    assert!(!watcher(&mut b), "the other window writes nothing");
    assert!(!watcher(&mut a));
    assert!(a.review().is_empty() && b.review().is_empty(), "{:?} {:?}", a.review(), b.review());
    // A real external change is still marked.
    fs::write(dir.path().join("schema/new.sql"), "CREATE TABLE public.extra (id int);\n").unwrap();
    assert!(watcher(&mut b));
    assert_eq!(b.review().len(), 1);
}

#[test]
fn rename_that_only_changes_the_case() {
    // Inside the crate's folder: the system temporary folder may not ignore case where the disk does.
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    Project::create(dir.path(), "t").unwrap();
    fs::write(dir.path().join("schema/all.sql"), "CREATE TABLE public.\"Users\" (id int PRIMARY KEY);").unwrap();
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    s.save().unwrap();
    let accepted = dir.path().join(".open-schema/accepted/schema/public");
    #[cfg(unix)]
    let inode = |name: &str| std::os::unix::fs::MetadataExt::ino(&fs::metadata(accepted.join(name)).unwrap());
    #[cfg(unix)]
    let before = inode("Users.sql");
    s.apply(vec![Op::Model(ModelOp::RenameTable { table: QName::new("public", "Users"), new_name: QName::new("public", "users") })], None).unwrap();
    s.save().unwrap();
    assert!(s.review().is_empty());

    let names: Vec<String> = fs::read_dir(&accepted).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["users.sql"]);
    // The file is renamed, not written and then deleted: that also shows where case matters.
    #[cfg(unix)]
    assert_eq!(inode("users.sql"), before);

    // On reopening, as the app does: changes nobody marked become "external".
    let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
    s.mark_external().unwrap();
    let items: Vec<_> = s.review().into_iter().map(|i| (i.target, i.change)).collect();
    assert!(items.is_empty(), "to review, but nobody touched the files: {items:?}");
}

/// Overloads, triggers, grants and comments: everything an agent changes is reviewed, and a Reject
/// gives back all that was there.
#[test]
fn every_statement_of_an_object_is_reviewed() {
    let f = |arg: &str, n: u8| format!("CREATE FUNCTION public.f({arg}) RETURNS int LANGUAGE sql AS 'select {n}';\n");
    let trigger = |n: &str| format!("CREATE TRIGGER {n} BEFORE INSERT ON public.customer FOR EACH ROW EXECUTE FUNCTION public.g();\n");
    let texts = |s: &Session| {
        let mut v: Vec<String> = s.project.schema.opaque.iter().map(|o| o.sql.clone()).collect();
        v.sort();
        v
    };
    let cases = [
        ("function", "f", f("int", 1) + &f("text", 3)), // the second overload
        ("function", "f", f("text", 2)),                // the first one is dropped
        ("trigger", "customer", trigger("a")),
        ("view", "v", "CREATE VIEW public.v AS SELECT 1 AS x;\nCOMMENT ON COLUMN public.v.x IS 'c';".into()),
        ("grant", "customer", "GRANT SELECT ON public.customer TO r;".into()),
    ];
    for (kind, name, sql) in cases {
        let (dir, mut s) = setup();
        s.apply(vec![m(ModelOp::AddObjects { sql: f("int", 1) + &f("text", 2) + &trigger("a") + &trigger("b") })], None).unwrap();
        s.save().unwrap();
        assert!(s.review().is_empty(), "what the user does is accepted");
        let (start, state) = (texts(&s), s.state());
        s.apply_marked(vec![m(ModelOp::ReplaceObjects { kind: kind.into(), name: q(name), sql: sql.clone() })], &agent()).unwrap();
        s.save().unwrap();
        // The marks are in the files: another session sees the same Changes.
        let mut s = Session::with_review(Project::open(dir.path()).unwrap()).unwrap();
        let review = s.review();
        assert_eq!(review.len(), 1, "{sql}: {review:?}");
        assert_ne!(review[0].before, review[0].after, "{sql}");
        assert_eq!(review::diff(&s.state(), &state).unwrap().len(), 1, "{sql}: against a Git version");
        let targets = vec![review[0].target.clone()];
        let now = texts(&s);
        s.apply(vec![Op::Review(ReviewOp::Reject { targets: targets.clone() })], None).unwrap();
        assert_eq!((s.review(), texts(&s)), (vec![], start), "{sql}: rejected");
        s.undo().unwrap();
        s.apply(vec![Op::Review(ReviewOp::Accept { targets })], None).unwrap();
        assert_eq!((s.review(), texts(&s)), (vec![], now), "{sql}: accepted");
        assert!(s.project.schema.opaque.iter().all(|o| o.annotations.is_empty()), "{sql}: no marks left");
        s.save().unwrap();
        assert!(Session::with_review(Project::open(dir.path()).unwrap()).unwrap().review().is_empty(), "{sql}: after opening again");
    }
}
