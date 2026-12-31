//! Lint rules and usages (SPEC §3.3).
use open_schema_core::lint::{lint, usages};
use open_schema_core::model::*;
use open_schema_core::project::{Config, Diagram};
use open_schema_core::sql::{assemble, parse_file};
use std::collections::BTreeMap;

fn schema(sql: &str) -> Schema {
    let (stmts, _) = parse_file(sql).unwrap();
    assemble(vec![("t.sql".into(), stmts)]).0
}

fn codes(sql: &str, config: &Config) -> Vec<(String, String)> {
    lint(&schema(sql), config).into_iter().map(|i| (i.code, i.object.unwrap_or_default())).collect()
}

fn has(found: &[(String, String)], code: &str, object: &str) -> bool {
    found.iter().any(|(c, o)| c == code && o == object)
}

const OK: &str = "CREATE TABLE public.a (id bigint PRIMARY KEY);\nCOMMENT ON TABLE public.a IS 'x';\n";

#[test]
fn a_clean_table_has_no_issue() {
    assert!(codes(OK, &Config::new("t")).is_empty());
}

#[test]
fn each_rule() {
    let cfg = Config::new("t");
    let sql = format!(
        "{OK}
CREATE DOMAIN public.\"Name\" AS varchar(50);
CREATE TYPE store.kind AS ENUM ('x');
CREATE TABLE public.b (
  id integer PRIMARY KEY, a_id smallint, missing bigint, n \"Name\", k store.kind, j jsonb, c citext, d datetime, w widget, s varchar(5),
  CONSTRAINT b_a FOREIGN KEY (a_id) REFERENCES public.a (id),
  CONSTRAINT b_s FOREIGN KEY (s) REFERENCES public.a (id),
  CONSTRAINT b_ghost FOREIGN KEY (missing) REFERENCES public.ghost (id),
  CONSTRAINT b_col FOREIGN KEY (id) REFERENCES public.a (nope)
);
COMMENT ON TABLE public.b IS 'x';
CREATE INDEX b_s_idx ON public.b (s);
CREATE INDEX b_s_n_idx ON public.b (s, n);
CREATE INDEX b_id_idx ON public.b (id);
CREATE TABLE public.\"user\" (id int);
CREATE INDEX a ON public.\"user\" (id);"
    );
    let f = codes(&sql, &cfg);
    for (code, object) in [
        ("unknown-type", "public.b.d"),
        ("unknown-type", "public.b.w"),
        ("unknown-type", "public.b.c"),
        ("fk-type-mismatch", "public.b.s"),
        ("missing-reference", "public.b.b_ghost"),
        ("missing-reference", "public.b.b_col"),
        ("fk-without-index", "public.b.b_ghost"),
        ("redundant-index", "public.b.b_s_idx"),
        ("redundant-index", "public.b.b_id_idx"),
        ("no-primary-key", "public.user"),
        ("no-comment", "public.user"),
        ("reserved-word", "public.user"),
        ("duplicate-name", "public.a"),
    ] {
        assert!(has(&f, code, object), "{code} {object}: {f:#?}");
    }
    for (code, object) in [("unknown-type", "public.b.n"), ("unknown-type", "public.b.k"), ("unknown-type", "public.b.j"), ("fk-type-mismatch", "public.b.a_id")] {
        assert!(!has(&f, code, object), "unexpected {code} {object}");
    }
    // Suggested fix for a type from another database.
    let i = lint(&schema(&sql), &cfg).into_iter().find(|i| i.object.as_deref() == Some("public.b.d")).unwrap();
    assert_eq!((i.severity, i.fix.as_deref()), (Severity::Error, Some("timestamptz")));
    assert_eq!(i.file.as_deref(), Some("t.sql"));
}

