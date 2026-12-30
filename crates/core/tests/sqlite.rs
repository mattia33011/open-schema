//! SQLite files: what is read, what is written, and that SQLite itself agrees.

use open_schema_core::dialect::Dialect;
use open_schema_core::model::*;
use open_schema_core::ops::{Edit, ColumnUpdate, ModelOp, State};
use open_schema_core::project::Project;
use open_schema_core::project::layout::render_schema;
use open_schema_core::session::{Op, Session};
use open_schema_core::sql::Language;
use proptest::prelude::*;
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn lang() -> &'static dyn Language {
    Dialect::Sqlite.language().unwrap()
}

fn q(name: &str) -> QName {
    QName::new("main", name)
}

fn read(sql: &str) -> (Schema, Vec<Issue>) {
    lang().read("f.sql", sql).unwrap_or_else(|e| panic!("{e}\n{sql}"))
}

/// The only table of a text, with nothing left as text.
fn table(sql: &str) -> Table {
    let (s, issues) = read(sql);
    assert!(s.opaque.is_empty() && issues.is_empty() && s.tables.len() == 1, "{issues:?} {:?}\n{sql}", s.opaque);
    s.tables.into_values().next().unwrap()
}

/// Everything a schema writes, tables first.
fn written(s: &Schema) -> String {
    let (tables, others): (Vec<_>, Vec<_>) = render_schema(s, &BTreeSet::new()).into_iter().partition(|(_, t)| t.contains("CREATE TABLE") || t.contains("VIRTUAL TABLE"));
    tables.into_iter().chain(others).map(|(_, t)| t).collect::<Vec<_>>().join("\n")
}

/// A value without spaces, upper case and the comments SQLite keeps in the name of a type.
fn plain(value: &str) -> String {
    let value = value.replace(' ', "").to_lowercase();
    ["\\n--@notex\\n", "\\n--@commenty\\n"].iter().fold(value, |v, c| v.replace(c, ""))
}

/// What SQLite says of the tables a text makes, names of constraints, spaces and upper case aside.
fn made_by(sql: &str) -> Result<Vec<String>, String> {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(sql).map_err(|e| e.to_string())?;
    let rows = |sql: &str| -> Vec<String> {
        let mut st = db.prepare(sql).unwrap();
        let n = st.column_count();
        let rows = st.query_map([], |r| (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i).map(|v| plain(&format!("{v:?}")))).collect::<Result<Vec<_>, _>>()).unwrap();
        rows.map(|r| r.unwrap().join(" ")).collect()
    };
    let per_table = |f: &str| rows(&format!("SELECT m.name, x.* FROM sqlite_schema m, {f}(m.name) x WHERE m.type = 'table' ORDER BY 1, 2, 3, 4"));
    let mut out = rows("SELECT type, name, tbl_name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_autoindex%' ORDER BY 1, 2");
    out.extend(rows("SELECT name, ncol, wr, strict FROM pragma_table_list ORDER BY 1"));
    out.extend(per_table("pragma_table_xinfo"));
    // Their order in the table is not kept: neither is the number SQLite gives them.
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };
    out.extend(sorted(rows("SELECT m.name, f.seq, f.\"table\", f.\"from\", f.\"to\", f.on_update, f.on_delete FROM sqlite_schema m, pragma_foreign_key_list(m.name) f")));
    out.extend(sorted(rows("SELECT m.name, i.\"unique\", i.origin, i.partial, (SELECT group_concat(quote(name) || \"desc\" || coll || key) FROM pragma_index_xinfo(i.name)) FROM sqlite_schema m, pragma_index_list(m.name) i WHERE m.type = 'table'")));
    Ok(out)
}

/// The text reads, writes the same twice, and SQLite makes the same of it before and after.
fn same_for_sqlite(sql: &str) -> Schema {
    let (s, _) = read(sql);
    let out = written(&s);
    let (again, _) = read(&out);
    assert_eq!(again.tables, s.tables, "{sql}\n---\n{out}");
    assert_eq!(written(&again), out);
    let (before, after) = (made_by(sql).unwrap_or_else(|e| panic!("{e}\n{sql}")), made_by(&out).unwrap_or_else(|e| panic!("{e}\n{out}")));
    assert_eq!(before, after, "{sql}\n---\n{out}");
    s
}

fn books() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/books")
}

fn files(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if e.is_dir() {
                dirs.push(e);
            } else {
                out.insert(e.strip_prefix(root).unwrap().to_path_buf(), fs::read_to_string(&e).unwrap().replace("\r\n", "\n"));
            }
        }
    }
    out
}

fn copy_of_books() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (p, text) in files(&books()) {
        fs::create_dir_all(dir.path().join(&p).parent().unwrap()).unwrap();
        fs::write(dir.path().join(p), text).unwrap();
    }
    dir
}

