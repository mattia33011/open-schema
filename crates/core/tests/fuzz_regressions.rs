//! Inputs found by `cargo fuzz` (fuzz/fuzz_targets): each must read, write and re-read to itself.
use open_schema_core::sql::{assemble, parse_file, write_table};

fn roundtrip(text: &str) {
    let (stmts, _) = parse_file(text).expect("input parses");
    let (schema, _) = assemble(vec![("f.sql".into(), stmts)]);
    for t in schema.tables.values() {
        let out = write_table(t);
        let (again, _) = parse_file(&out).unwrap_or_else(|e| panic!("canonical output must parse: {e}\n{out}"));
        let (s2, _) = assemble(vec![("f.sql".into(), again)]);
        assert_eq!(s2.tables.get(&t.name), Some(t), "round trip changed the table:\n{out}");
    }
}

#[test]
fn type_modifier_expression_is_rejected_like_postgres() {
    for sql in ["CREATE TABLE t (c foo (quantity > 0));", "CREATE TABLE t (c int DEFAULT 1::foo(a + 1));", "CREATE VIEW v AS SELECT 1::x(f(1));"] {
        assert!(parse_file(sql).unwrap_err().contains("type modifiers"), "{sql}");
    }
    roundtrip("CREATE TABLE t (a numeric(10,2), b varchar(20), c timestamp(3) with time zone, d interval day to second(2), e bit varying(4)[]);");
}

#[test]
fn modifiers_a_type_does_not_take_are_rejected_like_postgres() {
    for ty in ["int8(cir12,2)", "int8(3)", "bool(1)", "pg_catalog.float8(2)", "bpchar(1,2)", "pg_catalog.varchar(a)", "timestamptz(a)", "pg_catalog.interval(a)"] {
        for sql in [format!("CREATE TABLE t (c {ty});"), format!("CREATE TABLE t (c text DEFAULT x::{ty});")] {
            assert!(parse_file(&sql).unwrap_err().contains("type modifiers"), "{sql}");
        }
    }
    roundtrip("CREATE TABLE t (a pg_catalog.varchar(3), b bpchar(2), c timestamptz(3), d interval(2), e my.int8(3), f geometry(Point,4326), g time(0), h float(20), i interval day);");
}

/// An index may have the name of a foreign key or a check, not the one of a key: the order of the statements must not matter.
#[test]
fn an_index_named_like_a_constraint_survives_a_save() {
    let (fk, check, index) = ("ALTER TABLE t ADD CONSTRAINT x FOREIGN KEY (a) REFERENCES u (id);", "ALTER TABLE t ADD CONSTRAINT x CHECK (a > 0);", "CREATE INDEX x ON t (a);");
    let read = |sql: &str| assemble(vec![("f.sql".into(), parse_file(&format!("CREATE TABLE t (a int);{sql}")).unwrap().0)]);
    for sql in [format!("{fk}{index}"), format!("{index}{fk}"), format!("{check}{index}"), format!("{index}{check}")] {
        let (s, issues) = read(&sql);
        assert_eq!((s.tables.values().next().unwrap().indexes.len(), s.opaque.len(), issues.len()), (1, 0, 0), "{sql}");
        roundtrip(&format!("CREATE TABLE t (a int);{sql}"));
    }
    for key in ["ALTER TABLE t ADD CONSTRAINT x UNIQUE (a);", "ALTER TABLE t ADD COLUMN b int CONSTRAINT x UNIQUE;"] {
        for sql in [format!("{key}{index}"), format!("{index}{key}")] {
            let (s, issues) = read(&sql);
            assert!(!issues.is_empty() && s.opaque.len() == 1, "the second one is kept as text: {sql}");
            roundtrip(&format!("CREATE TABLE t (a int);{sql}"));
        }
    }
}

