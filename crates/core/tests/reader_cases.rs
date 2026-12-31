//! Every construct the reader models, and every one it deliberately keeps as text.
use open_schema_core::model::*;
use open_schema_core::sql::{assemble, parse_file, write_table};

fn load(sql: &str) -> (Schema, Vec<Issue>) {
    let (stmts, mut issues) = parse_file(sql).unwrap_or_else(|e| panic!("{e}: {sql}"));
    let (schema, more) = assemble(vec![("t.sql".into(), stmts)]);
    issues.extend(more);
    (schema, issues)
}

fn table<'a>(s: &'a Schema, schema: &str, name: &str) -> &'a Table {
    s.tables.get(&QName::new(schema, name)).unwrap_or_else(|| panic!("{schema}.{name} missing: {:?}", s.opaque))
}

#[test]
fn create_schema_elements_are_expanded_and_qualified() {
    let (s, issues) = load(
        "-- @flag green\nCREATE SCHEMA app\n  CREATE TABLE a (id int PRIMARY KEY)\n  CREATE TABLE b (a_id int REFERENCES a)\n  CREATE VIEW v AS SELECT * FROM a\n  CREATE INDEX ON b (a_id)\n  CREATE SEQUENCE s\n  CREATE TRIGGER tr AFTER INSERT ON a FOR EACH ROW EXECUTE FUNCTION f()\n  CREATE TABLE p (x int) PARTITION BY RANGE (x)\n  CREATE TABLE c (a_id int, FOREIGN KEY (a_id) REFERENCES a)\n  CREATE TABLE l (LIKE a)\n  GRANT SELECT ON a TO public;",
    );
    assert!(issues.iter().any(|i| i.code == "opaque-statement"), "{issues:?}");
    assert_eq!(table(&s, "app", "b").foreign_keys[0].ref_table, QName::new("app", "a"));
    assert_eq!(table(&s, "app", "b").indexes.len(), 1);
    assert_eq!(table(&s, "app", "c").foreign_keys[0].ref_table, QName::new("app", "a"));
    let kinds: Vec<_> = s.opaque.iter().map(|o| (o.kind.as_str(), o.name.as_ref().map(|q| q.to_string()))).collect();
    assert!(kinds.contains(&("schema", Some("app.app".into()))));
    assert!(kinds.contains(&("view", Some("app.v".into()))));
    assert!(kinds.contains(&("sequence", Some("app.s".into()))));
    assert!(kinds.contains(&("trigger", Some("app.a".into()))));
    assert!(kinds.contains(&("table", Some("app.p".into()))));
    assert_eq!(s.opaque.iter().find(|o| o.kind == "schema").unwrap().annotations[0].raw, "@flag green");
}

#[test]
fn alter_table_column_changes_fold_into_the_table() {
    let (s, issues) = load(
        "CREATE TABLE t (a int, b text, c int NOT NULL, d int DEFAULT 1);
         ALTER TABLE t ADD COLUMN e int PRIMARY KEY;
         ALTER TABLE t ADD COLUMN f int REFERENCES t (e);
         ALTER TABLE t DROP COLUMN b;
         ALTER TABLE t ALTER COLUMN a SET DEFAULT 5;
         ALTER TABLE t ALTER COLUMN d DROP DEFAULT;
         ALTER TABLE t ALTER COLUMN a SET NOT NULL;
         ALTER TABLE t ALTER COLUMN c DROP NOT NULL;
         ALTER TABLE t ALTER COLUMN a TYPE bigint;",
    );
    assert!(issues.is_empty(), "{issues:?}");
    let t = table(&s, "public", "t");
    let names: Vec<_> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a", "c", "d", "e", "f"]);
    let a = &t.columns[0];
    assert_eq!((a.data_type.as_str(), a.not_null, a.default.as_deref()), ("bigint", true, Some("5")));
    assert!(!t.columns[1].not_null && t.columns[2].default.is_none());
    assert!(t.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::PrimaryKey { columns } if columns == &["e"])));
    assert_eq!(t.foreign_keys.len(), 1);
}

