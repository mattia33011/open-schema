//! What the proof of issue 81 has to show, on the files in `files/`.

use open_schema_sqlite_proof::{Comment, line_of, read};
use syntaqlite::nodes::{
    ConflictAction, Stmt, TableConstraintItem, TableConstraintType, TriggerEventType, TriggerTiming,
};

const SHOP: &str = include_str!("../files/shop.sql");
const BROKEN: &str = include_str!("../files/broken.sql");
const CRLF: &str = include_str!("../files/crlf.sql");

/// (name, `STRICT`, `WITHOUT ROWID`, columns with their type) of each table.
type Table = (String, bool, bool, Vec<(String, String)>);

fn tables(sql: &str) -> Vec<Table> {
    let mut tables = Vec::new();
    read(sql, |statement, root| {
        if let Stmt::CreateTableStmt(table) = root {
            let mut columns = Vec::new();
            if let Some(list) = table.columns() {
                for column in list.iter() {
                    let id = column.column_name().expect("a name").node_id().into();
                    let (name, _) = statement.node_text(id).expect("the range of the name");
                    columns.push((name.to_string(), column.type_name().to_string()));
                }
            }
            tables.push((
                table.table_name().to_string(),
                table.flags().strict(),
                table.flags().without_rowid(),
                columns,
            ));
        }
    })
    .expect("a valid file");
    tables
}

#[test]
fn strict_and_without_rowid() {
    let options: Vec<_> = tables(SHOP)
        .into_iter()
        .map(|(name, strict, without_rowid, _)| (name, strict, without_rowid))
        .collect();
    assert_eq!(
        options,
        [
            ("customers".to_string(), false, false),
            ("codes".to_string(), true, false),
            ("order_lines".to_string(), false, true),
            ("both_options".to_string(), true, true),
        ]
    );
}

#[test]
fn type_names_of_several_words() {
    let columns = &tables(SHOP)[0].3;
    let columns: Vec<_> = columns
        .iter()
        .map(|(name, kind)| (name.as_str(), kind.as_str()))
        .collect();
    assert_eq!(
        columns,
        [
            ("id", "INTEGER"),
            ("big", "UNSIGNED BIG INT"),
            ("name", "VARYING CHARACTER(255)"),
            ("ratio", "DOUBLE PRECISION"),
            ("untyped", ""),
        ]
    );
}

#[test]
fn on_conflict_on_the_table() {
    let mut constraints = Vec::new();
    read(SHOP, |_, root| {
        if let Stmt::CreateTableStmt(table) = root
            && let Some(list) = table.table_constraints()
        {
            for items in list.iter() {
                for item in items.iter() {
                    if let TableConstraintItem::TableConstraint(constraint) = item {
                        constraints.push((constraint.kind(), constraint.onconf()));
                    }
                }
            }
        }
    })
    .expect("a valid file");
    assert_eq!(
        constraints,
        [
            (TableConstraintType::PrimaryKey, ConflictAction::Replace),
            (TableConstraintType::Unique, ConflictAction::Ignore),
            (TableConstraintType::Check, ConflictAction::Abort),
        ]
    );
}

#[test]
fn triggers() {
    let mut triggers = Vec::new();
    read(SHOP, |statement, root| {
        if let Stmt::CreateTriggerStmt(trigger) = root {
            let event = trigger.event().expect("an event");
            let text = statement.text().as_str().trim();
            // The whole body belongs to the trigger, semicolons included.
            assert!(text.contains("CREATE TRIGGER"), "{text}");
            assert!(text.trim_end_matches(';').ends_with("END"), "{text}");
            triggers.push((
                trigger.trigger_name().to_string(),
                trigger.timing(),
                event.event_type(),
                trigger.when_expr().is_some(),
                trigger.body().map_or(0, |body| body.iter().count()),
            ));
        }
    })
    .expect("a valid file");
    assert_eq!(
        triggers,
        [
            (
                "customers_renamed".to_string(),
                TriggerTiming::After,
                TriggerEventType::Update,
                true,
                2
            ),
            (
                "names_insert".to_string(),
                TriggerTiming::InsteadOf,
                TriggerEventType::Insert,
                false,
                1
            ),
        ]
    );
}

#[test]
fn every_statement_is_read() {
    let mut count = 0;
    read(SHOP, |_, _| count += 1).expect("a valid file");
    assert_eq!(count, 8);
}

/// Each comment once, in order, with the offset at which the file really has it.
fn assert_positions(sql: &str, comments: &[Comment]) {
    for comment in comments {
        assert_eq!(&sql[comment.offset..][..comment.text.len()], comment.text);
        assert_eq!(comment.line, line_of(sql, comment.offset));
        assert!(comment.is_line == comment.text.starts_with("--"));
    }
}

#[test]
fn comments_and_their_positions() {
    let comments = read(SHOP, |_, _| {}).expect("a valid file");
    assert_positions(SHOP, &comments);
    let seen: Vec<_> = comments.iter().map(|c| (c.line, c.text.as_str())).collect();
    assert_eq!(
        seen,
        [
            (1, "-- @group sales"),
            (2, "-- The customers of the shop: città, naïve."),
            (4, "-- @color blue"),
            (16, "/* free text */"),
            (28, "-- keep the history; this semicolon is in a comment"),
            (39, "-- the end of the file"),
        ]
    );
}

#[test]
fn positions_with_crlf() {
    assert!(CRLF.contains("\r\n"), "git must not change this file");
    let comments = read(CRLF, |_, _| {}).expect("a valid file");
    assert_positions(CRLF, &comments);
    let seen: Vec<_> = comments
        .iter()
        .map(|c| (c.line, c.text.trim_end()))
        .collect();
    assert_eq!(seen, [(1, "-- @one"), (3, "-- @two")]);
}

#[test]
fn syntax_error_with_its_line() {
    let error = read(BROKEN, |_, _| {}).expect_err("`NOT NUL` is not SQL");
    assert_eq!(error.line, 5, "{}", error.message);
    assert!(error.message.contains("NUL"), "{}", error.message);
}

/// The files are what the tests take them for: `SQLite` itself runs the valid ones and refuses the
/// broken one. `syntaqlite` only knows the grammar, so it also accepts what `SQLite` refuses.
#[test]
fn sqlite_agrees() {
    let run = |sql| {
        rusqlite::Connection::open_in_memory()
            .expect("a database")
            .execute_batch(sql)
    };
    run(SHOP).expect("valid for SQLite");
    run(CRLF).expect("valid for SQLite");
    run(BROKEN).expect_err("not valid for SQLite");

    let strict = "CREATE TABLE t (a UNSIGNED BIG INT) STRICT;";
    assert!(read(strict, |_, _| {}).is_ok());
    run(strict).expect_err("STRICT has its own list of types");
}