#[test]
fn extension_types_need_their_extension_and_long_names_are_reported() {
    let cfg = Config::new("t");
    let f = codes(&format!("CREATE EXTENSION citext;\n{OK}CREATE TABLE public.c (id int PRIMARY KEY, e citext);\nCOMMENT ON TABLE public.c IS 'x';"), &cfg);
    assert!(f.is_empty(), "{f:?}");
    // Postgres truncates long names when reading, so only a model built by hand can hold them.
    let mut s = schema(OK);
    let t = s.tables.get_mut(&QName::new("public", "a")).unwrap();
    t.columns[0].name = "x".repeat(64);
    t.indexes.push(Index { name: "i".repeat(64), unique: false, columns: vec![], definition: String::new(), comment: None, annotations: vec![] });
    let issues = lint(&s, &cfg);
    assert_eq!(issues.iter().filter(|i| i.code == "name-too-long").count(), 2, "{issues:#?}");
}

#[test]
fn configuration_and_lint_ignore() {
    let sql = "CREATE TABLE public.\"Bad\" (id int);\n-- @lint-ignore no-comment documented elsewhere\nCREATE TABLE public.d (\n  -- @lint-ignore unknown-type legacy\n  x datetime,\n  y datetime\n);";
    let cfg = Config::parse("name: t\nlint:\n  no-primary-key: off\n  naming: warning\n  no-comment: { level: error }\n  unknown: off\n  fk-without-index: false\n  reserved-word: loud\n").unwrap();
    let issues = lint(&schema(sql), &cfg);
    let f: Vec<(String, String)> = issues.iter().map(|i| (i.code.clone(), i.object.clone().unwrap_or_default())).collect();
    assert!(!f.iter().any(|(c, _)| c == "no-primary-key"), "{f:?}");
    assert!(has(&f, "naming", "public.Bad"), "{f:?}");
    assert!(issues.iter().any(|i| i.code == "no-comment" && i.severity == Severity::Error && i.object.as_deref() == Some("public.Bad")), "{f:?}");
    assert!(!has(&f, "no-comment", "public.d"), "{f:?}");
    assert!(!has(&f, "unknown-type", "public.d.x") && has(&f, "unknown-type", "public.d.y"), "{f:?}");
}

#[test]
fn partitions_take_their_parents_key() {
    let sql = "CREATE TABLE public.p (id int, at date) PARTITION BY RANGE (at);\nCREATE TABLE public.p1 (id int, at date);\nALTER TABLE ONLY public.p ATTACH PARTITION public.p1 FOR VALUES FROM ('2020-01-01') TO ('2021-01-01');";
    let f = codes(sql, &Config::new("t"));
    assert!(!has(&f, "no-primary-key", "public.p1") && !has(&f, "no-comment", "public.p1"), "{f:?}");
}

#[test]
fn views_left_on_an_old_name_are_stale() {
    let sql = "-- @prior clients\nCREATE TABLE public.customers (id int PRIMARY KEY);\nCOMMENT ON TABLE public.customers IS 'x';\nCREATE VIEW public.v AS SELECT id FROM public.clients;\nCREATE VIEW public.w AS SELECT id FROM public.customers;";
    let issues = lint(&schema(sql), &Config::new("t"));
    let stale: Vec<_> = issues.iter().filter(|i| i.code == "stale-reference").collect();
    assert_eq!(stale.len(), 1, "{issues:#?}");
    assert_eq!((stale[0].object.as_deref(), stale[0].fix.as_deref()), (Some("public.v"), Some("public.customers")));
}