#[cfg(debug_assertions)] // unreleased dialects open only in development builds
#[test]
fn a_project_keeps_its_files_byte_for_byte() {
    let dir = copy_of_books();
    let before = files(dir.path());
    let p = Project::open(dir.path()).unwrap();
    assert!(p.issues.is_empty() && p.invalid_files.is_empty(), "{:?}", p.issues);
    assert_eq!(p.schema.tables.keys().map(|q| q.name.as_str()).collect::<Vec<_>>(), ["author", "book"]);
    let kinds: Vec<_> = p.schema.opaque.iter().map(|o| (o.kind.as_str(), o.name.as_ref().unwrap().name.as_str())).collect();
    assert_eq!(BTreeSet::from_iter(kinds), BTreeSet::from([("table", "book_search"), ("trigger", "book"), ("view", "cheap_book")]));
    let rendered: BTreeMap<_, _> = render_schema(&p.schema, &BTreeSet::new()).into_iter().map(|(p, t)| (PathBuf::from(p), t)).collect();
    assert_eq!(rendered, before.iter().filter(|(p, _)| p.starts_with("schema")).map(|(p, t)| (p.clone(), t.clone())).collect());
    same_for_sqlite(&written(&p.schema));

    let mut s = Session::new(p);
    s.save().unwrap();
    assert_eq!(files(dir.path()), before);
}

#[cfg(debug_assertions)]
#[test]
fn an_edited_project_is_still_one_for_sqlite() {
    let dir = copy_of_books();
    let mut s = Session::new(Project::open(dir.path()).unwrap());
    let comment = Some("As on the cover.\n\n  Or the pen name.".into());
    let ops = vec![
        ModelOp::RenameTable { table: q("author"), new_name: q("Writer") },
        ModelOp::RenameColumn { table: q("book"), column: "price".into(), new_name: "Net Price".into() },
        ModelOp::SetComment { table: q("Writer"), column: Some("name".into()), comment },
        ModelOp::AddIndex { table: q("Writer"), name: "by born".into(), columns: vec!["born".into()], unique: false },
    ];
    for op in ops {
        s.apply(vec![Op::Model(op)], None).unwrap();
    }
    s.save().unwrap();
    let text = |p: &str| fs::read_to_string(dir.path().join(p)).unwrap();
    let writer = text("schema/main/Writer.sql");
    assert!(writer.contains("  -- @comment As on the cover.\n  -- @comment\n  -- @comment   Or the pen name.\n  name TEXT"), "{writer}");
    assert!(writer.ends_with("CREATE INDEX \"by born\" ON Writer (born);\n"), "{writer}");
    assert!(!dir.path().join("schema/main/author.sql").exists());
    let book = text("schema/main/book.sql");
    for part in ["\"Net Price\" DECIMAL(10,2) DEFAULT 0.0 NOT NULL ON CONFLICT REPLACE", "CHECK (\"Net Price\" >= 0)", "REFERENCES Writer (id)", "WHERE \"Net Price\" > 0;"] {
        assert!(book.contains(part), "{part}\n{book}");
    }
    let p = Project::open(dir.path()).unwrap();
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    assert_eq!((&p.schema.tables, &p.schema.opaque.len()), (&s.state().tables, &s.state().opaque.len()));
    let tables: Vec<String> = p.schema.tables.values().map(|t| lang().write_table(t)).collect();
    made_by(&tables.join("\n")).unwrap();
}