#[test]
fn unmodelled_alters_stay_text_and_bad_targets_are_reported() {
    let (s, issues) = load(
        "CREATE TABLE t (a int, b int);
         ALTER TABLE t ADD COLUMN IF NOT EXISTS z int;
         ALTER TABLE t DROP COLUMN IF EXISTS b;
         ALTER TABLE t ALTER COLUMN a TYPE text COLLATE \"C\";
         ALTER TABLE t ADD COLUMN x int, ADD COLUMN y int;
         ALTER TABLE t OWNER TO CURRENT_USER;
         ALTER TABLE t ADD CHECK (a > 0);
         ALTER TABLE t ADD CONSTRAINT c CHECK (a > 0) NOT VALID;
         ALTER TABLE t ADD FOREIGN KEY (a) REFERENCES t (b);
         ALTER TABLE t ENABLE ROW LEVEL SECURITY;
         ALTER TABLE t ADD COLUMN a int;
         ALTER TABLE t DROP COLUMN nope;
         ALTER TABLE t ALTER COLUMN nope SET NOT NULL;
         ALTER TABLE t ALTER COLUMN nope DROP DEFAULT;
         ALTER TABLE t ALTER COLUMN nope TYPE int;
         ALTER INDEX i RENAME TO j;",
    );
    let t = table(&s, "public", "t");
    assert_eq!(t.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["a", "b", "x", "y"]);
    assert_eq!((t.constraints[0].name.as_str(), t.foreign_keys[0].name.as_str()), ("t_a_check", "t_a_fkey"));
    assert_eq!((t.constraints[1].name.as_str(), &t.constraints[1].native_options), ("c", &vec!["NOT VALID".to_string()]));
    assert_eq!(s.opaque.len(), 11, "{:?}", s.opaque);
    assert_eq!(issues.iter().filter(|i| i.code == "missing-reference").count(), 5, "{issues:?}");
}

#[test]
fn unsupported_tables_are_kept_as_text() {
    for sql in [
        "CREATE TEMP TABLE t (a int)",
        "CREATE TABLE t (a int) INHERITS (p)",
        "CREATE TABLE t OF some_type",
        "CREATE TABLE t (a int) WITH (fillfactor = 70)",
        "CREATE TABLE t (a int) TABLESPACE x",
        "CREATE TABLE t (LIKE p)",
        "CREATE TABLE t (a text COMPRESSION lz4)",
        "CREATE TABLE t (a text STORAGE EXTERNAL)",
        "CREATE TABLE t (a int GENERATED ALWAYS AS IDENTITY (START WITH 10))",
        "CREATE TABLE t (a int, EXCLUDE USING gist (a WITH =))",
        "CREATE TABLE t (a int CHECK (a > 0) NO INHERIT)",
        "CREATE TABLE t (a int, UNIQUE (a) DEFERRABLE)",
        "CREATE TABLE t (a int, UNIQUE (a) INCLUDE (a))",
        "CREATE TABLE t (a int, r daterange, PRIMARY KEY (a, r WITHOUT OVERLAPS))",
        "CREATE TABLE t (a int, r daterange, UNIQUE (a, r WITHOUT OVERLAPS))",
        "CREATE TABLE t (a int, b int, FOREIGN KEY (a, b) REFERENCES p ON DELETE SET NULL (a))",
        "CREATE TABLE t (a int NOT ENFORCED CHECK (a > 0))",
        "CREATE TABLE t (a int REFERENCES p NOT ENFORCED)",
    ] {
        let (s, issues) = load(sql);
        assert!(s.tables.is_empty(), "{sql} should stay text");
        assert_eq!(s.opaque.len(), 1, "{sql}");
        assert!(issues.iter().any(|i| i.code == "opaque-statement"), "{sql}");
    }
}

#[test]
fn column_constraints_and_options_are_modelled() {
    let (s, issues) = load(
        "CREATE TABLE p (id int PRIMARY KEY);
         CREATE TABLE t (
           a int NULL REFERENCES p DEFERRABLE INITIALLY DEFERRED,
           b int REFERENCES p (id) MATCH FULL ON UPDATE SET DEFAULT ON DELETE RESTRICT,
           c int GENERATED ALWAYS AS IDENTITY,
           d int GENERATED ALWAYS AS (c * 2) VIRTUAL,
           e text UNIQUE
         );
         COMMENT ON TABLE t IS 'x';
         COMMENT ON TABLE t IS NULL;
         COMMENT ON COLUMN public.t.a IS 'col';
         COMMENT ON FUNCTION f() IS 'fn';
         COMMENT ON COLUMN t.nope IS 'x';",
    );
    let t = table(&s, "public", "t");
    let a = &t.foreign_keys[0];
    assert!(a.deferrable && a.initially_deferred && a.ref_columns.is_empty());
    let b = &t.foreign_keys[1];
    assert!(b.match_full && b.on_update == FkAction::SetDefault && b.on_delete == FkAction::Restrict);
    assert_eq!(t.columns[2].identity, Some(Identity::Always));
    assert!(!t.columns[3].generated.as_ref().unwrap().stored);
    assert!(t.comment.is_none(), "COMMENT IS NULL removes it");
    assert_eq!(t.columns[0].comment.as_deref(), Some("col"));
    assert!(issues.iter().any(|i| i.code == "missing-reference"), "comment on a missing column");
    let text = write_table(t);
    assert!(text.contains("MATCH FULL ON DELETE RESTRICT ON UPDATE SET DEFAULT") && text.contains("DEFERRABLE INITIALLY DEFERRED") && text.contains("VIRTUAL"), "{text}");
}