#[test]
fn usages_of_tables_and_columns() {
    let s = schema(
        "CREATE TABLE public.a (id int PRIMARY KEY, code text, CHECK (code <> ''));
         CREATE INDEX a_code ON public.a (lower(code));
         CREATE TABLE public.b (id int, a_id int REFERENCES public.a (id));
         CREATE VIEW public.v AS SELECT code FROM public.a;
         CREATE FUNCTION public.f() RETURNS int LANGUAGE sql AS $$ SELECT count(*) FROM a $$;
         CREATE TRIGGER t BEFORE UPDATE ON public.a FOR EACH ROW EXECUTE FUNCTION public.g();",
    );
    let mut d = Diagram::new("D");
    d.entities.push(open_schema_core::project::diagram::Entity { ai: None, table: "public.a".into(), x: 0, y: 0, color: None, columns: None });
    let diagrams = BTreeMap::from([("diagrams/d.yaml".to_string(), d)]);
    let a = QName::new("public", "a");
    let kinds = |u: Vec<open_schema_core::lint::Usage>| u.into_iter().map(|u| (u.kind, u.object, u.exact)).collect::<Vec<_>>();
    let all = kinds(usages(&s, &diagrams, &a, None));
    for want in [
        ("fk-in".to_string(), "public.b".to_string(), true),
        ("index".into(), "public.a".into(), true),
        ("check".into(), "public.a".into(), true),
        ("view".into(), "public.v".into(), true),
        ("function".into(), "public.f".into(), false),
        ("trigger".into(), "public.a".into(), true),
        ("diagram".into(), "diagrams/d.yaml".into(), true),
    ] {
        assert!(all.contains(&want), "{want:?} in {all:#?}");
    }
    let code = kinds(usages(&s, &diagrams, &a, Some("code")));
    assert!(code.contains(&("view".into(), "public.v".into(), false)), "{code:#?}");
    assert!(code.contains(&("index".into(), "public.a".into(), true)), "{code:#?}");
    assert!(!code.iter().any(|(k, _, _)| k == "fk-in"), "{code:#?}");
    let b = kinds(usages(&s, &diagrams, &QName::new("public", "b"), Some("a_id")));
    assert_eq!(b, [("fk-out".to_string(), "public.a".to_string(), true)]);
    assert!(usages(&s, &diagrams, &QName::new("public", "nope"), None).is_empty());
}

#[test]
fn review_findings_in_lint() {
    let cfg = Config::new("t");
    // Valid Postgres types are known.
    let types = "CREATE EXTENSION citext;\nCREATE EXTENSION isn;\nCREATE TYPE public.span AS RANGE (subtype = int4);\nCREATE VIEW public.vv AS SELECT 1 AS x;\n\
        CREATE TABLE public.b (id int PRIMARY KEY);\nCOMMENT ON TABLE public.b IS 'x';\n\
        CREATE TABLE public.t (id int PRIMARY KEY, a interval day to second, b interval year, c integer[3], d xid, e tid, f regoper, g refcursor, \
        h public.citext, i public.span, j public.b, k public.vv, l isbn13);\nCOMMENT ON TABLE public.t IS 'x';";
    let issues = lint(&schema(types), &cfg);
    let unknown: Vec<_> = issues.iter().filter(|i| i.code == "unknown-type").collect();
    // isbn13 comes from an extension this list does not know: only a warning, saying where it may come from.
    assert_eq!(unknown.len(), 1, "{unknown:#?}");
    assert_eq!((unknown[0].object.as_deref(), unknown[0].severity), (Some("public.t.l"), Severity::Warning));
    assert!(unknown[0].message.contains("isn"));

    // FKs through domains and enums are fine; different domains are not.
    let fks = "CREATE DOMAIN public.code AS varchar(10);\nCREATE DOMAIN public.num AS integer;\nCREATE TYPE public.k AS ENUM ('a');\n\
        CREATE TABLE public.p (id varchar(10) PRIMARY KEY, kind public.k UNIQUE, n integer UNIQUE);\nCOMMENT ON TABLE public.p IS 'x';\n\
        CREATE TABLE public.c (id int PRIMARY KEY, a public.code REFERENCES public.p (id), b k REFERENCES public.p (kind), x public.num REFERENCES public.p (n), y public.code REFERENCES public.p (n));\nCOMMENT ON TABLE public.c IS 'x';";
    let f: Vec<(String, String)> = lint(&schema(fks), &cfg).into_iter().filter(|i| i.code == "fk-type-mismatch").map(|i| (i.code, i.object.unwrap())).collect();
    assert_eq!(f, [("fk-type-mismatch".to_string(), "public.c.y".to_string())]);

    // An index with an operator class is not redundant.
    let ix = "CREATE TABLE public.r (id int PRIMARY KEY, x text, y text);\nCOMMENT ON TABLE public.r IS 'x';\nCREATE INDEX r_x_pattern ON public.r (x text_pattern_ops);\nCREATE INDEX r_x_y ON public.r (x, y);\nCREATE INDEX r_x ON public.r (x);";
    let f: Vec<String> = lint(&schema(ix), &cfg).into_iter().filter(|i| i.code == "redundant-index").map(|i| i.object.unwrap()).collect();
    assert_eq!(f, ["public.r.r_x"]);

    // Name rules on a column belong to that column.
    let names = "CREATE TABLE public.n (id int PRIMARY KEY,\n  -- @lint-ignore reserved-word\n  \"order\" int,\n  \"select\" int);\nCOMMENT ON TABLE public.n IS 'x';";
    let f: Vec<String> = lint(&schema(names), &cfg).into_iter().filter(|i| i.code == "reserved-word").map(|i| i.object.unwrap()).collect();
    assert_eq!(f, ["public.n.select"]);
}