/// Every edit here reads back well: SQLite is the one that would refuse the table.
#[cfg(debug_assertions)]
#[test]
fn edits_that_sqlite_refuses_are_refused() {
    let set = |kind: &str, value: &str| ColumnUpdate { data_type: (kind == "type").then(|| value.into()), default: (kind == "default").then(|| Edit::Set(value.into())), ..Default::default() };
    let alter = |t: &str, c: &str, kind: &str, value: &str| ModelOp::AlterColumn { table: q(t), column: c.into(), update: set(kind, value) };
    let add = |t: &str, c: &str| ModelOp::AddColumn { table: q(t), column: table(&format!("CREATE TABLE x ({c});")).columns.remove(0), position: None };
    let sql = |t: &str, sql: &str| ModelOp::SetTableSql { table: q(t), sql: sql.into() };
    let index = |name: &str| ModelOp::AddIndex { table: q("t"), name: name.into(), columns: vec!["a".into()], unique: false };
    let start = "CREATE TABLE t (a INTEGER, b TEXT, c AS (a) VIRTUAL, PRIMARY KEY (a AUTOINCREMENT));
        CREATE TABLE s (a INT, PRIMARY KEY (a)) STRICT, WITHOUT ROWID;\nCREATE INDEX i ON t (b);\nCREATE VIEW v AS SELECT 1;";
    let refused = [
        ("table t exists", ModelOp::CreateTable { table: table("CREATE TABLE T (a);") }, "The name t is already used"),
        ("table named as a view", ModelOp::CreateTable { table: table("CREATE TABLE V (a);") }, "The name v is already used"),
        ("rename", ModelOp::RenameTable { table: q("s"), new_name: q("I") }, "The name i is already used"),
        ("index", index("I"), "The name i is already used"),
        ("view", ModelOp::AddObjects { sql: "CREATE VIEW T AS SELECT 1;".into() }, "The name t is already used"),
        ("reserved", index("SQLite_x"), "sqlite_x: names that start with sqlite_"),
        ("column", add("t", "A TEXT"), "The column t.A already exists"),
        ("column renamed", ModelOp::RenameColumn { table: q("t"), column: "b".into(), new_name: "A".into() }, "The column t.A already exists"),
        ("strict", alter("s", "a", "type", "VARCHAR(9)"), "s.a: in a STRICT table"),
        ("strict without type", add("s", "b"), "s.b: in a STRICT table"),
        ("counter", alter("t", "a", "type", "INT"), "t: AUTOINCREMENT needs"),
        ("default", alter("t", "b", "default", "abc + 1"), "t.b: the default value cannot"),
        ("default in double quotes", alter("t", "b", "default", "\"abc\" || 'x'"), "t.b: the default value cannot"),
        ("default select", alter("t", "b", "default", "(SELECT 1)"), "t.b: the default value cannot"),
        ("no key", ModelOp::DropConstraint { table: q("s"), name: "s_pkey".into() }, "s: a WITHOUT ROWID table needs"),
        ("generated key", sql("t", "CREATE TABLE t (a, c AS (a), PRIMARY KEY (c));"), "t: a generated column cannot"),
        ("only generated", sql("t", "CREATE TABLE t (c AS (1));"), "t: at least one column"),
        ("counter without rowid", sql("t", "CREATE TABLE t (a INTEGER, PRIMARY KEY (a AUTOINCREMENT)) WITHOUT ROWID;"), "t: AUTOINCREMENT needs"),
    ];
    let session = |sql: &str| {
        let dir = tempfile::tempdir().unwrap();
        Project::create_for(Dialect::Sqlite, dir.path(), "x").unwrap();
        fs::write(dir.path().join("schema/all.sql"), sql).unwrap();
        (Session::new(Project::open(dir.path()).unwrap()), dir)
    };
    for (what, op, message) in refused {
        let (mut s, _dir) = session(start);
        let mut wrong = s.state();
        let e = s.apply(vec![Op::Model(op.clone())], None).map(|_| ()).expect_err(what);
        assert!(e.starts_with(message), "{what}: {e}");
        // SQLite agrees, and nothing changed.
        open_schema_core::ops::apply_model_op(&mut wrong, op).unwrap();
        let schema = Schema { dialect: Dialect::Sqlite, tables: wrong.tables, opaque: wrong.opaque, ..Default::default() };
        made_by(&written(&schema)).expect_err(what);
        assert!(!s.state().tables.contains_key(&q("T")) && s.state().tables[&q("t")].columns.len() == 3);
    }
    let allowed = [
        ("another case", ModelOp::RenameTable { table: q("t"), new_name: q("T") }),
        ("trigger named as a table", ModelOp::AddObjects { sql: "CREATE TRIGGER t AFTER INSERT ON t BEGIN SELECT 1; END;".into() }),
        ("text", alter("t", "b", "default", "'abc'")),
        ("name alone", alter("t", "b", "default", "abc")),
        ("function", alter("t", "b", "default", "abs(-1)")),
        ("word", alter("t", "b", "default", "current_date")),
        ("true", alter("t", "b", "default", "true")),
        ("any", add("s", "b any")),
        ("counter", alter("t", "a", "type", "integer")),
    ];
    for (what, op) in allowed {
        let (mut s, _dir) = session(start);
        s.apply(vec![Op::Model(op)], None).unwrap_or_else(|e| panic!("{what}: {e}"));
        let State { tables, opaque, .. } = s.state();
        made_by(&written(&Schema { dialect: Dialect::Sqlite, tables, opaque, ..Default::default() })).unwrap_or_else(|e| panic!("{what}: {e}"));
    }
    // What was wrong in the files does not stop the other edits.
    let (mut s, _dir) = session("CREATE TABLE t (a, A);");
    s.apply(vec![Op::Model(add("t", "b"))], None).unwrap();
    s.apply(vec![Op::Model(add("t", "B"))], None).unwrap_err();
}

/// The edits an end-to-end test of the app sends (`app/e2e/sqlite.spec.ts`), on real files.
#[cfg(debug_assertions)]
#[test]
fn the_edits_of_the_app_are_saved_and_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Project::create_for(Dialect::Sqlite, dir.path(), "books").unwrap());
    let edits: Vec<Op> = serde_json::from_str(include_str!("data/sqlite_app_edits.json")).unwrap();
    for op in edits {
        s.apply(vec![op], None).unwrap();
    }
    s.save().unwrap();
    let sql = fs::read_to_string(dir.path().join("schema/main/Author.sql")).unwrap();
    let expected = "-- @comment Who writes