#[test]
fn opaque_kinds_and_names() {
    let (s, _) = load(
        "CREATE EXTENSION hstore;
         CREATE TYPE mood AS ENUM ('a');
         CREATE TYPE pair AS (a int, b int);
         CREATE DOMAIN app.posint AS int CHECK (VALUE > 0);
         CREATE FUNCTION app.f() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$;
         CREATE AGGREGATE agg (int) (sfunc = int4pl, stype = int);
         CREATE MATERIALIZED VIEW mv AS SELECT 1;
         GRANT SELECT ON ALL TABLES IN SCHEMA public TO x;
         COMMENT ON SCHEMA public IS 'p';
         DO $$ BEGIN END $$;
         CREATE FUNCTION a.b.c() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$;",
    );
    let got: Vec<(String, Option<String>)> = s.opaque.iter().map(|o| (o.kind.clone(), o.name.as_ref().map(|q| q.to_string()))).collect();
    let want = [
        ("extension", Some(".hstore")),
        ("type", Some("public.mood")),
        ("type", Some("public.pair")),
        ("type", Some("app.posint")),
        ("function", Some("app.f")),
        ("function", Some("public.agg")),
        ("view", Some("public.mv")),
        ("grant", None),
        ("schema", Some("public.public")),
        ("other", None),
        ("function", None),
    ];
    assert_eq!(got, want.iter().map(|(k, n)| (k.to_string(), n.map(String::from))).collect::<Vec<_>>());
}

#[test]
fn indexes_on_expressions_tablespaces_and_clashes() {
    let (s, issues) = load(
        "CREATE TABLE t (a int, b text);
         CREATE INDEX ON t ((a + 1));
         CREATE INDEX ix ON t (a) TABLESPACE x;
         CREATE INDEX ix2 ON t (b);
         CREATE INDEX ix2 ON t (a);",
    );
    let t = table(&s, "public", "t");
    assert_eq!(t.indexes[0].name, "t_expr_idx");
    let (u, _) = load("CREATE TABLE u (a int UNIQUE, UNIQUE (a));");
    let names: Vec<_> = u.tables.values().next().unwrap().constraints.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["u_a_key", "u_a_key1"]);
    assert!(t.indexes[0].columns.is_empty());
    assert_eq!(t.indexes.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["t_expr_idx", "ix", "ix2"], "the explicit duplicate is refused");
    assert_eq!(t.indexes[1].definition, "CREATE INDEX ix ON public.t (a) TABLESPACE x");
    assert_eq!(s.opaque.iter().map(|o| o.sql.as_str()).collect::<Vec<_>>(), ["CREATE INDEX ix2 ON t (a)"]);
    assert!(issues.iter().any(|i| i.code == "duplicate-name"));
}

#[test]
fn annotations_without_a_following_statement_are_kept_on_the_last_one() {
    let (s, issues) = load("CREATE TABLE t (a int);\n-- @flag red\n");
    assert_eq!(table(&s, "public", "t").annotations[0].raw, "@flag red");
    assert!(issues.iter().any(|i| i.code == "bad-annotation"));
}

#[test]
fn duplicate_tables_keep_the_second_as_text() {
    let (s, issues) = load("CREATE TABLE t (a int); CREATE TABLE t (b int);");
    assert_eq!(table(&s, "public", "t").columns[0].name, "a");
    assert_eq!(s.opaque[0].kind, "table");
    assert!(issues.iter().any(|i| i.code == "duplicate-name"));
}

#[test]
fn long_implicit_names_are_truncated_safely() {
    let long = "è".repeat(40); // 80 bytes, multibyte
    let (s, _) = load(&format!("CREATE TABLE \"{long}\" (\"{long}\" int UNIQUE, CHECK (\"{long}\" > 0));"));
    let t = s.tables.values().next().unwrap();
    for c in &t.constraints {
        assert!(c.name.len() <= 63 && c.name.is_char_boundary(c.name.len()), "{}", c.name);
    }
}