#[test]
fn bare_bpchar_keeps_its_unlimited_length() {
    roundtrip("CREATE TABLE t (a bpchar, b pg_catalog.bpchar, c char, d bpchar(3), e bpchar[]);");
    let (stmts, _) = parse_file("CREATE TABLE t (a bpchar, c char);").unwrap();
    let (schema, _) = assemble(vec![("f.sql".into(), stmts)]);
    let types: Vec<_> = schema.tables.values().next().unwrap().columns.iter().map(|c| c.data_type.clone()).collect();
    assert_eq!(types, ["bpchar", "char(1)"]);
}

#[test]
fn parameters_are_rejected_in_tables_but_not_in_function_bodies() {
    for sql in ["CREATE TABLE t (a int CHECK (a >= $0));", "CREATE TABLE t (a int DEFAULT $1);", "ALTER TABLE t ADD CHECK (a > $1);", "CREATE INDEX i ON t (a) WHERE a > $1;"] {
        assert!(parse_file(sql).unwrap_err().contains("parameters"), "{sql}");
    }
    parse_file("CREATE FUNCTION f(int) RETURNS int LANGUAGE sql RETURN $1 + 1;").unwrap();
}

/// `review_states`: Accept all leaves no mark behind.
#[test]
fn accept_all_leaves_nothing_marked() {
    use open_schema_core::ops::State;
    use open_schema_core::review::{apply, items, ReviewOp};
    let state = |t: &str| {
        let (stmts, _) = parse_file(t).unwrap();
        let (s, _) = assemble(vec![("f.sql".into(), stmts)]);
        State { dialect: Default::default(), tables: s.tables, opaque: s.opaque, diagrams: Default::default() }
    };
    for text in [
        r#"-- @ai mcp:x 2026-01-01T00:00:00Z
CREATE TABLE public.a (
  -- @text
);
--- @prior a
-- @ai0mcp:x -
CREATE TABLE public.ctypmodString (
  -- @prior x
  -- @ai mcp:x t
  wWWWWWWWWWWWWWWWWWWWW int
);
====
CREATE TABLE publicOa (x int);
-- @prioblic.c (
  -- @airna +p: ;
"#,
        r#"-- %@prior a
-- @ai mcp:x t
CREATE TABLE public.c (
  -- prx@ rio
  -- @ai mcp:x t
  w int
);
====
CREATE TABLE public.a (x int);
"#,
    ] {
        let (a, b) = text.split_once("\n====\n").unwrap_or((text, ""));
        let (mut cur, mut acc) = (state(a), state(b));
        let targets = items(&cur, &acc).into_iter().map(|i| i.target).collect();
        apply(&mut cur, &mut acc, ReviewOp::Accept { targets }).unwrap();
        assert!(items(&cur, &acc).iter().all(|i| i.mark.is_none()), "{text}");
    }
}

/// `diagram_yaml`: unknown keys the YAML writer cannot express made saving panic.
#[test]
fn unwritable_unknown_diagram_keys_make_the_file_invalid() {
    let text = std::str::from_utf8(include_bytes!("data/diagram_unwritable_keys.yaml")).unwrap();
    let err = open_schema_core::project::Diagram::parse(text).unwrap_err();
    assert!(err.contains("cannot be written back"), "{err}");
}

/// `diagram_yaml`: a rare line break (U+0085) in a name or a note came back as a space.
#[test]
fn unusual_characters_in_a_diagram_stay_the_same() {
    use open_schema_core::project::Diagram;
    for c in (0..0x3000).chain(0xfe00..0x10000).filter_map(char::from_u32).filter(|c| *c != '\0') {
        let d = Diagram::new(format!("a: -{c}b"));
        assert_eq!(Diagram::parse(&d.to_yaml()).as_ref(), Ok(&d), "U+{:04X}", c as u32);
    }
    let kept = Diagram::parse("diagram: x\nowner: \"a: -\\Nb\\Lc\"\n").unwrap();
    assert_eq!(Diagram::parse(&kept.to_yaml()).unwrap(), kept, "unknown keys too");
}