#[test]
fn lint_of_a_large_project_is_cached_between_edits() {
    let mut sql = String::new();
    for i in 0..300 {
        sql.push_str(&format!("CREATE TABLE public.t{i} (id int PRIMARY KEY);\nCOMMENT ON TABLE public.t{i} IS 'x';\nCREATE VIEW public.v{i} AS SELECT id FROM public.t{i};\n"));
    }
    let s = schema(&sql);
    let cfg = Config::new("t");
    lint(&s, &cfg);
    let t0 = std::time::Instant::now();
    for _ in 0..5 {
        lint(&s, &cfg);
    }
    let per = t0.elapsed() / 5;
    assert!(per < std::time::Duration::from_millis(150), "lint took {per:?} per call once cached");
}

#[test]
fn lint_boundaries_from_mutation_testing() {
    let on = |extra: &str| Config::parse(&format!("name: t\nlint:\n  naming: info\n  no-comment: info\n{extra}")).unwrap();
    let f = |sql: &str, cfg: &Config| lint(&schema(sql), cfg).into_iter().map(|i| (i.code, i.object.unwrap_or_default(), i.severity)).collect::<Vec<_>>();
    // A level of "info" is honoured; snake_case accepts digits and underscores, not capitals, hyphens or a leading digit.
    let r = f("CREATE TABLE public.ok_1 (id int PRIMARY KEY, \"Bad\" int, \"1x\" int, \"a-b\" int, fine_2 int);\nCOMMENT ON TABLE public.ok_1 IS 'x';", &on(""));
    let naming: Vec<&str> = r.iter().filter(|(c, _, _)| c == "naming").map(|(_, o, _)| o.as_str()).collect();
    assert_eq!(naming, ["public.ok_1.1x", "public.ok_1.Bad", "public.ok_1.a-b"]);
    assert!(r.iter().filter(|(c, _, _)| c == "naming").all(|(_, _, s)| *s == Severity::Info));
    // Capitals need quotes but are not a reserved word; a plain name is fine.
    let r = f("CREATE TABLE public.r (id int PRIMARY KEY, \"Order\" int, my_col int, \"select\" int);\nCOMMENT ON TABLE public.r IS 'x';", &Config::new("t"));
    assert_eq!(r.iter().filter(|(c, _, _)| c == "reserved-word").map(|(_, o, _)| o.as_str()).collect::<Vec<_>>(), ["public.r.select"]);
    // Suggestions match the whole spelling too.
    let r = lint(&schema("CREATE TABLE public.s (id int PRIMARY KEY, a datetime(3), b year);\nCOMMENT ON TABLE public.s IS 'x';"), &Config::new("t"));
    let fixes: Vec<_> = r.iter().filter(|i| i.code == "unknown-type").map(|i| i.fix.clone()).collect();
    assert_eq!(fixes, [Some("timestamptz".to_string()), Some("smallint".to_string())]);
}

#[test]
fn quoted_and_qualified_type_names() {
    let sql = "CREATE DOMAIN public.\"a\"\"b\" AS int;\nCREATE DOMAIN \"s.x\".\"T\" AS int;\nCREATE SCHEMA \"s.x\";\nCREATE TABLE public.q (id int PRIMARY KEY, a \"a\"\"b\", b \"s.x\".\"T\", c \"s.x\".t);\nCOMMENT ON TABLE public.q IS 'x';";
    let r: Vec<String> = lint(&schema(sql), &Config::new("t")).into_iter().filter(|i| i.code == "unknown-type").map(|i| i.object.unwrap()).collect();
    assert_eq!(r, ["public.q.c"]);
}