#[test]
fn each_unmodeled_option_of_a_table_alone_keeps_the_statement_verbatim() {
    for sql in [
        "CREATE TABLE t (a int, b int, FOREIGN KEY (a, b) REFERENCES u (a, b) ON DELETE SET NULL (b));",
        "CREATE TABLE t (a int, FOREIGN KEY (a) REFERENCES u (a) NOT ENFORCED);",
        "CREATE TABLE t (a int, PRIMARY KEY (a) DEFERRABLE);",
        "CREATE TABLE t (a int) WITH (fillfactor = 50);",
        "CREATE TABLE t (a int) TABLESPACE x;",
        "CREATE TABLE t (a int) USING heap;",
        "CREATE TABLE t (a int, p tstzrange, FOREIGN KEY (a, PERIOD p) REFERENCES u (a, PERIOD p));",
    ] {
        let (stmts, _) = open_schema_core::sql::parse_file(sql).unwrap();
        let (schema, _) = open_schema_core::sql::assemble(vec![("f.sql".into(), stmts)]);
        assert!(schema.tables.is_empty() && schema.opaque.len() == 1, "{sql}: {schema:?}");
    }
    for (sql, end) in [("CREATE INDEX i ON t (a) TABLESPACE x;", "TABLESPACE x"), ("CREATE INDEX i ON t (a) WITH (fillfactor = 50);", "WITH (fillfactor=50)")] {
        let (stmts, _) = open_schema_core::sql::parse_file(&format!("CREATE TABLE t (a int);\n{sql}")).unwrap();
        let (schema, _) = open_schema_core::sql::assemble(vec![("f.sql".into(), stmts)]);
        let indexes = &schema.tables.values().next().unwrap().indexes;
        assert_eq!((indexes.len(), schema.opaque.len()), (1, 0), "{sql}");
        assert!(indexes[0].definition.ends_with(end), "{indexes:?}");
    }
}

#[test]
fn a_column_comment_needs_a_table_name() {
    let (stmts, issues) = open_schema_core::sql::parse_file("COMMENT ON COLUMN c IS 'x';").unwrap();
    assert!(issues.iter().all(|i| i.message.contains("not modelled")), "{issues:?}");
    let (schema, issues) = open_schema_core::sql::assemble(vec![("f.sql".into(), stmts)]);
    assert_eq!(schema.opaque.len(), 1);
    assert!(issues.iter().all(|i| !i.message.contains("table name")), "{issues:?}");
}

#[test]
fn warnings_point_at_their_line() {
    let (_, issues) = open_schema_core::sql::parse_file("\n\n-- @Bad\nCREATE TABLE t (a int);").unwrap();
    assert_eq!(issues.iter().map(|i| i.line).collect::<Vec<_>>(), [Some(3)]);
}

#[test]
fn small_naming_and_typing_rules() {
    let types = |sql: &str| load(sql).0.tables.values().next().unwrap().columns.iter().map(|c| c.data_type.clone()).collect::<Vec<_>>();
    assert_eq!(types("CREATE TABLE t (a bpchar(3), b bpchar);"), ["char(3)", "bpchar"]);
    // A CHECK is named after a column only when it uses exactly one, also when it is written next to a column.
    let (s, _) = load("CREATE TABLE t (a int, b int CHECK (a < b));");
    assert_eq!(s.tables.values().next().unwrap().constraints[0].name, "t_check");
    let (s, _) = load("CREATE TABLE t (a int, b int, CHECK (b > 0 AND b < 9));");
    assert_eq!(s.tables.values().next().unwrap().constraints[0].name, "t_b_check");
    // Implicit names are cut to 63 bytes, and one of exactly 63 is kept whole.
    let col = "c".repeat(56); // tt_ + 56 + _key = 63 bytes
    let (s, _) = load(&format!("CREATE TABLE tt ({col} int UNIQUE);"));
    let name = &s.tables.values().next().unwrap().constraints[0].name;
    assert_eq!((name.len(), name.as_str()), (63, format!("tt_{col}_key").as_str()));
    let (s, _) = load(&format!("CREATE TABLE ttt ({col} int UNIQUE);"));
    assert_eq!(s.tables.values().next().unwrap().constraints[0].name.len(), 63);
    // Only aggregates count as functions among DefineStmt objects.
    let (s, _) = load("CREATE OPERATOR === (LEFTARG = int, RIGHTARG = int, FUNCTION = int4eq);");
    assert_ne!(s.opaque[0].kind, "function");
}