-- @prior a name that is longer than the 63 bytes of PostgreSQL, which SQLite takes
-- @prior nuova_tabella
CREATE TABLE Author (
  -- @comment Given by SQLite
  id INTEGER,
  -- @prior colonna
  \"Birth Year\" REAL DEFAULT 1.5,
  CONSTRAINT nuova_tabella_pkey PRIMARY KEY (id)
);
";
    assert_eq!(sql, expected);
    let p = Project::open(dir.path()).unwrap();
    assert!(p.issues.is_empty() && p.schema.tables == s.state().tables, "{:?}", p.issues);
    // The exported page has no schema to show; that of PostgreSQL does not say it.
    let page = |p: &Project| open_schema_core::export::embed_json(&open_schema_core::export::doc(p));
    assert!(page(&p).contains("\"plain_names\":true") && !page(&Project::create(tempfile::tempdir().unwrap().path(), "x").unwrap()).contains("plain_names"));
    // The key numbers itself, as an identity does in PostgreSQL.
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(&sql).unwrap();
    db.execute_batch("INSERT INTO Author DEFAULT VALUES; INSERT INTO Author DEFAULT VALUES;").unwrap();
    assert_eq!(db.query_row("SELECT max(id) || ' ' || max(\"Birth Year\") FROM Author", [], |r| r.get::<_, String>(0)).unwrap(), "2 1.5");
}

#[cfg(debug_assertions)]
#[test]
fn files_that_are_not_valid_are_left_alone() {
    let dir = copy_of_books();
    let bad = "CREATE TABLE a (id INTEGER);\nCOMMENT ON TABLE a IS 'x';\n";
    fs::write(dir.path().join("schema/main/a.sql"), bad).unwrap();
    let p = Project::open(dir.path()).unwrap();
    assert!(p.invalid_files.contains("schema/main/a.sql") && p.schema.tables.len() == 2);
    assert_eq!(p.issues.len(), 1);
    assert!(p.issues[0].code == "invalid-file" && p.issues[0].message.contains("line 2: syntax error near 'COMMENT'"), "{:?}", p.issues);
    Session::new(p).save().unwrap();
    assert_eq!(fs::read_to_string(dir.path().join("schema/main/a.sql")).unwrap(), bad);
}