#[test]
fn foreign_keys_and_indexes_boundaries() {
    let cfg = Config::new("t");
    let sql = "CREATE TABLE public.p (id int, id2 int, x int, CONSTRAINT p_pk PRIMARY KEY (id, id2));\nCOMMENT ON TABLE public.p IS 'x';\n\
        CREATE TABLE public.part (id int PRIMARY KEY) PARTITION BY RANGE (id);\n\
        CREATE TABLE public.c (id int PRIMARY KEY, a int, b int, z int,\n\
          CONSTRAINT c_ab FOREIGN KEY (a, b) REFERENCES public.p (id, id2),\n\
          CONSTRAINT c_ghost_col FOREIGN KEY (nope) REFERENCES public.p (id),\n\
          CONSTRAINT c_part FOREIGN KEY (z) REFERENCES public.part (id));\nCOMMENT ON TABLE public.c IS 'x';\n\
        CREATE INDEX c_ab_idx ON public.c (a, b, z);\n\
        CREATE UNIQUE INDEX c_a_u ON public.c (a);\nCREATE INDEX c_a_w ON public.c (a) WHERE a > 0;\nCREATE INDEX c_z ON public.c (z);\nCREATE INDEX c_z2 ON public.c (z);";
    let r: Vec<(String, String)> = lint(&schema(sql), &cfg).into_iter().map(|i| (i.code, i.object.unwrap())).collect();
    let has = |c: &str, o: &str| r.iter().any(|(a, b)| a == c && b == o);
    assert!(has("missing-reference", "public.c.c_ghost_col"), "{r:#?}");
    assert!(!has("missing-reference", "public.c.c_part"), "an FK to a table kept as text is fine");
    assert!(!has("fk-without-index", "public.c.c_ab"), "a longer index starting with the FK columns serves it");
    assert!(!has("redundant-index", "public.c.c_a_u") && !has("redundant-index", "public.c.c_a_w"), "unique and partial indexes are not redundant");
    assert!(!has("redundant-index", "public.c.c_z") && !has("redundant-index", "public.c.c_z2"), "equal indexes: neither is longer");
    assert!(!has("redundant-index", "public.c.c_ab_idx"));
}

#[test]
fn duplicate_names_count_views_and_sequences_once() {
    let sql = "CREATE TABLE public.a (id int PRIMARY KEY);\nCOMMENT ON TABLE public.a IS 'x';\nCREATE VIEW public.v AS SELECT 1;\nCOMMENT ON VIEW public.v IS 'c';\nCREATE SEQUENCE public.a_pkey;";
    let r: Vec<String> = lint(&schema(sql), &Config::new("t")).into_iter().filter(|i| i.code == "duplicate-name").map(|i| i.object.unwrap()).collect();
    assert_eq!(r, ["public.a_pkey"]);
}

#[test]
fn usages_match_whole_words_only() {
    let s = schema(
        "CREATE TABLE public.ab (id int PRIMARY KEY, code text, codex text);
         CREATE TABLE public.r (x int, y int REFERENCES public.ab (id));
         CREATE VIEW public.v1 AS SELECT codex FROM public.ab;
         CREATE VIEW public.v2 AS SELECT 1 FROM public.other;
         CREATE FUNCTION public.f1() RETURNS int LANGUAGE sql AS $$ SELECT count(*) FROM abc $$;
         CREATE FUNCTION public.f2() RETURNS int LANGUAGE sql AS $$ SELECT code FROM ab $$;
         CREATE TRIGGER tr BEFORE UPDATE ON public.ab FOR EACH ROW EXECUTE FUNCTION public.g();",
    );
    let ab = QName::new("public", "ab");
    let u = |c: Option<&str>| usages(&s, &BTreeMap::new(), &ab, c).into_iter().map(|u| (u.kind, u.object)).collect::<Vec<_>>();
    let all = u(None);
    assert!(all.contains(&("view".into(), "public.v1".into())) && !all.contains(&("view".into(), "public.v2".into())));
    assert!(all.contains(&("function".into(), "public.f2".into())) && !all.contains(&("function".into(), "public.f1".into())), "{all:#?}");
    let code = u(Some("code"));
    assert!(!code.iter().any(|(k, o)| k == "view" && o == "public.v1"), "codex is not code: {code:#?}");
    assert!(code.contains(&("function".into(), "public.f2".into())));
    assert!(!code.iter().any(|(k, _)| k == "trigger"), "the trigger does not mention code");
    assert!(!code.iter().any(|(k, _)| k == "fk-in"));
    assert!(u(Some("id")).iter().any(|(k, o)| k == "fk-in" && o == "public.r"));
}

