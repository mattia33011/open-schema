//! Invariants (SPEC §10): parse(write(t)) == t and write is idempotent, on random tables.

use open_schema_core::model::*;
use open_schema_core::sql::read::Item;
use open_schema_core::sql::{assemble, parse_file, write_table};
use proptest::prelude::*;

const NAMES: &[&str] = &["id", "name", "Price", "user", "order", "a b", "x\"y", "tot_2", "_k", "select"];
const TYPES: &[&str] = &["bigint", "integer", "text", "varchar(35)", "numeric(10,2)", "timestamptz", "boolean", "uuid", "jsonb", "text[]", "public.mood"];
const EXPRS: &[&str] = &["now()", "0", "'x'::text", "NULL", "1 + 2", "lower('A')"];
const ANNS: &[&str] = &["@flag red da rivedere", "@note ciao", "@prior old_name", "@@malformata", "@x-y z", "@lint-ignore no-comment perché sì"];
// "" is not a comment in Postgres (COMMENT IS '' drops it), so it is never in the model.
const TEXTS: &[&str] = &["Fornitori", "l'anagrafica", "riga1\nriga2", "emoji ✓"];

fn annotations() -> impl Strategy<Value = Vec<Annotation>> {
    prop::collection::vec(prop::sample::select(ANNS).prop_map(Annotation::new), 0..3)
}

fn column(name: String) -> impl Strategy<Value = Column> {
    (
        prop::sample::select(TYPES),
        any::<bool>(),
        prop_oneof![Just(0u8), Just(1), Just(2), Just(3), Just(4), Just(5)],
        prop::sample::select(EXPRS),
        prop::option::of(prop::sample::select(&["\"C\"", "\"POSIX\""][..])),
        prop::option::of(prop::sample::select(TEXTS)),
        annotations(),
    )
        .prop_map(move |(ty, nn, kind, expr, coll, comment, anns)| Column {
            not_null_name: None,
            native_options: vec![],
            name: name.clone(),
            data_type: ty.to_string(),
            not_null: nn,
            default: (kind == 1).then(|| expr.to_string()),
            identity: match kind {
                2 => Some(Identity::Always),
                3 => Some(Identity::ByDefault),
                _ => None,
            },
            generated: (kind >= 4).then(|| Generated { expr: "length('a') * 2".into(), stored: kind == 4 }),
            collation: coll.map(str::to_string),
            comment: comment.map(str::to_string),
            annotations: anns,
        })
}

fn index_def(table: &QName, name: &str, unique: bool, cols: &[String]) -> Index {
    let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let sql = format!(
        "CREATE {}INDEX {} ON {}.{} ({})",
        if unique { "UNIQUE " } else { "" },
        q(name),
        q(&table.schema),
        q(&table.name),
        cols.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ")
    );
    let (stmts, _) = parse_file(&sql).unwrap();
    match stmts.into_iter().next().unwrap().item {
        Item::Index { index, .. } => index,
        other => panic!("{other:?}"),
    }
}

fn table() -> impl Strategy<Value = Table> {
    (prop::sample::subsequence(NAMES, 0..NAMES.len()), prop::sample::select(&["public", "store", "Sales"][..]), prop::sample::select(NAMES))
        .prop_flat_map(|(cols, schema, tname)| {
            let name = QName::new(schema, tname);
            let n = cols.len();
            let columns: Vec<_> = cols.iter().map(|c| column(c.to_string())).collect();
            (
                Just(name),
                columns,
                prop::collection::vec(any::<bool>(), n),
                prop::option::of(prop::sample::select(TEXTS)),
                prop::option::of(prop::sample::select(&["app_owner", "Owner X"][..])),
                annotations(),
                any::<(bool, bool, bool, bool)>(),
                annotations(),
            )
        })
        .prop_map(|(name, columns, picks, comment, owner, anns, (pk, uq, ck, fk), cons_anns)| {
            let picked: Vec<String> = columns.iter().zip(&picks).filter(|(_, p)| **p).map(|(c, _)| c.name.clone()).collect();
            let mut t = Table::new(name.clone());
            t.columns = columns;
            t.comment = comment.map(str::to_string);
            t.owner = owner.map(str::to_string);
            t.annotations = anns;
            if pk && !picked.is_empty() {
                t.constraints.push(Constraint { native_options: vec![], name: "pk".into(), kind: ConstraintKind::PrimaryKey { columns: picked.clone() }, comment: None, annotations: cons_anns.clone() });
            }
            if uq && !picked.is_empty() {
                t.constraints.push(Constraint { native_options: vec![], name: "Uq 1".into(), kind: ConstraintKind::Unique { columns: picked.clone(), nulls_not_distinct: pk }, comment: None, annotations: vec![] });
            }
            if ck {
                t.constraints.push(Constraint { native_options: vec![], name: "ck".into(), kind: ConstraintKind::Check { expr: "1 + 2 > 0".into() }, comment: None, annotations: vec![] });
            }
            if fk && !picked.is_empty() {
                t.foreign_keys.push(ForeignKey {
                    name: "fk".into(),
                    columns: picked.clone(),
                    ref_table: QName::new("public", "Other"),
                    ref_columns: if uq { picked.clone() } else { vec![] },
                    on_delete: if pk { FkAction::Cascade } else { FkAction::NoAction },
                    on_update: if uq { FkAction::SetNull } else { FkAction::Restrict },
                    match_full: ck,
                    deferrable: pk,
                    initially_deferred: pk && uq,
                    not_valid: ck,
                    comment: None, annotations: cons_anns,
                });
                let mut ix = index_def(&name, "ix fk", uq, &picked);
                ix.annotations = vec![Annotation::new("@note indice")];
                t.indexes.push(ix);
            }
            t
        })
}

fn reread(text: &str) -> Table {
    let (stmts, _) = parse_file(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let (schema, issues) = assemble(vec![("t.sql".into(), stmts)]);
    assert!(schema.opaque.is_empty(), "opaque: {:?}\nissues: {issues:?}\n{text}", schema.opaque);
    schema.tables.into_values().next().unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn write_then_read_is_identity(t in table()) {
        let text = write_table(&t);
        prop_assert_eq!(reread(&text), t, "{}", text);
    }

    #[test]
    fn write_is_idempotent(t in table()) {
        let once = write_table(&t);
        prop_assert_eq!(write_table(&reread(&once)), once);
    }
}