#[test]
fn a_table_becomes_canonical() {
    let s = same_for_sqlite(
        "create table if not exists main.[Order Items] (  -- a plain comment is not kept
            ID integer primary key asc on conflict fail autoincrement,
            `a``b` varchar ( 10 , 2 ) null default(  -  1 ) check(length( \"a`b\" )>0),
            Email text constraint mail unique on conflict replace not null on conflict ignore,
            parent int references [order items] on delete set default match full not deferrable initially immediate,
            x default current_timestamp, y default +5, z default 'a' collate rtrim, w as (ID+- 1), k default null,
            check(\"Order Items\".x <> email) constraint two unique(email, PARENT)
            foreign key (y, z) references other(a, b) on update no action deferrable
        );
        create table other (a, b, unique (a, b));
        create unique index if not exists main.i on \"order items\"(email desc, lower( x )) where x is not null;",
    );
    assert_eq!(
        lang().write_table(&s.tables[&q("Order Items")]),
        "CREATE TABLE \"Order Items\" (
  ID integer,
  \"a`b\" varchar(10,2) DEFAULT -1,
  Email text NOT NULL ON CONFLICT IGNORE,
  parent int,
  x DEFAULT CURRENT_TIMESTAMP,
  y DEFAULT +5,
  z COLLATE rtrim DEFAULT 'a',
  w GENERATED ALWAYS AS (ID + -1) VIRTUAL,
  k DEFAULT NULL,
  CONSTRAINT \"Order Items_pkey\" PRIMARY KEY (ID AUTOINCREMENT) ON CONFLICT FAIL,
  CONSTRAINT \"Order Items_a`b_check\" CHECK (length(\"a`b\") > 0),
  CONSTRAINT mail UNIQUE (Email) ON CONFLICT REPLACE,
  CONSTRAINT \"Order Items_check\" CHECK (x <> email),
  CONSTRAINT two UNIQUE (Email, parent),
  CONSTRAINT \"Order Items_parent_fkey\" FOREIGN KEY (parent) REFERENCES \"Order Items\" MATCH FULL ON DELETE SET DEFAULT,
  CONSTRAINT \"Order Items_y_z_fkey\" FOREIGN KEY (y, z) REFERENCES other (a, b) DEFERRABLE
);

CREATE UNIQUE INDEX i ON \"Order Items\" (email DESC, lower(x)) WHERE x IS NOT NULL;
"
    );
    assert_eq!(s.tables[&q("Order Items")].indexes[0].columns, ["Email"]);
}

#[test]
fn defaults_have_parentheses_when_sqlite_wants_them() {
    let default = |sql: &str| lang().write_column(&table(&format!("CREATE TABLE t (a DEFAULT {sql})")).columns[0]);
    // A keyword without quotes is a text: in parentheses it would be an error.
    for (from, to) in [("desc", "desc"), ("null", "NULL"), ("(1)", "1"), ("- 1", "-1"), ("- 'a'", "(-'a')"), ("(1+1)", "(1 + 1)"), ("(:x)", "(:x)"), ("\"a\"", "\"a\"")] {
        assert_eq!(default(from), format!("a DEFAULT {to}"));
        assert_eq!(default(to), default(from));
    }
}

#[test]
fn names_of_constraints_do_not_clash() {
    let t = table("CREATE TABLE t (a UNIQUE, b CHECK (b > 0) CHECK (b < 9), UNIQUE (a), CONSTRAINT T_A_KEY CHECK (a > b), CHECK (1))");
    assert_eq!(t.constraints.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["t_a_key1", "t_b_check", "t_b_check1", "t_a_key2", "T_A_KEY", "t_check"]);
}

#[test]
fn what_the_model_does_not_cover_stays_as_written() {
    let kept = [
        "CREATE TABLE t (id INTEGER PRIMARY KEY DESC)",
        "CREATE TABLE t (a, b, PRIMARY KEY (a  DESC, b COLLATE nocase))",
        "CREATE TABLE t (a CONSTRAINT nn NOT NULL)",
        "CREATE TABLE t (a DEFAULT 1 DEFAULT 2)",
        "CREATE TABLE t (a CONSTRAINT x)",
        "CREATE TABLE t (a, CONSTRAINT x UNIQUE (a), CONSTRAINT X CHECK (a))",
        "CREATE TABLE t (a REFERENCES u ON INSERT CASCADE)",
        "CREATE TABLE t (a REFERENCES u MATCH partial)",
        "CREATE TABLE t AS SELECT 1  AS a",
    ];
    for sql in kept {
        let (s, issues) = read(&format!("-- @note a\n{sql};"));
        assert!(s.tables.is_empty() && issues.is_empty(), "{sql}");
        let o = &s.opaque[0];
        assert_eq!((o.kind.as_str(), o.name.as_ref(), o.sql.as_str()), ("table", Some(&q("t")), sql));
        assert_eq!(lang().write_opaque(o), format!("-- @note a\n{sql};\n"));
        let issues = lang().parse(sql).unwrap().1;
        assert!(issues.len() == 1 && issues[0].code == "opaque-statement" && issues[0].severity == Severity::Info, "{sql}: {issues:?}");
    }
    let kind = |sql: &str| {
        let o = read(sql).0.opaque.remove(0);
        (o.kind, o.name.map(|n| n.name))
    };
    for sql in ["CREATE TEMP TABLE t (a)", "CREATE TABLE temp.t (a)", "CREATE TEMP VIEW v AS SELECT 1", "CREATE INDEX temp.i ON t (a)", "ALTER TABLE t ADD COLUMN b", "PRAGMA user_version = 3", "CREATE TEMP TRIGGER g AFTER INSERT ON t BEGIN SELECT 1; END"] {
        assert_eq!(kind(sql), ("other".into(), None), "{sql}");
    }
    assert_eq!(kind("CREATE TRIGGER \"on\" INSTEAD OF UPDATE OF a ON [v 1] BEGIN SELECT 1; END"), ("trigger".into(), Some("v 1".into())));
    // Every text of a table that is kept goes with it.
    let (s, _) = read("CREATE VIRTUAL TABLE V USING fts5(a);\nCREATE INDEX i ON v (a);");
    assert_eq!(s.opaque.iter().map(|o| (o.kind.as_str(), o.name.clone().unwrap())).collect::<Vec<_>>(), [("table", q("V")), ("table-part", q("V"))]);
}

#[test]
fn names_that_clash_or_are_missing_are_reported() {
    let codes = |sql: &str| {
        let (s, issues) = read(sql);
        (s.tables.len(), s.opaque.len(), issues.into_iter().map(|i| (i.code, i.line.unwrap())).collect::<Vec<_>>())
    };
    assert_eq!(codes("CREATE TABLE t (a);\nCREATE TABLE T (a);"), (1, 1, vec![("duplicate-name".into(), 2)]));
    assert_eq!(codes("CREATE TABLE t (a);\nCREATE TABLE u (a);\nCREATE INDEX i ON t (a);\nCREATE INDEX I ON u (a);"), (2, 1, vec![("duplicate-name".into(), 4)]));
    assert_eq!(codes("CREATE INDEX i ON t (a);"), (0, 1, vec![("missing-reference".into(), 1)]));
}

#[test]
fn annotations_go_to_what_follows() {
    let sql = "-- @note table\r\n--@comment one\r\nCREATE TABLE t ( -- @comment of a\r\n  a INT, -- @flag red b\r\n  b, -- @note check\r\n  CHECK (a > 0)\r\n  -- @comment two\r\n);\r\n-- @Bad\r\nCREATE INDEX i ON t (a);\r\n-- @late x\r\n";
    let (stmts, issues) = lang().parse(sql).unwrap();
    assert_eq!(issues.iter().map(|i| (i.code.as_str(), i.line.unwrap())).collect::<Vec<_>>(), [("bad-annotation", 9), ("bad-annotation", 11)]);
    let (s, _) = lang().assemble(vec![("f.sql".into(), stmts)]);
    let t = &s.tables[&q("t")];
    assert_eq!((t.comment.as_deref(), t.columns[0].comment.as_deref()), (Some("one\ntwo"), Some("of a")));
    let raw = |a: &[Annotation]| a.iter().map(|a| a.raw.clone()).collect::<Vec<_>>();
    assert_eq!((raw(&t.annotations), raw(&t.columns[1].annotations), raw(&t.constraints[0].annotations)), (vec!["@note table".into()], vec!["@flag red b".into()], vec!["@note check".into()]));
    assert_eq!(raw(&t.indexes[0].annotations), ["@Bad", "@late x"]);
    // A carriage return alone would end the comment in the file that is written.
    assert_eq!(raw(&table("CREATE TABLE t (\n-- @note a\rb\na)").columns[0].annotations), ["@note a b"]);
    // With nothing to go to, it is only reported.
    assert_eq!(lang().parse("-- @note x").unwrap().1.len(), 1);
    // A `--` in a string is not a comment, and an empty comment is none.
    let t = table("-- @comment\nCREATE TABLE t (a DEFAULT '\n-- @note x')");
    assert!(t.comment.is_none() && t.annotations.is_empty() && t.columns[0].annotations.is_empty());
}

#[test]
fn errors_say_the_line() {
    let e = |sql: &str| lang().parse(sql).unwrap_err();
    assert_eq!(e("CREATE TABLE t (a);\n\nCREATE TABLE u (a,,b);"), "line 3: syntax error near ','");
    assert_eq!(e("-- x\nCREATE TABLE t (a"), "line 2: incomplete SQL statement");
    assert_eq!(e("SELECT 1;\n\0"), "line 2: NUL character");
    assert!(lang().parse("\u{feff}  \n ; -- x").unwrap().0.is_empty());
}

#[test]
fn types_names_and_expressions() {
    let l = lang();
    let types = [("", ""), (" int ", "int"), ("unsigned  big int", "unsigned big int"), ("DECIMAL( 10 , -2 )", "DECIMAL(10,-2)"), ("\"my type\"", "\"my type\"")];
    for (from, to) in types {
        assert_eq!(l.normalize_type(from).as_deref(), Ok(to));
    }
    for bad in ["int NOT NULL", "int, b", "int) --", "int GENERATED ALWAYS", "1", "int; DROP"] {
        assert!(l.normalize_type(bad).is_err(), "{bad}");
    }
    let exprs = [
        ("a>-1 and b is not null", "a > -1 AND b IS NOT NULL"),
        ("a- -1 - - 2", "a - -1 - -2"),
        ("cast(a as varchar(3,4)) || Lower ( 'X' )", "CAST(a AS varchar(3,4)) || Lower('X')"),
        ("a in(1,2) or (a,b)=(1,~2)", "a IN (1, 2) OR (a, b) = (1, ~2)"),
        ("case when t . a then x'aB' else null end -1", "CASE WHEN t.a THEN x'aB' ELSE NULL END - 1"),
        ("replace(a,\"b\",[c d]) like 'x' escape '\\' -- why", "replace(a, \"b\", [c d]) LIKE 'x' ESCAPE '\\'"),
        ("a->>'$.b' /* c */ glob 'z'", "a ->> '$.b' GLOB 'z'"),
    ];
    for (from, to) in exprs {
        assert_eq!(l.normalize_expr(from).as_deref(), Ok(to));
        assert_eq!(l.normalize_expr(to).as_deref(), Ok(to));
    }
    for bad in ["", "1, 2", "1) CHECK (2", "1)); SELECT ((1", "a b"] {
        assert!(l.normalize_expr(bad).is_err(), "{bad}");
    }
    for (name, quoted) in [("id", "id"), ("Id", "Id"), ("_a1", "_a1"), ("key", "\"key\""), ("order", "\"order\""), ("true", "\"true\""), ("1a", "\"1a\""), ("a\"b", "\"a\"\"b\""), ("è", "\"è\""), ("a b", "\"a b\"")] {
        assert_eq!(l.quote(name), quoted);
    }
    assert!(l.check_name("a b").is_ok() && l.check_name("").is_err() && l.check_name("a\0").is_err());
}

#[test]
fn columns_and_tables_are_renamed_where_they_are_named() {
    let l = lang();
    assert_eq!(l.rename_column_in_expr("A > a.b + lower(a) AND [a] <> 'a' AND a(1)", "a", "new one").unwrap(), "\"new one\" > a.b + lower(\"new one\") AND \"new one\" <> 'a' AND a(1)");
    assert!(l.rename_column_in_expr("a >", "a", "b").is_err());
    assert!(l.expr_uses_column("x + A", "a") && !l.expr_uses_column("a.x + 'a' + a(1)", "a") && !l.expr_uses_column("a >", "a"));
    let ix = l.new_index(&q("a t"), "a", &["a".into(), "Order".into()], true).unwrap();
    assert_eq!((ix.definition.as_str(), ix.unique, ix.columns.len()), ("CREATE UNIQUE INDEX a ON \"a t\" (a, \"Order\")", true, 2));
    assert_eq!(l.rename_column_in_index(&ix.definition, "a", "b").unwrap(), "CREATE UNIQUE INDEX a ON \"a t\" (b, \"Order\")");
    assert_eq!(l.rename_table_in_index(&ix.definition, &q("u")).unwrap(), "CREATE UNIQUE INDEX a ON u (a, \"Order\")");
    assert!(l.index_uses_column("CREATE INDEX i ON t (x) WHERE a > 0", "A") && !l.index_uses_column("CREATE INDEX a ON a (x)", "a"));
    for bad in ["SELECT 1", "CREATE TABLE t (a)", "SELECT 1; SELECT 2", "nothing"] {
        assert!(l.rename_table_in_index(bad, &q("u")).is_err() && !l.index_uses_column(bad, "a"), "{bad}");
    }
    let fk = table("CREATE TABLE t (a REFERENCES u)").foreign_keys.remove(0);
    assert_eq!(l.write_foreign_key(&q("t"), &fk), "CONSTRAINT t_a_fkey FOREIGN KEY (a) REFERENCES u");
    assert!(l.facts("SELECT 1").relations.is_empty() && l.read_grant("SELECT 1").is_none());
}

const NAMES: &[&str] = &["id", "Name", "order", "a b", "x\"y", "true", "è", "_k", "key", "[z]"];
const TYPES: &[&str] = &["", "INTEGER", "text", "VARCHAR(35)", "UNSIGNED BIG INT", "DECIMAL(10,2)", "\"odd type\""];
const DEFAULTS: &[&str] = &["1", "-1", "'it''s'", "NULL", "CURRENT_TIMESTAMP", "1 + 2", "lower('A')", "x'00'", "TRUE", "-'a'"];
const NOTES: &[&str] = &["@flag red to do", "@note hi", "@@odd", "@comments no"];
const TEXTS: &[&str] = &["Suppliers", "it's", "one\ntwo", "\n", " spaces  ", "-- @note no", "✓"];
const CONFLICTS: &[&str] = &["ON CONFLICT IGNORE", "ON CONFLICT ABORT"];

fn notes() -> impl Strategy<Value = Vec<Annotation>> {
    prop::collection::vec(prop::sample::select(NOTES).prop_map(Annotation::new), 0..3)
}

fn text() -> impl Strategy<Value = Option<String>> {
    prop::option::of(prop::sample::select(TEXTS).prop_map(String::from))
}

fn column(name: String) -> impl Strategy<Value = Column> {
    let conflict = prop::option::of(prop::sample::select(CONFLICTS));
    (prop::sample::select(TYPES), any::<bool>(), 0..5, prop::sample::select(DEFAULTS), prop::option::of(Just("NOCASE")), text(), notes(), conflict).prop_map(move |(ty, not_null, kind, expr, coll, comment, annotations, conflict)| Column {
        name: name.clone(),
        data_type: ty.into(),
        not_null,
        default: (kind == 1).then(|| expr.into()),
        identity: None,
        generated: (kind > 2).then(|| Generated { expr: "length('a') * 2".into(), stored: kind == 4 }),
        collation: coll.map(String::from),
        comment,
        native_options: conflict.filter(|_| not_null).map(String::from).into_iter().collect(),
        annotations,
    })
}

fn any_table() -> impl Strategy<Value = Table> {
    let columns = prop::sample::subsequence(NAMES, 1..NAMES.len()).prop_flat_map(|names| names.into_iter().map(|n| column(n.into())).collect::<Vec<_>>());
    (columns, prop::sample::select(NAMES), text(), notes(), any::<[bool; 8]>(), prop::sample::select(CONFLICTS)).prop_map(|(columns, name, comment, annotations, on, conflict)| {
        let mut t = Table { columns, comment, annotations: annotations.clone(), ..Table::new(q(name)) };
        // A generated column cannot be in a primary key, and one is enough for SQLite.
        let plain: Vec<String> = t.columns.iter().filter(|c| c.generated.is_none()).map(|c| c.name.clone()).collect();
        let options = |o: bool| if o { vec![conflict.to_string()] } else { vec![] };
        let mut add = |name: &str, kind, native_options| t.constraints.push(Constraint { name: name.into(), kind, native_options, annotations: annotations.clone() });
        if on[0] && !plain.is_empty() {
            add("pk", ConstraintKind::PrimaryKey { columns: plain.clone() }, options(on[1]));
        }
        if on[2] {
            add("Uq 1", ConstraintKind::Unique { columns: vec![t.columns[0].name.clone()], nulls_not_distinct: false }, options(on[1]));
        }
        if on[3] {
            add("order", ConstraintKind::Check { expr: "1 + 2 > 0".into() }, vec![]);
        }
        if on[4] {
            let action = if on[1] { FkAction::Cascade } else { FkAction::SetNull };
            t.foreign_keys.push(ForeignKey { name: "fk".into(), columns: vec![t.columns[0].name.clone()], ref_table: q("Other one"), ref_columns: if on[5] { vec!["a b".into()] } else { vec![] }, on_delete: action, on_update: FkAction::NoAction, match_full: on[5], deferrable: on[6], initially_deferred: on[6] && on[1], not_valid: false, annotations: annotations.clone() });
            t.indexes.push(Index { annotations, ..lang().new_index(&t.name, "ix 1", &[t.columns[0].name.clone()], on[2]).unwrap() });
        }
        if on[7] {
            // Both, only where SQLite takes them: a table without rowid needs a key.
            t.native_options = if on[0] && !plain.is_empty() { vec!["WITHOUT ROWID".into()] } else { vec![] };
        }
        t
    })
}

/// Pieces that make texts the parser often takes.
const PIECES: &[&str] = &[
    "CREATE TABLE t (", "a", " INTEGER", " PRIMARY KEY", " DESC", " AUTOINCREMENT", ",", " b", ")", " STRICT", ";", " UNIQUE", " (a)", " CHECK (a > - 1)", " DEFAULT", " -1", " (1)", " NOT NULL", " ON CONFLICT", " IGNORE", " REFERENCES u", " (b)",
    " ON DELETE CASCADE", " NOT DEFERRABLE", " INITIALLY DEFERRED", " CONSTRAINT c", " FOREIGN KEY", " COLLATE nocase", " GENERATED ALWAYS", " AS (a)", " STORED", "\n-- @note x\n", "\n-- @comment y\n", " NULL", " MATCH FULL", " WITHOUT ROWID", "CREATE INDEX i ON t (a DESC, lower(b))", " WHERE a",
    "CREATE TRIGGER g AFTER INSERT ON t BEGIN SELECT 1; END", "CREATE VIEW v AS SELECT 1", "'", "[", "\"", "è", "(", " GENERATED",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn a_table_written_reads_back_the_same(t in any_table()) {
        let out = lang().write_table(&t);
        let (s, _) = read(&out);
        prop_assert!(s.opaque.is_empty(), "{:?}\n{out}", s.opaque);
        prop_assert_eq!(s.tables.get(&t.name), Some(&t), "{}", out);
        // SQLite wants at least a column that is not generated.
        if t.columns.iter().any(|c| c.generated.is_none()) {
            prop_assert!(made_by(&out).is_ok(), "{:?}\n{}", made_by(&out), out);
        }
    }

    #[test]
    fn what_is_read_is_written_and_read_the_same(pieces in prop::collection::vec(prop::sample::select(PIECES), 0..24), head in any::<bool>()) {
        let sql = format!("{}{}{}", if head { PIECES[0] } else { "" }, pieces.concat(), if head { ")" } else { "" });
        if let Ok((stmts, _)) = lang().parse(&sql) {
            let (s, _) = lang().assemble(vec![("f.sql".into(), stmts)]);
            let out = written(&s);
            let (again, _) = read(&out);
            prop_assert_eq!(&again.tables, &s.tables, "{}\n---\n{}", sql, out);
            prop_assert_eq!(written(&again), out.clone());
            if let Ok(before) = made_by(&sql) {
                prop_assert_eq!(made_by(&out), Ok(before), "{}\n---\n{}", sql, out);
            }
        }
    }

    #[test]
    fn expressions_stay_the_same_once_canonical(parts in prop::collection::vec(prop::sample::select(&["a", "-", "+", "~", " ", "1", "(", ")", "lower(", "'x'", " and ", " not ", "||", "->", ".", "\"q\"", " is null", ",", "cast(a as int(3,4))", "/*c*/", " collate nocase", " in (1,2)", "NULL"][..]), 1..12)) {
        if let Ok(e) = lang().normalize_expr(&parts.concat()) {
            let again = lang().normalize_expr(&e);
            prop_assert_eq!(again.as_deref(), Ok(e.as_str()));
        }
    }
}