#[test]
fn exactly_63_bytes_is_fine_and_known_suggestions_stay_errors() {
    let mut s = schema(OK);
    let t = s.tables.get_mut(&QName::new("public", "a")).unwrap();
    t.columns[0].name = "x".repeat(63);
    t.indexes.push(Index { name: "i".repeat(63), unique: false, columns: vec![], definition: String::new(), comment: None, annotations: vec![] });
    assert!(!lint(&s, &Config::new("t")).iter().any(|i| i.code == "name-too-long"));
    // An unknown extension makes guesses warnings, but a type from another database stays an error.
    let sql = "CREATE EXTENSION myext;\nCREATE TABLE public.e (id int PRIMARY KEY, d datetime);\nCOMMENT ON TABLE public.e IS 'x';";
    let i = lint(&schema(sql), &Config::new("t")).into_iter().find(|i| i.code == "unknown-type").unwrap();
    assert_eq!((i.severity, i.fix.as_deref()), (Severity::Error, Some("timestamptz")));
}

#[test]
fn repeated_columns_are_errors() {
    let issues = lint(&schema("CREATE TABLE public.d (x int, y int, x text);"), &Config::new("t"));
    let dup: Vec<_> = issues.iter().filter(|i| i.code == "duplicate-name").collect();
    assert_eq!(dup.len(), 1);
    assert_eq!((dup[0].object.as_deref(), dup[0].severity), (Some("public.d.x"), Severity::Error));
}

#[test]
fn fk_type_mismatch_follows_the_language() {
    // English is the language of a run that did not choose one.
    let sql = "CREATE TABLE public.a (id bigint PRIMARY KEY); CREATE TABLE public.b (id bigint PRIMARY KEY, a_id text REFERENCES public.a (id));";
    let issue = lint(&schema(sql), &Config::new("t")).into_iter().find(|i| i.code == "fk-type-mismatch").unwrap();
    assert_eq!(issue.message, "FK b_a_id_fkey: a_id is text but public.a.id is bigint");
}

#[test]
fn a_dialect_that_is_not_read_yet_has_no_lint() {
    let mut s = schema("CREATE TABLE public.t (id nope);");
    assert!(!lint(&s, &Config::new("p")).is_empty());
    s.dialect = open_schema_core::dialect::Dialect::Mysql;
    assert!(lint(&s, &Config::new("p")).is_empty());
    assert!(usages(&s, &Default::default(), &QName::new("public", "t"), None).is_empty());
}

#[test]
fn names_with_dots_are_not_split() {
    let s = schema("CREATE TABLE \"a.b\".t (id int PRIMARY KEY); CREATE TABLE a.\"b.t\" (id int); CREATE VIEW a.v AS SELECT 1 AS x; CREATE INDEX i ON \"a.b\".t (id); CREATE VIEW \"a.b\".i AS SELECT 1 AS x;");
    let named = |t: &str| s.named(t).map(|q| (q.schema.clone(), q.name.clone())).collect::<Vec<_>>();
    let is = |schema: &str, name: &str| (schema.to_string(), name.to_string());
    // The same text for two tables: both, never one that is not there.
    assert_eq!(named("a.b.t.id"), [is("a", "b.t"), is("a.b", "t")]);
    assert_eq!(named("a.v"), [is("a", "v")]);
    assert_eq!((named("a.b"), named("a.vv"), named("x")), (vec![], vec![], vec![]));
    // The issue about the name of the index is in the file of its table.
    let mut s = s;
    s.table_sources.insert(QName::new("a.b", "t"), "schema/x.sql".into());
    s.tables.remove(&QName::new("a", "b.t"));
    let i = lint(&s, &Config::new("t")).into_iter().find(|i| i.code == "duplicate-name").unwrap();
    assert_eq!((i.object.as_deref(), i.file.as_deref()), (Some("a.b.i"), Some("schema/x.sql")));
}