#[test]
fn dollar_signs_need_no_quotes() {
    assert_eq!(open_schema_core::sql::pg::quote_ident("a$b"), "a$b");
    assert_eq!(open_schema_core::sql::pg::quote_ident("a-b"), "\"a-b\"");
    assert_eq!(open_schema_core::sql::pg::quote_ident("_a"), "_a");
}

/// The names PostgreSQL gives, also when one is taken; a command that the model does not have leaves the others alone.
#[test]
fn an_alter_table_adds_constraints_without_a_name() {
    let (s, _) = load(
        "CREATE TABLE t (a int, b int CHECK (b > 0), c int);
         -- @note both
         ALTER TABLE t ADD PRIMARY KEY (a), ADD CHECK (b > 1), ADD CONSTRAINT z UNIQUE (b), REPLICA IDENTITY FULL, ALTER c SET DEFAULT 3;
         ALTER TABLE t ADD CHECK (b < 9), ADD CHECK (a > b);
         ALTER TABLE t ADD UNIQUE (a, b);
         ALTER TABLE t ADD FOREIGN KEY (b) REFERENCES t, ADD FOREIGN KEY (b) REFERENCES t (a);
         ALTER TABLE t ALTER a ADD GENERATED BY DEFAULT AS IDENTITY (SEQUENCE NAME public.t_a_seq START WITH 1 INCREMENT BY 1 NO MINVALUE NO MAXVALUE CACHE 1);
         ALTER TABLE t ALTER c ADD GENERATED ALWAYS AS IDENTITY (SEQUENCE NAME other);
         ALTER TABLE t ALTER c ADD GENERATED ALWAYS AS IDENTITY (START 5);
         ALTER TABLE t REPLICA IDENTITY FULL, ENABLE ROW LEVEL SECURITY;",
    );
    let t = table(&s, "public", "t");
    let names: Vec<&str> = t.constraints.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["t_b_check", "t_pkey", "t_b_check1", "z", "t_b_check2", "t_check", "t_a_b_key"]);
    assert_eq!(t.foreign_keys.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["t_b_fkey", "t_b_fkey1"]);
    assert_eq!((t.columns[2].default.as_deref(), t.columns[0].identity, t.columns[2].identity), (Some("3"), Some(Identity::ByDefault), None));
    assert_eq!(t.constraints[1].annotations[0].raw, "@note both");
    let left: Vec<&str> = s.opaque.iter().map(|o| o.sql.as_str()).collect();
    assert_eq!(left.len(), 4, "{left:?}");
    assert_eq!((left[0], left[3]), ("ALTER TABLE t REPLICA IDENTITY FULL", "ALTER TABLE t REPLICA IDENTITY FULL, ENABLE ROW LEVEL SECURITY"));
    assert!(s.opaque.iter().all(|o| o.name.is_none() && o.kind == "other"));
}

/// `NOT VALID` exists only in `ALTER TABLE`: in `CREATE TABLE` PostgreSQL makes the check valid.
#[test]
fn what_is_not_valid_is_written_after_the_table() {
    let (s, _) = load(
        "CREATE TABLE t (a int, b int NOT NULL, c int, CONSTRAINT v CHECK (a > 0) NOT VALID);
         -- @note later
         ALTER TABLE t ADD CHECK (a < 9) NOT VALID;
         ALTER TABLE t ADD CONSTRAINT n NOT NULL a NOT VALID;
         ALTER TABLE t ADD CONSTRAINT m NOT NULL c;",
    );
    let t = table(&s, "public", "t");
    let text = "CREATE TABLE public.t (\n  a integer,\n  b integer NOT NULL,\n  c integer CONSTRAINT m NOT NULL,\n  CONSTRAINT v CHECK (a > 0)\n);\n\nALTER TABLE public.t ADD CONSTRAINT n NOT NULL a NOT VALID;\n\n-- @note later\nALTER TABLE public.t ADD CONSTRAINT t_a_check CHECK (a < 9) NOT VALID;\n";
    assert_eq!(open_schema_core::sql::write_table(t), text);
    assert_eq!(table(&load(text).0, "public", "t"), t);
    let script = open_schema_core::ddl::full_script(&s).unwrap();
    assert_eq!(script.iter().filter(|x| x.starts_with("ALTER TABLE") && x.ends_with("NOT VALID;")).count(), 2, "{script:?}");
    // Said again, it is valid.
    let (s, _) = load("CREATE TABLE t (a int); ALTER TABLE t ADD NOT NULL a NOT VALID; ALTER TABLE t ALTER a SET NOT NULL;");
    let a = &table(&s, "public", "t").columns[0];
    assert!(a.not_null && a.native_options.is_empty());
}

