//! Statement order of the full script, checked without a database (the Postgres tests apply it).
use open_schema_core::ddl::full_script;
use open_schema_core::model::*;
use open_schema_core::sql::{assemble, parse_file};

fn opaque(kind: &str, name: Option<(&str, &str)>, sql: &str) -> Opaque {
    Opaque { kind: kind.into(), name: name.map(|(s, n)| QName::new(s, n)), sql: sql.into(), annotations: vec![], source: None }
}

fn script() -> Vec<String> {
    let (stmts, _) = parse_file(
        "CREATE TABLE a.parent (id int PRIMARY KEY);
         CREATE TABLE b.child (
           id int PRIMARY KEY, p int, s int, x int, o int,
           CONSTRAINT fk_parent FOREIGN KEY (p) REFERENCES a.parent (id),
           CONSTRAINT fk_self FOREIGN KEY (s) REFERENCES b.child (id),
           CONSTRAINT fk_external FOREIGN KEY (x) REFERENCES x.external (id),
           CONSTRAINT fk_opaque FOREIGN KEY (o) REFERENCES a.op (id));
         CREATE TABLE c1 (id int PRIMARY KEY, c2 int, CONSTRAINT fk_c1_c2 FOREIGN KEY (c2) REFERENCES c2 (id));
         CREATE TABLE c2 (id int PRIMARY KEY, c1 int, CONSTRAINT fk_c2_c1 FOREIGN KEY (c1) REFERENCES c1 (id));",
    )
    .unwrap();
    let (mut schema, _) = assemble(vec![("t.sql".into(), stmts)]);
    schema.opaque = vec![
        opaque("other", None, "GRANT SELECT ON a.parent TO r"),
        opaque("trigger", Some(("a", "tr")), "CREATE TRIGGER tr AFTER INSERT ON a.parent FOR EACH ROW EXECUTE FUNCTION a.f()"),
        opaque("view", Some(("a", "v")), "CREATE VIEW a.v AS SELECT * FROM a.parent"),
        opaque("table-part", Some(("a", "op")), "ALTER TABLE a.op ADD PRIMARY KEY (id)"),
        opaque("table", Some(("a", "op")), "CREATE TABLE a.op (id int, p int REFERENCES a.parent (id))"),
        opaque("sequence", Some(("a", "s2")), "CREATE SEQUENCE a.s2 OWNED BY a.parent.id"),
        opaque("sequence", Some(("a", "s1")), "CREATE SEQUENCE a.s1"),
        opaque("type", Some(("a", "t")), "CREATE TYPE a.t AS ENUM ('x')"),
        opaque("schema", Some(("a", "a")), "CREATE SCHEMA a"),
        opaque("extension", Some(("public", "e")), "CREATE EXTENSION e"),
    ];
    full_script(&schema).unwrap()
}

#[test]
fn objects_come_in_dependency_order() {
    let s = script();
    let at = |needle: &str| {
        let hits: Vec<usize> = s.iter().enumerate().filter(|(_, l)| l.contains(needle)).map(|(i, _)| i).collect();
        assert_eq!(hits.len(), 1, "{needle} appears {} times in:\n{}", hits.len(), s.join("\n"));
        hits[0]
    };
    let order = |names: &[&str]| {
        let pos: Vec<usize> = names.iter().map(|n| at(n)).collect();
        assert!(pos.windows(2).all(|w| w[0] < w[1]), "expected order {names:?} in:\n{}", s.join("\n"));
    };
    // Schemas: declared ones once, undeclared non-public ones created, public never.
    assert!(!s.iter().any(|l| l.contains("CREATE SCHEMA public")));
    order(&["CREATE EXTENSION e", "CREATE SCHEMA a", "CREATE SCHEMA b", "CREATE TYPE", "CREATE SEQUENCE a.s1", "CREATE TABLE a.parent"]);
    // The opaque table follows what it references; its parts and FKs towards it come after it.
    order(&["CREATE TABLE a.parent", "CREATE TABLE a.op", "CREATE TABLE b.child"]);
    // FKs whose target exists (or is outside the Project, or is the table itself) follow the table.
    order(&["CREATE TABLE b.child", "fk_parent", "fk_self", "fk_external", "ADD PRIMARY KEY (id)", "fk_opaque"]);
    // In a cycle, the first table's FK waits for the second table.
    order(&["CREATE TABLE public.c1", "CREATE TABLE public.c2", "fk_c2_c1", "ADD PRIMARY KEY (id)", "fk_c1_c2"]);
    order(&["fk_opaque", "ALTER SEQUENCE a.s2 OWNED BY a.parent.id", "CREATE VIEW", "CREATE TRIGGER", "GRANT"]);
}

#[test]
fn a_self_reference_comes_after_the_unique_index_it_needs() {
    let sql = "CREATE TABLE public.t (id int PRIMARY KEY, code text, parent text, boss int);
               CREATE UNIQUE INDEX t_code ON public.t (code);
               ALTER TABLE public.t ADD CONSTRAINT t_p FOREIGN KEY (parent) REFERENCES public.t (code);
               CREATE TABLE public.u (id int PRIMARY KEY, boss int REFERENCES public.u (id));
               CREATE INDEX u_boss ON public.u (boss);";
    let (stmts, _) = parse_file(sql).unwrap();
    let s = full_script(&assemble(vec![("t.sql".into(), stmts)]).0).unwrap();
    let at = |needle: &str| s.iter().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle} not in {s:#?}"));
    assert!(at("CREATE UNIQUE INDEX t_code") < at("CONSTRAINT t_p\n"), "{s:#?}");
    // A self-reference to the primary key needs no index: it stays right after its table.
    assert!(at("u_boss_fkey") < at("CREATE INDEX u_boss"), "{s:#?}");
}