/// `USING INDEX` makes a key of the index; one with more than columns stays text.
#[test]
fn a_key_takes_the_place_of_its_index() {
    let read = |sql: &str| assemble(vec![("a.sql".into(), parse_file(sql).unwrap().0)]).0;
    let t = "CREATE TABLE t (a int, b int);\n";
    let s = read(&format!("{t}ALTER TABLE t ADD CONSTRAINT k UNIQUE USING INDEX i;\nCREATE UNIQUE INDEX i ON t (b, a);\nCREATE UNIQUE INDEX j ON t (a);\nALTER TABLE t ADD PRIMARY KEY USING INDEX j;"));
    assert_eq!(s.opaque.len(), 0, "{:?}", s.opaque);
    let table = s.tables.values().next().unwrap();
    assert!(table.indexes.is_empty());
    assert_eq!(write_table(table), "CREATE TABLE public.t (\n  a integer,\n  b integer,\n  CONSTRAINT k UNIQUE (b, a),\n  CONSTRAINT j PRIMARY KEY (a)\n);\n");
    for (index, key) in [("(a) INCLUDE (b)", ""), ("(a) WITH (fillfactor = 50)", ""), ("(a)", " DEFERRABLE"), ("((a + 1))", "")] {
        let s = read(&format!("{t}CREATE UNIQUE INDEX i ON t {index};\nALTER TABLE t ADD UNIQUE USING INDEX i{key};"));
        assert_eq!((s.opaque.len(), s.tables.values().next().unwrap().indexes.len()), (1, 1), "{index}");
    }
    // No such index.
    assert_eq!(read(&format!("{t}ALTER TABLE t ADD UNIQUE USING INDEX i;")).opaque.len(), 1);
}

#[test]
fn storage_goes_after_the_table_where_the_version_is_not_known() {
    let s = assemble(vec![("a.sql".into(), parse_file("CREATE TABLE t (a text STORAGE EXTERNAL, b text STORAGE DEFAULT) WITH (fillfactor = 50);").unwrap().0)]).0;
    let script = open_schema_core::ddl::full_script(&s).unwrap().join("\n");
    assert!(script.contains("ALTER TABLE public.t ALTER COLUMN a SET STORAGE EXTERNAL;") && script.matches("STORAGE").count() == 1, "{script}");
    let plan = |v: Option<&str>| s.dialect.script_language().unwrap().migrate(&Schema::default(), &s, &Default::default(), &Default::default(), v, &|r| r.to_string()).steps;
    let created = |v: Option<&str>| plan(v).into_iter().find(|s| s.sql.starts_with("CREATE TABLE")).unwrap().sql;
    assert!(created(Some("18.1")).contains("STORAGE EXTERNAL") && !created(Some("15.4")).contains("STORAGE") && !created(None).contains("STORAGE"));
}

/// Comments, owners and indexes are about the relation, not about what else has its name.
#[test]
fn statements_attach_to_the_relation_with_that_name() {
    let (s, issues) = load(
        "CREATE VIEW x.y AS SELECT 1 AS a; COMMENT ON COLUMN x.y.a IS 'c'; ALTER TABLE x.y OWNER TO o; CREATE FUNCTION x.y() RETURNS int LANGUAGE sql AS 'select 1';
        CREATE TRIGGER t INSTEAD OF INSERT ON x.y FOR EACH ROW EXECUTE FUNCTION x.f();
        CREATE TABLE x.p (id int) PARTITION BY RANGE (id); CREATE INDEX i ON x.p (id); CREATE FUNCTION x.p() RETURNS int LANGUAGE sql AS 'select 1';
        CREATE TYPE x.e AS (a int); COMMENT ON COLUMN x.e.a IS 'c'; CREATE FUNCTION x.e() RETURNS int LANGUAGE sql AS 'select 1';",
    );
    assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
    let of = |kind: &str| s.opaque.iter().filter(|o| o.kind == kind).count();
    assert_eq!((of("view"), of("trigger"), of("function"), of("table"), of("table-part"), of("type")), (3, 1, 3, 1, 1, 2));
}
