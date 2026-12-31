//! Migration plan (SPEC §5.2): statements, order, destructive marks, impact checks, quoting.

use open_schema_core::compare::{Baseline, CompareOptions, Comparison};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_core::model::*;
use open_schema_core::plan::*;
use open_schema_core::sql::plan::widening;
use open_schema_core::sql::{assemble, parse_file};
use std::collections::BTreeSet;

fn compare(project: &Schema, db: &Schema, base: Option<&Baseline>, o: &CompareOptions) -> Comparison {
    open_schema_core::compare::compare(project, db, base, o).unwrap()
}

fn sch(sql: &str) -> Schema {
    let (stmts, _) = parse_file(sql).unwrap_or_else(|e| panic!("{e}\n{sql}"));
    assemble(vec![("t.sql".into(), stmts)]).0
}

fn q(s: &str, n: &str) -> QName {
    QName::new(s, n)
}

fn ds(extra: &str) -> Datasource {
    let y = format!("datasources:\n- id: d1\n  host: h\n  database: d\n  user: u\n{extra}");
    Datasources::parse(&y).unwrap().datasources.remove(0)
}

/// On the version that has everything; the others are in the tests that name one.
fn migrate(from: &Schema, to: &Schema, r: &Renames, o: &PlanOptions, roles: &dyn Fn(&str) -> String) -> (Vec<Step>, Vec<(String, String)>) {
    open_schema_core::sql::plan::migrate(from, to, r, o, Some("18.1"), roles)
}

fn plain(r: &str) -> String {
    r.to_string()
}

fn mig_full(a: &str, b: &str, r: &Renames, o: &PlanOptions) -> (Vec<Step>, Vec<(String, String)>) {
    migrate(&sch(a), &sch(b), r, o, &plain)
}

/// Statements without the leading `SET`.
fn mig(a: &str, b: &str) -> Vec<String> {
    steps_sql(&mig_full(a, b, &Renames::default(), &PlanOptions::default()).0)
}

fn steps_sql(steps: &[Step]) -> Vec<String> {
    let v: Vec<String> = steps.iter().map(|s| s.sql.clone()).collect();
    match v.first() {
        Some(f) if f == "SET check_function_bodies = false;" => v[1..].to_vec(),
        _ => v,
    }
}

fn find<'a>(steps: &'a [Step], start: &str) -> &'a Step {
    steps.iter().find(|s| s.sql.starts_with(start)).unwrap_or_else(|| panic!("{start} not in {:?}", steps.iter().map(|s| &s.sql).collect::<Vec<_>>()))
}

fn pos(v: &[String], start: &str) -> usize {
    v.iter().position(|s| s.starts_with(start)).unwrap_or_else(|| panic!("{start} not in {v:#?}"))
}

// ---------------------------------------------------------------- widening

#[test]
fn widening_cases() {
    for (from, to, w) in [
        ("integer", "integer", true),
        ("smallint", "integer", true),
        ("smallint", "bigint", true),
        ("integer", "bigint", true),
        ("bigint", "integer", false),
        ("integer", "smallint", false),
        ("varchar(10)", "varchar(20)", true),
        ("varchar(10)", "varchar(10)", true),
        ("varchar(10)", "varchar(5)", false),
        ("varchar(10)", "varchar", true),
        ("varchar", "varchar(5)", false),
        ("char(5)", "varchar(5)", true),
        ("char(5)", "varchar(3)", false),
        ("char(5)", "char(9)", false),
        ("integer", "text", true),
        ("varchar(3)", "text", true),
        ("text", "varchar(3)", false),
        ("integer[]", "text", false),
        ("numeric(10,2)", "numeric(12,2)", true),
        ("numeric(10,2)", "numeric(8,2)", false),
        ("numeric(10,2)", "numeric(11,4)", false),
        ("numeric(10,2)", "numeric(14,4)", true),
        ("numeric(10,2)", "numeric", true),
        ("numeric", "numeric(10,2)", false),
        ("numeric(10)", "numeric(12)", false),
        ("real", "double precision", true),
        ("double precision", "real", false),
        ("date", "timestamptz", false),
        ("bigint", "numeric", false),
    ] {
        assert_eq!(widening(from, to), w, "{from} -> {to}");
    }
    assert!(!widening("numeric", "integer") && !widening("integer", "numeric"));
}

// ---------------------------------------------------------------- tables

#[test]
fn new_tables_with_cyclic_fks() {
    let (steps, ex) = mig_full(
        "",
        "CREATE TABLE s.a (id int PRIMARY KEY, b_id int, CONSTRAINT f FOREIGN KEY (b_id) REFERENCES s.b (id));\n\
         CREATE TABLE s.b (id int PRIMARY KEY, a_id int REFERENCES s.a (id));\n\
         CREATE TABLE public.p (id int);\n\
         CREATE INDEX a_i ON s.a (b_id);\n\
         COMMENT ON TABLE s.a IS 'x';\nCOMMENT ON COLUMN s.a.id IS 'it''s';\nALTER TABLE s.a OWNER TO me;",
        &Renames::default(),
        &PlanOptions::default(),
    );
    assert!(ex.is_empty());
    assert_eq!(steps[0].sql, "SET check_function_bodies = false;");
    assert!(steps[0].item.is_none());
    let v = steps_sql(&steps);
    assert_eq!(v[0], "CREATE SCHEMA IF NOT EXISTS s;");
    assert_eq!(v.iter().filter(|s| s.starts_with("CREATE SCHEMA")).count(), 1, "public needs none");
    for s in &v {
        assert!(!s.ends_with(";;"), "{s}");
        assert_eq!(pg_query::parse(s, 0).unwrap().protobuf.stmts.len(), 1, "{s}");
    }
    // Every table before any FK, FKs and indexes after, then comments and owner.
    let last_table = v.iter().rposition(|s| s.starts_with("CREATE TABLE")).unwrap();
    assert!(pos(&v, "ALTER TABLE s.a ADD CONSTRAINT f") > last_table && pos(&v, "ALTER TABLE s.b ADD CONSTRAINT b_a_id_fkey") > last_table);
    assert!(pos(&v, "CREATE INDEX a_i") > last_table);
    assert!(pos(&v, "COMMENT ON TABLE s.a IS 'x'") > pos(&v, "ALTER TABLE s.b ADD CONSTRAINT b_a_id_fkey"));
    assert!(v.contains(&"COMMENT ON COLUMN s.a.id IS 'it''s';".to_string()));
    assert!(v.contains(&"ALTER TABLE s.a OWNER TO me;".to_string()));
    assert!(steps.iter().skip(1).all(|s| !s.destructive && s.phase == Phase::Inside && s.item.is_some()));
}

#[test]
fn dropped_tables_are_destructive_with_impact() {
    let (steps, _) = mig_full("CREATE TABLE s.a (id int PRIMARY KEY);\nCREATE TABLE s.b (id int, a int REFERENCES s.a (id), n int);", "CREATE TABLE s.b (id int, n int);", &Renames::default(), &PlanOptions::default());
    let v = steps_sql(&steps);
    assert_eq!(v, ["ALTER TABLE s.b DROP CONSTRAINT b_a_fkey;", "ALTER TABLE s.b DROP COLUMN a;", "DROP TABLE s.a;"]);
    let d = find(&steps, "DROP TABLE s.a");
    assert!(d.destructive && d.note.is_some());
    assert_eq!(d.impact.as_ref().unwrap().sql, "SELECT count(*) FROM s.a");
    assert!(d.impact.as_ref().unwrap().message.contains("{n}"));
    let c = find(&steps, "ALTER TABLE s.b DROP COLUMN a");
    assert!(c.destructive);
    assert_eq!(c.impact.as_ref().unwrap().sql, "SELECT count(*) FROM s.b WHERE a IS NOT NULL");
    // Two dropped tables pointing at each other: their foreign keys go first, so any order works.
    assert_eq!(mig("CREATE TABLE s.a (id int PRIMARY KEY);\nCREATE TABLE s.b (a int REFERENCES s.a (id));", ""), ["ALTER TABLE s.b DROP CONSTRAINT b_a_fkey;", "DROP TABLE s.a;", "DROP TABLE s.b;"]);
    // A kept table keeps a foreign key that is part of its target: not dropped twice.
    let v = mig("CREATE TABLE s.a (id int PRIMARY KEY);\nCREATE TABLE s.b (a int, CONSTRAINT f FOREIGN KEY (a) REFERENCES s.a (id));", "CREATE TABLE s.b (a int, CONSTRAINT f FOREIGN KEY (a) REFERENCES s.a (id));");
    assert_eq!(v, ["ALTER TABLE s.b DROP CONSTRAINT f;", "DROP TABLE s.a;"], "kept FK to a dropped table goes first");
}

#[test]
fn foreign_key_moved_away_from_a_dropped_table_is_dropped_once() {
    let c = |r: &str| format!("CREATE TABLE s.y (id int PRIMARY KEY);\nCREATE TABLE s.c (r int, CONSTRAINT f FOREIGN KEY (r) REFERENCES s.{r} (id));");
    let v = mig(&format!("CREATE TABLE s.x (id int PRIMARY KEY);\n{}", c("x")), &c("y"));
    assert_eq!(v, ["ALTER TABLE s.c DROP CONSTRAINT f;", "ALTER TABLE s.c ADD CONSTRAINT f\n  FOREIGN KEY (r) REFERENCES s.y (id);", "DROP TABLE s.x;"]);
}

fn col_stmts(a: &str, b: &str) -> (Vec<Step>, Vec<String>) {
    let (s, _) = mig_full(&format!("CREATE TABLE public.t ({a});"), &format!("CREATE TABLE public.t ({b});"), &Renames::default(), &PlanOptions::default());
    let v = steps_sql(&s);
    (s, v)
}

#[test]
fn column_changes() {
    // Widening and narrowing.
    let (s, v) = col_stmts("a int", "a bigint");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a TYPE bigint USING a::bigint;"]);
    assert!(!s[1].destructive && s[1].impact.is_none());
    let (s, v) = col_stmts("a varchar(10), b bigint, c text", "a varchar(5), b integer, c varchar(3)");
    assert_eq!(v.len(), 3);
    assert!(s[1..].iter().all(|x| x.destructive && x.note.as_ref().unwrap().contains("→")));
    assert_eq!(s[1].impact.as_ref().unwrap().sql, "SELECT count(*) FROM public.t WHERE length(a::text) > 5");
    assert!(s[2].impact.is_none(), "no length limit to check");
    assert_eq!(s[3].impact.as_ref().unwrap().sql, "SELECT count(*) FROM public.t WHERE length(c::text) > 3");
    assert!(s[1].impact.as_ref().unwrap().message.contains("{n}") && s[1].impact.as_ref().unwrap().message.contains('5'));
    // Default, NOT NULL, comment.
    let (s, v) = col_stmts("a int, b int DEFAULT 1, c int NOT NULL", "a int DEFAULT 5, b int, c int");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a SET DEFAULT 5;", "ALTER TABLE public.t ALTER COLUMN b DROP DEFAULT;", "ALTER TABLE public.t ALTER COLUMN c DROP NOT NULL;"]);
    assert!(s.iter().all(|x| !x.destructive));
    let (s, v) = col_stmts("a int", "a int NOT NULL");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a SET NOT NULL;"]);
    assert_eq!(s[1].impact.as_ref().unwrap().sql, "SELECT count(*) FROM public.t WHERE a IS NULL");
    // Collation.
    let (_, v) = col_stmts("a text", "a text COLLATE \"C\"");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a TYPE text COLLATE \"C\" USING a::text;"]);
    // Added and dropped columns; NOT NULL without default has an impact check.
    let (s, v) = col_stmts("a int, old int", "a int, n1 int NOT NULL, n2 int NOT NULL DEFAULT 0, n3 int");
    assert_eq!(v, ["ALTER TABLE public.t ADD COLUMN n1 integer NOT NULL;", "ALTER TABLE public.t ADD COLUMN n2 integer DEFAULT 0 NOT NULL;", "ALTER TABLE public.t ADD COLUMN n3 integer;", "ALTER TABLE public.t DROP COLUMN old;"]);
    assert_eq!(s[1].impact.as_ref().unwrap().sql, "SELECT count(*) FROM public.t");
    assert!(s[2].impact.is_none() && s[3].impact.is_none());
    // Column comments.
    let (v, _) = mig_full("CREATE TABLE s.t (a int, b int);\nCOMMENT ON COLUMN s.t.b IS 'x';", "CREATE TABLE s.t (a int, b int);\nCOMMENT ON COLUMN s.t.a IS 'it''s';", &Renames::default(), &PlanOptions::default());
    assert_eq!(steps_sql(&v), ["COMMENT ON COLUMN s.t.a IS 'it''s';", "COMMENT ON COLUMN s.t.b IS NULL;"]);
}

/// A new identity goes on after the values that the column has.
const NEXT: &str = "SELECT setval(pg_get_serial_sequence('public.t', 'a'), (SELECT GREATEST(max(a), 0) + 1 FROM public.t), false);";

#[test]
fn a_type_change_drops_the_old_default_first() {
    let pre = "ALTER TABLE public.t ALTER COLUMN a";
    let typed = format!("{pre} TYPE integer USING a::integer;");
    let drop = format!("{pre} DROP DEFAULT;");
    let v = |a: &str, b: &str| col_stmts(a, b).1;
    assert_eq!(v("a text DEFAULT '1'", "a int DEFAULT 2"), [drop.clone(), typed.clone(), format!("{pre} SET DEFAULT 2;")]);
    // The same text on both sides is set again.
    assert_eq!(v("a text DEFAULT '1'", "a int DEFAULT '1'"), [drop.clone(), typed.clone(), format!("{pre} SET DEFAULT '1';")]);
    assert_eq!(v("a text DEFAULT '1'", "a int"), [drop.clone(), typed.clone()]);
    assert_eq!(v("a text NOT NULL DEFAULT '1'", "a int GENERATED ALWAYS AS IDENTITY"), [drop.clone(), typed.clone(), format!("{pre} ADD GENERATED ALWAYS AS IDENTITY;"), NEXT.to_string()]);
    // A widening keeps the default where it is.
    assert_eq!(v("a int DEFAULT 1", "a bigint DEFAULT 1"), [format!("{pre} TYPE bigint USING a::bigint;")]);
}

#[test]
fn identity_and_generated_columns() {
    let (_, v) = col_stmts("a int NOT NULL", "a int GENERATED ALWAYS AS IDENTITY");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a ADD GENERATED ALWAYS AS IDENTITY;", NEXT]);
    // An identity needs NOT NULL first, and no default.
    let (s, v) = col_stmts("a int", "a int GENERATED BY DEFAULT AS IDENTITY");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a SET NOT NULL;", "ALTER TABLE public.t ALTER COLUMN a ADD GENERATED BY DEFAULT AS IDENTITY;", NEXT]);
    assert!(s[1].impact.is_some());
    let (_, v) = col_stmts("a int NOT NULL DEFAULT 4", "a int GENERATED ALWAYS AS IDENTITY");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a DROP DEFAULT;", "ALTER TABLE public.t ALTER COLUMN a ADD GENERATED ALWAYS AS IDENTITY;", NEXT]);
    // Drop identity: the column stays NOT NULL when the target says so, else it is relaxed.
    let (_, v) = col_stmts("a int GENERATED ALWAYS AS IDENTITY", "a int NOT NULL");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a DROP IDENTITY;"]);
    let (_, v) = col_stmts("a int GENERATED ALWAYS AS IDENTITY", "a int");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a DROP IDENTITY;", "ALTER TABLE public.t ALTER COLUMN a DROP NOT NULL;"]);
    // Identity kind change, and an identity column keeps no DEFAULT statement.
    let (_, v) = col_stmts("a int GENERATED ALWAYS AS IDENTITY", "a int GENERATED BY DEFAULT AS IDENTITY");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN a SET GENERATED BY DEFAULT;"]);
    // Generated: expression change, drop, regenerate (added, or STORED ↔ VIRTUAL).
    let (_, v) = col_stmts("a int, g int GENERATED ALWAYS AS (a * 2) STORED", "a int, g int GENERATED ALWAYS AS (a * 3) STORED");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN g SET EXPRESSION AS (a * 3);"]);
    let (_, v) = col_stmts("a int, g int GENERATED ALWAYS AS (a * 2) STORED", "a int, g int DEFAULT 1");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN g DROP EXPRESSION;", "ALTER TABLE public.t ALTER COLUMN g SET DEFAULT 1;"]);
    let (s, v) = col_stmts("a int, g int", "a int, g int GENERATED ALWAYS AS (a) STORED");
    assert_eq!(v, ["ALTER TABLE public.t DROP COLUMN g;", "ALTER TABLE public.t ADD COLUMN g integer GENERATED ALWAYS AS (a) STORED;"]);
    assert!(s[1].destructive && !s[2].destructive);
    let (_, v) = col_stmts("a int, g int GENERATED ALWAYS AS (a) STORED", "a int, g int GENERATED ALWAYS AS (a) VIRTUAL");
    assert_eq!(v.len(), 2);
    // A generated column that changes type has no USING.
    let (_, v) = col_stmts("a int, g int GENERATED ALWAYS AS (a) STORED", "a int, g bigint GENERATED ALWAYS AS (a) STORED");
    assert_eq!(v, ["ALTER TABLE public.t ALTER COLUMN g TYPE bigint;"]);
}

#[test]
fn constraints_indexes_and_foreign_keys() {
    let v = mig("CREATE TABLE s.t (a int, CONSTRAINT ck CHECK (a > 0), CONSTRAINT u UNIQUE (a));\nCREATE INDEX i ON s.t (a);", "CREATE TABLE s.t (a int, CONSTRAINT ck CHECK (a > 1), CONSTRAINT p PRIMARY KEY (a));\nCREATE UNIQUE INDEX i ON s.t (a);\nCREATE INDEX j ON s.t (a);");
    assert_eq!(
        v,
        [
            "ALTER TABLE s.t DROP CONSTRAINT ck;",
            "ALTER TABLE s.t DROP CONSTRAINT u;",
            "DROP INDEX s.i;",
            "ALTER TABLE s.t ADD CONSTRAINT ck CHECK (a > 1);",
            "ALTER TABLE s.t ADD CONSTRAINT p PRIMARY KEY (a);",
            "CREATE UNIQUE INDEX i ON s.t (a);",
            "CREATE INDEX j ON s.t (a);"
        ]
    );
    // Removed index; unique NULLS NOT DISTINCT.
    assert_eq!(mig("CREATE TABLE s.t (a int);\nCREATE INDEX i ON s.t (a);", "CREATE TABLE s.t (a int);"), ["DROP INDEX s.i;"]);
    assert_eq!(mig("CREATE TABLE s.t (a int, CONSTRAINT u UNIQUE (a));", "CREATE TABLE s.t (a int, CONSTRAINT u UNIQUE NULLS NOT DISTINCT (a));"), ["ALTER TABLE s.t DROP CONSTRAINT u;", "ALTER TABLE s.t ADD CONSTRAINT u UNIQUE NULLS NOT DISTINCT (a);"]);
    // Foreign key changed: drop and add; all options in the statement.
    let v = mig(
        "CREATE TABLE s.p (id int PRIMARY KEY);\nCREATE TABLE s.c (p int, CONSTRAINT f FOREIGN KEY (p) REFERENCES s.p (id));",
        "CREATE TABLE s.p (id int PRIMARY KEY);\nCREATE TABLE s.c (p int, CONSTRAINT f FOREIGN KEY (p) REFERENCES s.p (id) ON DELETE CASCADE ON UPDATE SET NULL DEFERRABLE INITIALLY DEFERRED);",
    );
    assert_eq!(v.len(), 2);
    assert_eq!(v[0], "ALTER TABLE s.c DROP CONSTRAINT f;");
    assert!(v[1].contains("ON DELETE CASCADE ON UPDATE SET NULL DEFERRABLE INITIALLY DEFERRED;"), "{}", v[1]);
}

#[test]
fn not_valid_and_concurrently_options() {
    let o = PlanOptions { concurrently: true, not_valid: true, single_transaction: true, whole_objects: false, backup: true };
    let a = "CREATE TABLE s.t (a int);\nCREATE INDEX i ON s.t (a);";
    let b = "CREATE TABLE s.t (a int, CONSTRAINT ck CHECK (a > 1), CONSTRAINT u UNIQUE (a));\nALTER TABLE s.t ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES s.t (a);\nCREATE INDEX i ON s.t (a);\nCREATE UNIQUE INDEX j ON s.t (a);\nCREATE INDEX k ON s.t (a) WHERE a > 0;\nCREATE TABLE s.n (id int, CONSTRAINT c CHECK (id > 0));\nCREATE INDEX n_i ON s.n (id);";
    let (steps, _) = mig_full(a, b, &Renames::default(), &o);
    let v = steps_sql(&steps);
    assert!(v.contains(&"ALTER TABLE s.t ADD CONSTRAINT ck CHECK (a > 1) NOT VALID;".to_string()));
    assert!(v.contains(&"ALTER TABLE s.t ADD CONSTRAINT u UNIQUE (a);".to_string()), "only CHECK and FK can be NOT VALID");
    assert!(v.iter().any(|s| s.starts_with("ALTER TABLE s.t ADD CONSTRAINT f") && s.ends_with("NOT VALID;")));
    assert!(pos(&v, "ALTER TABLE s.t VALIDATE CONSTRAINT ck") > pos(&v, "ALTER TABLE s.t ADD CONSTRAINT f"));
    assert!(v.contains(&"ALTER TABLE s.t VALIDATE CONSTRAINT f;".to_string()));
    // New tables are created whole: checks inline, indexes plain; indexes of existing tables outside.
    assert!(v.iter().any(|s| s.starts_with("CREATE TABLE s.n") && s.contains("CHECK (id > 0)")));
    assert!(v.contains(&"CREATE INDEX n_i ON s.n (id);".to_string()));
    let outside: Vec<&Step> = steps.iter().filter(|s| s.phase == Phase::After).collect();
    assert_eq!(outside.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>(), ["CREATE UNIQUE INDEX CONCURRENTLY j ON s.t (a);", "CREATE INDEX CONCURRENTLY k ON s.t (a) WHERE a > 0;"]);
    assert!(steps.iter().rev().take(2).all(|s| s.phase == Phase::After), "outside steps are last");
    // Already NOT VALID foreign key: left as it is; an unchanged FK is not validated again.
    let (steps, _) = mig_full("CREATE TABLE s.t (a int);", "CREATE TABLE s.t (a int);\nALTER TABLE s.t ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES s.t (a) NOT VALID;", &Renames::default(), &o);
    assert_eq!(steps_sql(&steps).len(), 1);
    // Without the options: plain statements.
    let v = steps_sql(&mig_full(a, b, &Renames::default(), &PlanOptions::default()).0);
    assert!(!v.iter().any(|s| s.contains("NOT VALID") || s.contains("CONCURRENTLY") || s.contains("VALIDATE")));
}

#[test]
fn fk_rebuilt_when_the_referenced_key_changes() {
    let a = "CREATE TABLE s.p (id int PRIMARY KEY, u int, CONSTRAINT p_u UNIQUE (u));\nCREATE TABLE s.c (p int REFERENCES s.p (id), q int, CONSTRAINT cq FOREIGN KEY (q) REFERENCES s.p (u), r int REFERENCES s.p);";
    let v = mig(a, &a.replace("id int PRIMARY KEY", "id bigint PRIMARY KEY"));
    // The column type changes but the key constraint is the same: FKs stay.
    assert_eq!(v, ["ALTER TABLE s.p ALTER COLUMN id TYPE bigint USING id::bigint;"]);
    // Primary key replaced: the FKs that name its columns or name no columns are rebuilt.
    let b = a.replace("id int PRIMARY KEY", "id int, CONSTRAINT p2 PRIMARY KEY (id)");
    let v = mig(a, &b);
    assert!(pos(&v, "ALTER TABLE s.c DROP CONSTRAINT c_p_fkey") < pos(&v, "ALTER TABLE s.p DROP CONSTRAINT p_pkey"));
    assert!(v.contains(&"ALTER TABLE s.c DROP CONSTRAINT c_r_fkey;".to_string()), "FK without column list points at the PK");
    assert!(!v.iter().any(|s| s.contains("cq")), "FK on the unique key is untouched");
    assert!(pos(&v, "ALTER TABLE s.c ADD CONSTRAINT c_p_fkey") > pos(&v, "ALTER TABLE s.p ADD CONSTRAINT p2"));
    assert!(v.iter().any(|s| s.starts_with("ALTER TABLE s.c ADD CONSTRAINT c_r_fkey")));
    // Unique key changed: only FKs on its columns.
    let b = a.replace("CONSTRAINT p_u UNIQUE (u)", "CONSTRAINT p_u UNIQUE NULLS NOT DISTINCT (u)");
    let v = mig(a, &b);
    assert!(v.iter().any(|s| s.starts_with("ALTER TABLE s.c ADD CONSTRAINT cq")) && !v.iter().any(|s| s.contains("c_p_fkey")), "{v:?}");
    // NOT VALID option for a rebuilt FK that was valid and unchanged: no NOT VALID (not new), no validate.
    let o = PlanOptions { not_valid: true, ..PlanOptions::default() };
    let b = a.replace("id int PRIMARY KEY", "id int, CONSTRAINT p2 PRIMARY KEY (id)");
    let v = steps_sql(&mig_full(a, &b, &Renames::default(), &o).0);
    assert!(!v.iter().any(|s| s.contains("NOT VALID") || s.contains("VALIDATE")), "{v:?}");
}

#[test]
fn owner_comment_and_roles() {
    let roles = |r: &str| format!("real_{r}");
    let (steps, _) = migrate(&sch("CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO a;"), &sch("CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO b;\nCOMMENT ON TABLE s.t IS 'x';\nCREATE TABLE s.n (id int);\nALTER TABLE s.n OWNER TO c;"), &Renames::default(), &PlanOptions::default(), &roles);
    assert_eq!(steps_sql(&steps), ["CREATE TABLE s.n (\n  id integer\n);", "ALTER TABLE s.n OWNER TO real_c;", "COMMENT ON TABLE s.t IS 'x';", "ALTER TABLE s.t OWNER TO real_b;"]);
    // Same owner or none stated: nothing; comment removed or empty.
    assert!(mig("CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO a;", "CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO a;").is_empty());
    assert!(mig("CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO a;", "CREATE TABLE s.t (id int);").is_empty());
    assert_eq!(mig("CREATE TABLE s.t (id int);\nCOMMENT ON TABLE s.t IS 'a';", "CREATE TABLE s.t (id int);"), ["COMMENT ON TABLE s.t IS NULL;"]);
    assert!(mig("CREATE TABLE s.t (id int);", "CREATE TABLE s.t (id int);").is_empty());
}

#[test]
fn grants_and_revokes() {
    let roles = |r: &str| format!("real_{r}");
    let a = "CREATE TABLE s.t (id int);\nGRANT SELECT, INSERT ON s.t TO a;\nGRANT SELECT ON s.t TO PUBLIC;\nGRANT UPDATE ON s.t TO gone;";
    let b = "CREATE TABLE s.t (id int);\nGRANT SELECT ON s.t TO a;\nGRANT SELECT ON s.t TO PUBLIC;\nGRANT DELETE ON s.t TO b;";
    let (steps, _) = migrate(&sch(a), &sch(b), &Renames::default(), &PlanOptions::default(), &roles);
    assert_eq!(steps_sql(&steps), ["REVOKE INSERT ON TABLE s.t FROM real_a;", "GRANT DELETE ON TABLE s.t TO real_b;", "REVOKE UPDATE ON TABLE s.t FROM real_gone;"]);
    assert!(find(&steps, "REVOKE").destructive && !find(&steps, "GRANT").destructive);
    // PUBLIC is never mapped; grants of a new table; target without GRANTs for the object: unmanaged.
    let (steps, _) = migrate(&sch("CREATE TABLE s.u (id int);"), &sch("CREATE TABLE s.t (id int);\nGRANT SELECT ON s.t TO PUBLIC;\nGRANT ALL ON s.t TO a;"), &Renames::default(), &PlanOptions::default(), &roles);
    let v = steps_sql(&steps);
    assert!(v.contains(&"GRANT SELECT ON TABLE s.t TO PUBLIC;".to_string()));
    assert!(v.iter().any(|s| s.starts_with("GRANT DELETE, INSERT, REFERENCES") && s.ends_with("TO real_a;")));
    assert!(mig("CREATE TABLE s.t (id int);\nGRANT SELECT ON s.t TO a;", "CREATE TABLE s.t (id int);").is_empty());
}

#[test]
fn renames_come_first() {
    let a = "CREATE TABLE s.old_t (id int, old_c text);\nCREATE TABLE s.other (id int);";
    let b = "CREATE TABLE s.new_t (id int, new_c text NOT NULL);\nCREATE TABLE s.other (id int, x int);";
    let r = Renames { tables: vec![(q("s", "old_t"), q("s", "new_t"))], columns: vec![(q("s", "new_t"), "old_c".into(), "new_c".into())] };
    let (steps, _) = mig_full(a, b, &r, &PlanOptions::default());
    let v = steps_sql(&steps);
    assert_eq!(v[0], "ALTER TABLE s.old_t RENAME TO new_t;");
    assert_eq!(v[1], "ALTER TABLE s.new_t RENAME COLUMN old_c TO new_c;");
    assert_eq!(v[2], "ALTER TABLE s.new_t ALTER COLUMN new_c SET NOT NULL;");
    assert_eq!(v[3], "ALTER TABLE s.other ADD COLUMN x integer;");
    assert_eq!(steps[1].item.as_deref(), Some("table:s.new_t"));
    assert_eq!(steps[3].item.as_deref(), Some("column:s.new_t.new_c"));
    // Renames of things that do not exist are ignored.
    let r = Renames { tables: vec![(q("s", "nope"), q("s", "x"))], columns: vec![(q("s", "other"), "zz".into(), "yy".into())] };
    assert!(mig_full("CREATE TABLE s.other (id int);", "CREATE TABLE s.other (id int);", &r, &PlanOptions::default()).0.is_empty());
}

// ---------------------------------------------------------------- objects kept as text

#[test]
fn views_drop_reverse_and_create_in_order() {
    let base = "CREATE TABLE s.t (id int);\nCREATE VIEW s.v1 AS SELECT id FROM s.t;\nCREATE VIEW s.v2 AS SELECT id FROM s.v1;\nCREATE VIEW s.v3 AS SELECT id FROM s.v2;\nCREATE MATERIALIZED VIEW s.mv AS SELECT 1 AS x;";
    let changed = "CREATE TABLE s.t (id int);\nCREATE VIEW s.v1 AS SELECT id + 1 AS id FROM s.t;\nCREATE VIEW s.v2 AS SELECT id FROM s.v1 WHERE true;\nCREATE VIEW s.v3 AS SELECT id FROM s.v2;\nCREATE MATERIALIZED VIEW s.mv AS SELECT 2 AS x;";
    let v = mig(base, changed);
    // v1 and v2 changed, v3 reads from v2 and is rebuilt with them.
    let drops: Vec<&String> = v.iter().filter(|s| s.starts_with("DROP")).collect();
    assert_eq!(drops, ["DROP VIEW s.v3;", "DROP VIEW s.v2;", "DROP VIEW s.v1;", "DROP MATERIALIZED VIEW s.mv;"]);
    let creates: Vec<&String> = v.iter().filter(|s| s.starts_with("CREATE")).collect();
    assert_eq!(creates.iter().map(|s| &s[..24]).collect::<Vec<_>>(), ["CREATE MATERIALIZED VIEW", "CREATE VIEW s.v1 AS SELE", "CREATE VIEW s.v2 AS SELE", "CREATE VIEW s.v3 AS SELE"]);
    assert!(v.iter().rposition(|s| s.starts_with("DROP")).unwrap() < pos(&v, "CREATE"));
    // Only the view at the end of the chain changed: just that one.
    let v = mig(base, &base.replace("SELECT id FROM s.v2", "SELECT id + 1 AS id FROM s.v2"));
    assert_eq!(v.iter().filter(|s| s.starts_with("DROP VIEW")).count(), 1, "{v:?}");
    // Unchanged formatting: nothing.
    let v = mig(base, &base.replace("SELECT id FROM s.v2", "SELECT   id   FROM s.v2").replace("CREATE VIEW s.v3", "create view s.v3"));
    assert!(v.is_empty(), "{v:?}");
    // A new view and a removed view.
    assert_eq!(mig("CREATE VIEW s.a AS SELECT 1 AS x;", "CREATE VIEW s.b AS SELECT 1 AS x;"), ["DROP VIEW s.a;", "CREATE VIEW s.b AS SELECT 1 AS x;"]);
    // Views on views of a cycle-free graph created after the tables they read.
    let v = mig("", "CREATE VIEW s.v AS SELECT id FROM s.t;\nCREATE TABLE s.t (id int);");
    assert!(pos(&v, "CREATE TABLE") < pos(&v, "CREATE VIEW"));
}

#[test]
fn functions() {
    let a = "CREATE FUNCTION s.f(a int, OUT b int, INOUT c text, VARIADIC d int[]) AS 'select 1,2' LANGUAGE sql;\n\
             CREATE PROCEDURE s.pr(a int) LANGUAGE sql AS 'select 1';\n\
             CREATE FUNCTION s.g(a int) RETURNS int LANGUAGE sql AS 'select 1';\n\
             CREATE FUNCTION s.tf(a int) RETURNS TABLE (x int) LANGUAGE sql AS 'select 1';\n\
             CREATE FUNCTION s.nf() RETURNS int LANGUAGE sql AS 'select 1';\n\
             CREATE FUNCTION s.h(a int) RETURNS int LANGUAGE sql AS 'select 1';";
    let b = "CREATE FUNCTION s.f(a int, OUT b int, INOUT c text, VARIADIC d int[]) AS 'select 3,4' LANGUAGE sql;\n\
             CREATE PROCEDURE s.pr(a int) LANGUAGE sql AS 'select 2';\n\
             CREATE OR REPLACE FUNCTION s.g(a int) RETURNS int LANGUAGE sql AS 'select 2';\n\
             CREATE FUNCTION s.tf(a int) RETURNS TABLE (x int) LANGUAGE sql AS 'select 2';\n\
             CREATE FUNCTION s.nf() RETURNS int LANGUAGE sql AS 'select 2';\n\
             CREATE OR REPLACE FUNCTION s.h(a text) RETURNS int LANGUAGE sql AS 'select 1';";
    let (steps, ex) = mig_full(a, b, &Renames::default(), &PlanOptions::default());
    assert!(ex.is_empty());
    let v = steps_sql(&steps);
    // The same signature is replaced in place, however it is written: it keeps its privileges.
    assert_eq!(v.iter().filter(|s| s.starts_with("DROP")).collect::<Vec<_>>(), ["DROP FUNCTION s.h(integer);"]);
    for c in ["FUNCTION s.f(", "PROCEDURE s.pr(", "FUNCTION s.tf(", "FUNCTION s.nf("] {
        assert!(v.iter().any(|s| s.starts_with(&format!("CREATE OR REPLACE {c}"))), "{c}: {v:#?}");
    }
    assert!(v.contains(&"CREATE OR REPLACE FUNCTION s.g(a int) RETURNS int LANGUAGE sql AS 'select 2';".to_string()));
    assert!(v.iter().rposition(|s| s.starts_with("DROP")).unwrap() < pos(&v, "CREATE"));
    assert!(steps.iter().filter(|s| s.sql.starts_with("DROP")).all(|s| !s.destructive));
    // Removed function.
    assert_eq!(mig("CREATE FUNCTION s.g() RETURNS int LANGUAGE sql AS 'select 1';", ""), ["DROP FUNCTION s.g();"]);
    // A function used by a column default is created before the tables.
    let v = mig("", "CREATE TABLE s.t (id int DEFAULT s.g());\nCREATE FUNCTION s.g() RETURNS int LANGUAGE sql AS 'select 1';");
    assert!(pos(&v, "CREATE FUNCTION") < pos(&v, "CREATE TABLE"));
    // An aggregate cannot be dropped automatically.
    let agg = "CREATE AGGREGATE s.agg (int) (SFUNC = int4pl, STYPE = int4);";
    let (steps, ex) = mig_full(agg, &agg.replace("int4pl", "int4mul"), &Renames::default(), &PlanOptions::default());
    assert_eq!(ex, [("function:s.agg".to_string(), "function s.agg: remove it by hand".to_string())]);
    assert!(!steps_sql(&steps).iter().any(|s| s.starts_with("DROP")));
}

#[test]
fn function_signature_changes_drop_and_create_again() {
    let f = |sig: &str| format!("CREATE OR REPLACE FUNCTION s.f({sig} LANGUAGE sql AS 'select 1';");
    let other_body = |sig: &str| f(sig).replace("select 1", "select 2");
    for (a, b) in [
        ("a int) RETURNS int", "a int) RETURNS bigint"),
        ("a int) RETURNS int", "a int) RETURNS SETOF int"),
        ("a int) RETURNS int", "b int) RETURNS int"),
        ("a int, OUT b int, OUT c int)", "a int, OUT b int, OUT d int)"),
        ("a int) RETURNS TABLE (x int, y int)", "a int) RETURNS TABLE (x int, y text)"),
        ("a int, OUT b int)", "a int, OUT b text)"),
        ("a int DEFAULT 1) RETURNS int", "a int) RETURNS int"),
    ] {
        let (steps, ex) = mig_full(&f(a), &f(b), &Renames::default(), &PlanOptions::default());
        assert!(ex.is_empty());
        let drop = find(&steps, "DROP FUNCTION s.f(integer);");
        assert!(drop.destructive && drop.note.as_ref().unwrap().contains("privileges"), "{a} -> {b}");
        let v = steps_sql(&steps);
        assert!(pos(&v, "DROP FUNCTION") < pos(&v, "CREATE OR REPLACE FUNCTION"), "{a} -> {b}: {v:?}");
    }
    // Only the body changes, or the same signature written another way: replaced in place.
    for (a, b) in [
        ("a int) RETURNS int", "a integer) RETURNS integer"),
        ("a int) RETURNS numeric", "a int) RETURNS numeric(10,2)"),
        ("a int) RETURNS public.mood", "a int) RETURNS mood"),
        ("int) RETURNS int", "a int) RETURNS int"),
        ("a int, OUT b int)", "a int, OUT c int) RETURNS int"),
        ("a int, OUT b int, OUT c int)", "a int, OUT b int, OUT c int) RETURNS record"),
        ("a int) RETURNS TABLE (x int)", "a int) RETURNS TABLE (x int)"),
        ("a int) RETURNS s.t.c%TYPE", "a int) RETURNS int"),
        ("a int) RETURNS int", "a int DEFAULT 1) RETURNS int"),
    ] {
        let v = mig(&f(a), &other_body(b));
        assert_eq!(v.len(), 1, "{a} -> {b}: {v:?}");
        assert!(v[0].starts_with("CREATE OR REPLACE FUNCTION"), "{v:?}");
    }
}

#[test]
fn function_in_use_with_a_new_signature_is_left_to_the_user() {
    let f = |t: &str| format!("CREATE OR REPLACE FUNCTION s.f(a int) RETURNS {t} LANGUAGE sql AS 'select 1';");
    for used in [
        "CREATE TABLE s.t (id int DEFAULT s.f(1));",
        "CREATE TABLE s.t (id int CHECK (s.f(id) > 0));",
        "CREATE TABLE s.t (id int);\nCREATE INDEX i ON s.t (s.f(id));",
        // The view could be created again, the default could not.
        "CREATE VIEW s.v AS SELECT s.f(1) AS x;\nCREATE TABLE s.t (id int DEFAULT s.f(1));",
    ] {
        let (steps, ex) = mig_full(&format!("{}\n{used}", f("int")), &format!("{}\n{used}", f("bigint")), &Renames::default(), &PlanOptions::default());
        assert!(steps.is_empty(), "{used}: {:?}", steps_sql(&steps));
        assert_eq!(ex.len(), 1, "{used}");
        assert_eq!(ex[0].0, "function:s.f");
        assert!(ex[0].1.contains("by hand"), "{}", ex[0].1);
    }
    // Other functions with a similar name do not count; a view that goes away does not either.
    for free in ["CREATE TABLE s.t (id int DEFAULT s.ff(1));", "CREATE TABLE s.t (id int DEFAULT other.f(1));"] {
        let (_, ex) = mig_full(&format!("{}\n{free}", f("int")), &format!("{}\n{free}", f("bigint")), &Renames::default(), &PlanOptions::default());
        assert!(ex.is_empty(), "{free}: {ex:?}");
    }
    // A view that stays is created again around the function.
    let view = "CREATE VIEW s.v AS SELECT s.f(1) AS x;";
    let v = mig(&format!("{}\n{view}", f("int")), &format!("{}\n{view}", f("bigint")));
    assert!(pos(&v, "DROP VIEW") < pos(&v, "DROP FUNCTION") && pos(&v, "CREATE OR REPLACE FUNCTION") < pos(&v, "CREATE VIEW"), "{v:?}");
    let v = mig(&format!("{}\nCREATE VIEW s.v AS SELECT s.f(1) AS x;", f("int")), &f("bigint"));
    assert!(pos(&v, "DROP VIEW") < pos(&v, "DROP FUNCTION"), "{v:?}");
}

#[test]
fn triggers_types_sequences_extensions_schemas() {
    let a = "CREATE TABLE s.t (id int);\nCREATE FUNCTION s.tr() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';\nCREATE TRIGGER trg BEFORE INSERT ON s.t FOR EACH ROW EXECUTE FUNCTION s.tr();\nCREATE TRIGGER \"Odd\" BEFORE UPDATE ON s.t FOR EACH ROW EXECUTE FUNCTION s.tr();\n\
             CREATE TYPE s.mood AS ENUM ('a');\nCREATE DOMAIN s.dm AS int;\nCREATE SEQUENCE s.sq;\nCREATE EXTENSION pg_trgm;\nCREATE SCHEMA zz;\nCREATE SCHEMA yy;\nCREATE SEQUENCE s.gone_sq;\nCREATE TYPE s.gone_t AS ENUM ('x');";
    let b = "CREATE TABLE s.t (id int);\nCREATE FUNCTION s.tr() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';\nCREATE TRIGGER trg AFTER INSERT ON s.t FOR EACH ROW EXECUTE FUNCTION s.tr();\n\
             CREATE TYPE s.mood AS ENUM ('a', 'b');\nCREATE DOMAIN s.dm AS bigint;\nCREATE SEQUENCE s.sq INCREMENT 2;\nCREATE EXTENSION pg_trgm VERSION '1.0';\nCREATE SCHEMA yy AUTHORIZATION me;\nCREATE SCHEMA nn;";
    let (steps, ex) = mig_full(a, b, &Renames::default(), &PlanOptions::default());
    assert!(ex.is_empty());
    let v = steps_sql(&steps);
    // Both triggers of the table are dropped (changed group); the ones of b are created again.
    assert!(v.contains(&"DROP TRIGGER trg ON s.t;".to_string()) && v.contains(&"DROP TRIGGER \"Odd\" ON s.t;".to_string()));
    // Changed objects are dropped before they are created again; the new ones are never dropped.
    for (d, c) in [("DROP DOMAIN s.dm", "CREATE DOMAIN s.dm"), ("DROP EXTENSION pg_trgm", "CREATE EXTENSION pg_trgm"), ("DROP SCHEMA yy", "CREATE SCHEMA yy"), ("DROP TRIGGER trg", "CREATE TRIGGER trg")] {
        assert!(pos(&v, d) < pos(&v, c), "{d} before {c}: {v:#?}");
    }
    // An enum with a value more and a changed sequence are altered, never dropped.
    assert!(v.contains(&"ALTER TYPE s.mood ADD VALUE 'b';".to_string()) && v.contains(&"ALTER SEQUENCE s.sq INCREMENT BY 2;".to_string()), "{v:#?}");
    assert!(!v.iter().any(|s| s.contains("TYPE s.mood;") || s.contains("CREATE TYPE s.mood") || s.contains("SEQUENCE s.sq;") || s.starts_with("CREATE SEQUENCE s.sq")), "{v:#?}");
    // Removed ones: after the tables; type, sequence, domain are destructive; extension and schema are not.
    for d in ["DROP SEQUENCE s.gone_sq;", "DROP TYPE s.gone_t;", "DROP SCHEMA zz;"] {
        assert!(v.contains(&d.to_string()), "{d}");
    }
    assert!(steps.iter().filter(|s| s.sql.starts_with("DROP SEQUENCE") || s.sql.starts_with("DROP TYPE") || s.sql.starts_with("DROP DOMAIN")).all(|s| s.destructive && s.note.is_some()));
    // Removed objects are always confirmed; dropped only to be created again, not.
    assert!(find(&steps, "DROP SCHEMA zz").destructive);
    assert!(steps.iter().filter(|s| s.sql.starts_with("DROP SCHEMA yy") || s.sql.starts_with("DROP EXTENSION") || s.sql.starts_with("DROP TRIGGER")).all(|s| !s.destructive));
    assert!(v.contains(&"CREATE SCHEMA nn;".to_string()));
    // Creation order of the early objects: extension, schema, type.
    assert!(pos(&v, "CREATE EXTENSION") < pos(&v, "CREATE SCHEMA yy") && pos(&v, "CREATE SCHEMA yy") < pos(&v, "CREATE DOMAIN"));
    // A removed trigger is dropped; its drop comes before view drops.
    let v = mig("CREATE TABLE s.t (id int);\nCREATE FUNCTION s.tr() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';\nCREATE TRIGGER trg BEFORE INSERT ON s.t FOR EACH ROW EXECUTE FUNCTION s.tr();", "CREATE TABLE s.t (id int);\nCREATE FUNCTION s.tr() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';");
    assert_eq!(v, ["DROP TRIGGER trg ON s.t;"]);
    // A removed composite type and a removed domain.
    assert_eq!(mig("CREATE DOMAIN s.d AS int;", ""), ["DROP DOMAIN s.d;"]);
    assert_eq!(mig("CREATE TYPE s.c AS (a int);", ""), ["DROP TYPE s.c;"]);
}

#[test]
fn enum_values_are_added_in_place() {
    let e = |v: &str| format!("CREATE TYPE s.m AS ENUM ({v});\nCREATE TABLE s.t (m s.m);");
    let add = |a: &str, b: &str| mig(&e(a), &e(b));
    assert_eq!(add("'b', 'd'", "'b', 'd', 'e'"), ["ALTER TYPE s.m ADD VALUE 'e';"]);
    assert_eq!(add("'b', 'd'", "'a', 'b', 'c', 'd'"), ["ALTER TYPE s.m ADD VALUE 'a' BEFORE 'b';", "ALTER TYPE s.m ADD VALUE 'c' AFTER 'b';"]);
    assert_eq!(add("", "'it''s', 'z'"), ["ALTER TYPE s.m ADD VALUE 'it''s';", "ALTER TYPE s.m ADD VALUE 'z';"]);
}

#[test]
fn a_type_in_use_that_needs_a_drop_is_left_to_the_user() {
    let used = "CREATE TABLE s.t (m s.m);";
    let not_in_use = "CREATE TABLE s.t (m int);";
    for (a, b) in [
        ("CREATE TYPE s.m AS ENUM ('a', 'b')", "CREATE TYPE s.m AS ENUM ('a')"),
        ("CREATE TYPE s.m AS ENUM ('a', 'b')", "CREATE TYPE s.m AS ENUM ('b', 'a')"),
        ("CREATE DOMAIN s.m AS int", "CREATE DOMAIN s.m AS bigint"),
        ("CREATE TYPE s.m AS (a int)", "CREATE TYPE s.m AS (a bigint)"),
    ] {
        let (steps, ex) = mig_full(&format!("{a};\n{used}"), &format!("{b};\n{used}"), &Renames::default(), &PlanOptions::default());
        assert!(steps.is_empty(), "{a} -> {b}: {:?}", steps_sql(&steps));
        assert_eq!(ex.len(), 1);
        assert!(ex[0].0 == "type:s.m" && ex[0].1.contains("by hand"), "{ex:?}");
        // Nothing uses it: dropped and created again.
        let v = mig(&format!("{a};\n{not_in_use}"), &format!("{b};\n{not_in_use}"));
        assert!(v.len() == 2 && v[0].starts_with("DROP ") && v[1].starts_with("CREATE "), "{v:?}");
    }
    // Arrays, another type and a function use it too.
    for user in ["CREATE TABLE s.t (m s.m[]);", "CREATE TYPE s.c AS (x s.m);", "CREATE FUNCTION s.f(a s.m) RETURNS int LANGUAGE sql AS 'select 1';"] {
        let (_, ex) = mig_full(&format!("CREATE DOMAIN s.m AS int;\n{user}"), &format!("CREATE DOMAIN s.m AS bigint;\n{user}"), &Renames::default(), &PlanOptions::default());
        assert_eq!(ex.len(), 1, "{user}");
    }
}

#[test]
fn a_change_that_uses_an_added_enum_value_waits_for_the_next_apply() {
    let a = "CREATE TYPE s.m AS ENUM ('a');\nCREATE TABLE s.t (m s.m, n s.m, x text);";
    let b = "CREATE TYPE s.m AS ENUM ('a', 'c');\nCREATE TABLE s.t (m s.m DEFAULT 'c', n s.m DEFAULT 'a', x text DEFAULT 'c');\nCREATE TABLE s.u (m s.m DEFAULT 'c');\nCREATE VIEW s.v AS SELECT m FROM s.t WHERE m = 'c';";
    let (steps, ex) = mig_full(a, b, &Renames::default(), &PlanOptions::default());
    let v = steps_sql(&steps);
    assert_eq!(v, ["ALTER TYPE s.m ADD VALUE 'c';", "ALTER TABLE s.t ALTER COLUMN n SET DEFAULT 'a';", "ALTER TABLE s.t ALTER COLUMN x SET DEFAULT 'c';"]);
    let ids: Vec<&str> = ex.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids.len(), 3, "{ex:?}");
    assert!(ex.iter().all(|(_, why)| why.contains("'c'") && why.contains("s.m")), "{ex:?}");
}

#[test]
fn sequences_are_altered() {
    let s = |o: &str| format!("CREATE SEQUENCE s.q {o};");
    let alter = |a: &str, b: &str| mig(&s(a), &s(b));
    // Narrower bounds: with a current value outside them the sequence restarts.
    let narrowed = |options: &str, min: i64, max: i64, start: i64| format!("DO $open_schema$ BEGIN\n  IF (SELECT last_value NOT BETWEEN {min} AND {max} FROM s.q) THEN\n    ALTER SEQUENCE s.q {options} RESTART WITH {start};\n  ELSE\n    ALTER SEQUENCE s.q {options};\n  END IF;\nEND $open_schema$;");
    assert_eq!(alter("", "INCREMENT BY 2"), ["ALTER SEQUENCE s.q INCREMENT BY 2;"]);
    assert_eq!(alter("INCREMENT BY 2 CACHE 5 CYCLE", ""), ["ALTER SEQUENCE s.q INCREMENT BY 1 CACHE 1 NO CYCLE;"]);
    assert_eq!(alter("", "MINVALUE 5 MAXVALUE 90 START WITH 7 CYCLE"), [narrowed("MINVALUE 5 MAXVALUE 90 START WITH 7 CYCLE", 5, 90, 7)]);
    assert_eq!(alter("MINVALUE 5 MAXVALUE 90", ""), ["ALTER SEQUENCE s.q NO MINVALUE NO MAXVALUE START WITH 1;"]);
    assert_eq!(alter("AS integer", "AS bigint"), ["ALTER SEQUENCE s.q AS bigint NO MAXVALUE;"]);
    assert_eq!(alter("", "AS smallint"), [narrowed("AS smallint NO MAXVALUE", 1, 32767, 1)]);
    assert_eq!(alter("", "INCREMENT BY -1"), [narrowed("INCREMENT BY -1 NO MINVALUE NO MAXVALUE START WITH -1", i64::MIN, -1, -1)]);
    assert_eq!(alter("", "OWNED BY s.t.id"), ["ALTER SEQUENCE s.q OWNED BY s.t.id;"]);
    assert_eq!(alter("OWNED BY s.t.id", ""), ["ALTER SEQUENCE s.q OWNED BY NONE;"]);
    // The same sequence written out in full, as the database prints it: nothing to do.
    assert!(alter("AS bigint INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 START WITH 1 CACHE 1", "").is_empty());
}

#[test]
fn new_objects_after_their_dependencies() {
    let v = mig("", "CREATE EXTENSION hstore;\nCREATE SCHEMA nn;\nCREATE TYPE nn.mood AS ENUM ('a');\nCREATE SEQUENCE nn.sq;\nCREATE FUNCTION nn.f() RETURNS int LANGUAGE sql AS 'select 1';\nCREATE TABLE nn.t (id int DEFAULT nn.f());\nCREATE VIEW nn.v AS SELECT 1 AS x;\nCREATE TABLE other.o (id int);\nCREATE TRIGGER trg BEFORE INSERT ON nn.t FOR EACH ROW EXECUTE FUNCTION nn.f();");
    let at = |p: &str| pos(&v, p);
    assert!(at("CREATE EXTENSION") < at("CREATE SCHEMA nn") && at("CREATE SCHEMA nn") < at("CREATE TYPE") && at("CREATE TYPE") < at("CREATE SEQUENCE") && at("CREATE SEQUENCE") < at("CREATE FUNCTION"));
    assert!(at("CREATE FUNCTION") < at("CREATE TABLE nn.t") && at("CREATE TABLE nn.t") < at("CREATE VIEW") && at("CREATE VIEW") < at("CREATE TRIGGER"));
    assert!(v.contains(&"CREATE SCHEMA IF NOT EXISTS other;".to_string()), "schema of a table not declared");
    assert!(!v.iter().any(|s| s.contains("IF NOT EXISTS nn")), "declared schema is created by its own statement");
    // A table in a schema the database has (through another table): no CREATE SCHEMA.
    assert!(!mig("CREATE TABLE s.a (id int);", "CREATE TABLE s.a (id int);\nCREATE TABLE s.b (id int);").iter().any(|s| s.contains("SCHEMA")));
}

#[test]
fn opaque_tables_are_never_dropped_to_be_changed() {
    // An unlogged table is not modeled: a change is left to the user, never DROP + CREATE.
    let a = "CREATE UNLOGGED TABLE s.u (id int);";
    let (steps, ex) = mig_full(a, "CREATE UNLOGGED TABLE s.u (id bigint);", &Renames::default(), &PlanOptions::default());
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(ex, [("table-text:s.u".to_string(), "Table s.u is not modelled: apply the change by hand".to_string())]);
    // Removed: dropped, confirmed.
    let (steps, _) = mig_full(a, "", &Renames::default(), &PlanOptions::default());
    assert!(find(&steps, "DROP TABLE s.u").destructive);
}

// ---------------------------------------------------------------- plan(, None).unwrap() glue, script()

fn opts(ds: &Datasource) -> CompareOptions<'_> {
    CompareOptions { ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() }
}

fn run_plan(p: &str, d: &str, b: Option<(&str, &str)>, select: &[&str], o: &CompareOptions, po: &PlanOptions) -> (Comparison, Plan) {
    let (ps, dbs) = (sch(p), sch(d));
    let base = b.map(|(x, y)| Baseline { project: open_schema_core::compare::prepare_project(&sch(x), o), db: open_schema_core::compare::prepare_db(&sch(y), o) });
    let cmp = compare(&ps, &dbs, base.as_ref(), o);
    let sel: Vec<String> = select.iter().map(|s| s.to_string()).collect();
    let plan = plan(&ps, &dbs, &cmp, &sel, po, o, None).unwrap();
    (cmp, plan)
}

fn all_ids(c: &Comparison) -> Vec<String> {
    c.changes.iter().map(|c| c.id.clone()).collect()
}

fn plan_all(p: &str, d: &str, b: Option<(&str, &str)>, o: &CompareOptions) -> Plan {
    let cmp = compare(&sch(p), &sch(d), b.map(|(x, y)| Baseline { project: open_schema_core::compare::prepare_project(&sch(x), o), db: open_schema_core::compare::prepare_db(&sch(y), o) }).as_ref(), o);
    let ids = all_ids(&cmp);
    plan(&sch(p), &sch(d), &cmp, &ids, &PlanOptions::default(), o, None).unwrap()
}

#[test]
fn plan_applies_chosen_project_items() {
    let d = ds("  role_map:\n    app: real_app\n");
    let o = opts(&d);
    let p = "CREATE TABLE s.t (id int, a text, b int);\nALTER TABLE s.t OWNER TO app;\nGRANT SELECT ON s.t TO app;\nCREATE TABLE s.n (id int);\nCREATE VIEW s.v AS SELECT 1 AS x;";
    let db = "CREATE TABLE s.t (id int, a text);\nALTER TABLE s.t OWNER TO real_other;\nGRANT SELECT ON s.t TO real_other;\nCREATE VIEW s.v AS SELECT 2 AS x;\nCREATE TABLE s.extra (id int, z date);";
    let (cmp, pl) = run_plan(p, db, None, &["column:s.t.b", "props:s.t", "grants:s.t", "table:s.n", "view:s.v"], &o, &PlanOptions::default());
    assert_eq!(all_ids(&cmp), ["column:s.t.b", "grants:s.t", "props:s.t", "table:s.extra", "table:s.n", "view:s.v"]);
    assert!(pl.excluded.is_empty(), "{:?}", pl.excluded);
    let v = steps_sql(&pl.steps);
    assert!(v.contains(&"ALTER TABLE s.t ADD COLUMN b integer;".to_string()));
    assert!(v.contains(&"ALTER TABLE s.t OWNER TO real_app;".to_string()), "{v:?}");
    assert!(v.contains(&"GRANT SELECT ON TABLE s.t TO real_app;".to_string()));
    assert!(v.contains(&"REVOKE SELECT ON TABLE s.t FROM real_other;".to_string()));
    assert!(v.iter().any(|s| s.starts_with("CREATE TABLE s.n")));
    assert!(v.contains(&"DROP VIEW s.v;".to_string()) && v.contains(&"CREATE VIEW s.v AS SELECT 1 AS x;".to_string()));
    assert!(!v.iter().any(|s| s.contains("extra")), "not chosen: untouched");
    // Nothing selected: empty plan, no SET.
    let (_, pl) = run_plan(p, db, None, &[], &o, &PlanOptions::default());
    assert!(pl.steps.is_empty() && pl.excluded.is_empty());
    // A two-way item for a table only in the database drops it when chosen.
    let (_, pl) = run_plan(p, db, None, &["table:s.extra"], &o, &PlanOptions::default());
    assert!(steps_sql(&pl.steps).contains(&"DROP TABLE s.extra;".to_string()));
}

#[test]
fn plan_excludes_db_side_proposed_and_blocked_items() {
    let d = ds("");
    let mut o = opts(&d);
    o.lint_errors.insert(q("s", "bad"));
    let p = "CREATE TABLE s.a (id int, x text);\nCREATE TABLE s.t (id int);\nCREATE TABLE s.bad (id int);\nCREATE TABLE s.k (id int, c int);";
    let db = "CREATE TABLE s.b (id int, x text);\nCREATE TABLE s.t (id int, n date);\nCREATE TABLE s.k (id int);";
    let base = (p, db);
    let cmp = compare(&sch(p), &sch(db), None, &o);
    let ids = all_ids(&cmp);
    assert!(ids.contains(&"table:s.b".to_string()) && ids.contains(&"table:s.bad".to_string()));
    let pl = plan(&sch(p), &sch(db), &cmp, &ids, &PlanOptions::default(), &o, None).unwrap();
    let why = |id: &str| pl.excluded.iter().find(|(i, _)| i == id).map(|(_, w)| w.as_str());
    assert!(why("table:s.bad").unwrap().contains("Lint"));
    assert!(why("table:s.b").unwrap().contains("Synchronize"), "guessed rename");
    // Db-side with a baseline.
    let o2 = opts(&d);
    let cmp = compare(&sch(p), &sch(db), Some(&Baseline { project: open_schema_core::compare::prepare_project(&sch(base.0), &o2), db: open_schema_core::compare::prepare_db(&sch(base.0), &o2) }), &o2);
    let n = cmp.changes.iter().find(|c| c.id == "column:s.t.n").unwrap();
    assert_eq!(n.side, open_schema_core::compare::Side::Db);
    let pl = plan(&sch(p), &sch(db), &cmp, &["column:s.t.n".to_string()], &PlanOptions::default(), &o2, None).unwrap();
    assert!(pl.steps.is_empty());
    assert_eq!(pl.excluded.len(), 1);
}

#[test]
fn plan_declared_renames_and_partial_table_guard() {
    let d = ds("");
    let o = opts(&d);
    let p = "-- @prior old_t\nCREATE TABLE s.new_t (id int, n text,\n  -- @prior old_c\n  new_c int);\nCREATE TABLE s.u (id int,\n  -- @prior a\n  b text);";
    let db = "CREATE TABLE s.old_t (id int, n varchar(3), old_c int);\nCREATE TABLE s.u (id int, a text);";
    let cmp = compare(&sch(p), &sch(db), None, &o);
    assert_eq!(all_ids(&cmp), ["column:s.new_t.n", "column:s.new_t.new_c", "column:s.u.b", "table:s.new_t"]);
    let pl = plan(&sch(p), &sch(db), &cmp, &all_ids(&cmp), &PlanOptions::default(), &o, None).unwrap();
    assert!(pl.excluded.is_empty(), "{:?}", pl.excluded);
    let v = steps_sql(&pl.steps);
    assert_eq!(&v[..3], ["ALTER TABLE s.old_t RENAME TO new_t;", "ALTER TABLE s.new_t RENAME COLUMN old_c TO new_c;", "ALTER TABLE s.u RENAME COLUMN a TO b;"]);
    assert!(v.contains(&"ALTER TABLE s.new_t ALTER COLUMN n TYPE text USING n::text;".to_string()), "{v:?}");
    assert_eq!(v.len(), 4, "{v:#?}");
    // Only the rename: the table keeps the database definition (no column change).
    let pl = plan(&sch(p), &sch(db), &cmp, &["table:s.new_t".to_string()], &PlanOptions::default(), &o, None).unwrap();
    assert_eq!(steps_sql(&pl.steps), ["ALTER TABLE s.old_t RENAME TO new_t;"]);
    // A column of a renamed table without choosing the rename: excluded (it would be a partial table).
    let pl = plan(&sch(p), &sch(db), &cmp, &["column:s.new_t.n".to_string()], &PlanOptions::default(), &o, None).unwrap();
    assert!(pl.steps.is_empty());
    assert_eq!(pl.excluded[0].0, "column:s.new_t.n");
    assert!(pl.excluded[0].1.contains("s.new_t"));
    // A column rename alone.
    let pl = plan(&sch(p), &sch(db), &cmp, &["column:s.u.b".to_string()], &PlanOptions::default(), &o, None).unwrap();
    assert_eq!(steps_sql(&pl.steps), ["ALTER TABLE s.u RENAME COLUMN a TO b;"]);
}

#[test]
fn plan_ignore_owner_keeps_the_database_owner() {
    let d = ds("  ignore_owner: true\n");
    let o = opts(&d);
    // Comment chosen, owner differs: owner untouched.
    let p = "CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO alice;\nCOMMENT ON TABLE s.t IS 'x';\nCREATE TABLE s.n (id int);\nALTER TABLE s.n OWNER TO alice;";
    let db = "CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO bob;";
    let pl = plan_all(p, db, None, &o);
    let v = steps_sql(&pl.steps);
    assert!(v.contains(&"COMMENT ON TABLE s.t IS 'x';".to_string()));
    assert!(!v.iter().any(|s| s.contains("OWNER")), "{v:?}");
    // Props chosen where the Project states no owner: the database owner stays.
    let d2 = ds("");
    let o2 = opts(&d2);
    let pl = plan_all("CREATE TABLE s.t (id int);\nCOMMENT ON TABLE s.t IS 'x';", db, None, &o2);
    assert_eq!(steps_sql(&pl.steps), ["COMMENT ON TABLE s.t IS 'x';"]);
}

#[test]
fn plan_opaque_that_cannot_be_dropped_is_excluded() {
    let d = ds("");
    let o = opts(&d);
    let agg = "CREATE AGGREGATE s.agg (int) (SFUNC = int4pl, STYPE = int4);";
    let pl = plan_all(&agg.replace("int4pl", "int4mul"), agg, None, &o);
    assert_eq!(pl.excluded.len(), 1);
    assert!(pl.excluded[0].1.contains("by hand"));
}

#[test]
fn script_with_and_without_transaction() {
    let mut steps = steps_sql_full("CREATE TABLE s.t (a int);\nCREATE INDEX i ON s.t (a);\nCREATE TABLE s.gone (x int);", "CREATE TABLE s.t (a int, b varchar(3));\nCREATE INDEX i2 ON s.t (a);");
    steps.steps.push(Step { sql: "SELECT 1;".into(), item: None, destructive: true, note: Some("multi\nline".into()), phase: Phase::After, restores: false, impact: None });
    let o = PlanOptions { concurrently: true, ..PlanOptions::default() };
    let s = script(&steps, "header text", &o);
    assert!(s.starts_with("-- header text\nBEGIN;\n"));
    let (begin, commit) = (s.find("BEGIN;").unwrap(), s.find("COMMIT;").unwrap());
    assert!(begin < s.find("ALTER TABLE s.t ADD COLUMN b").unwrap() && s.find("ALTER TABLE s.t ADD COLUMN b").unwrap() < commit);
    assert!(s.find("SELECT 1;").unwrap() > commit, "non transactional steps after COMMIT");
    assert!(s.contains("-- DESTRUCTIVE: multi line\nSELECT 1;"), "{s}");
    assert!(s.contains("-- DESTRUCTIVE: Drops the table and all its data\nDROP TABLE s.gone;"));
    assert!(pg_query::parse(&s, 0).unwrap().protobuf.stmts.len() > 5);
    let o = PlanOptions { single_transaction: false, ..o };
    let s = script(&steps, "h", &o);
    assert!(!s.contains("BEGIN") && !s.contains("COMMIT"));
    assert!(s.contains("SET check_function_bodies = false;"));
    // A non-destructive note has no prefix.
    let s = script(&Plan { steps: vec![Step { sql: "X;".into(), item: None, destructive: false, note: Some("n".into()), phase: Phase::Inside, restores: false, impact: None }], ..Plan::default() }, "h", &o);
    assert_eq!(s, "-- h\n\n-- n\nX;\n");
    assert_eq!(script(&Plan::default(), "h", &PlanOptions::default()), "-- h\nBEGIN;\n\nCOMMIT;\n");
}

#[test]
fn script_with_every_phase() {
    let step = |sql: &str, phase: Phase, restores: bool| Step { sql: sql.into(), item: None, destructive: false, note: None, phase, restores, impact: None };
    let p = Plan {
        steps: vec![step("ON;", Phase::After, true), step("A;", Phase::Inside, false), step("OFF;", Phase::Before, false)],
        verifications: vec![Verification { sql: "SELECT 0;".into(), what: "rows\nof t".into(), message: "{n}".into() }],
        backup: true,
        ..Plan::default()
    };
    let check = "-- VERIFICATION: rows of t. It must give 0";
    let whole = format!("-- h\n-- First of all make a copy of the database\n\nOFF;\nBEGIN;\n\nA;\n\n{check}, otherwise ROLLBACK in place of COMMIT\nSELECT 0;\n\nCOMMIT;\n\n-- To run also when something before it fails\nON;\n");
    assert_eq!(script(&p, "h", &PlanOptions::default()), whole);
    let apart = script(&p, "h", &PlanOptions { single_transaction: false, ..PlanOptions::default() });
    assert!(apart.contains(&format!("A;\n\n{check}\nSELECT 0;\n\n-- To run")) && !apart.contains("COMMIT"), "{apart}");
}

fn steps_sql_full(a: &str, b: &str) -> Plan {
    let (steps, excluded) = mig_full(a, b, &Renames::default(), &PlanOptions { concurrently: true, ..PlanOptions::default() });
    Plan { steps, excluded, ..Plan::default() }
}

#[test]
fn migrate_of_equal_schemas_is_empty() {
    let s = "CREATE TABLE s.t (id int PRIMARY KEY, a text DEFAULT 'x', b int GENERATED ALWAYS AS (id) STORED);\nCREATE INDEX i ON s.t (a);\nCOMMENT ON TABLE s.t IS 'c';\nALTER TABLE s.t OWNER TO o;\nGRANT SELECT ON s.t TO a;\nCREATE VIEW s.v AS SELECT id FROM s.t;\nCREATE FUNCTION s.f() RETURNS int LANGUAGE sql AS 'select 1';\nCREATE TYPE s.m AS ENUM ('a');\nCREATE SEQUENCE s.sq;\nCREATE EXTENSION pg_trgm;\nCREATE SCHEMA s;";
    let (steps, ex) = mig_full(s, s, &Renames::default(), &PlanOptions::default());
    assert!(steps.is_empty() && ex.is_empty(), "{steps:?}");
}

// ---------------------------------------------------------------- hostile identifiers

const HOSTILE: &str = "x\"; DROP TABLE victim; --";

fn qi(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// One statement per step, and none of them drops `victim`.
fn assert_safe(steps: &[Step]) {
    for s in steps {
        let r = pg_query::parse(&s.sql, 0).unwrap_or_else(|e| panic!("{e}\n{}", s.sql));
        assert_eq!(r.protobuf.stmts.len(), 1, "stray statement in: {}", s.sql);
        let json = serde_json::to_string(&r.protobuf).unwrap();
        assert!(!json.contains("\"sval\":\"victim\"") && !json.contains("\"relname\":\"victim\""), "{}", s.sql);
        if let Some(i) = &s.impact {
            let r = pg_query::parse(&i.sql, 0).unwrap_or_else(|e| panic!("{e}\n{}", i.sql));
            assert_eq!(r.protobuf.stmts.len(), 1, "{}", i.sql);
        }
    }
}

fn hostile_schema(variant: u8) -> String {
    let (sc, t, c, i, r) = (qi(HOSTILE), qi(&format!("t{HOSTILE}")), qi(&format!("c{HOSTILE}")), qi(&format!("i{HOSTILE}")), qi(&format!("r{HOSTILE}")));
    let (ty, def) = if variant == 0 { ("integer", "1") } else { ("varchar(5)", "'a''; DROP TABLE victim; --'") };
    format!(
        "CREATE SCHEMA {sc};\nCREATE TABLE {sc}.{t} ({c} {ty} DEFAULT {def}, {oc} text{extra}, CONSTRAINT {ck} CHECK ({c} IS NOT NULL), CONSTRAINT {pk} PRIMARY KEY ({c}));\n\
         CREATE INDEX {i} ON {sc}.{t} ({c});\nCOMMENT ON TABLE {sc}.{t} IS 'it''s''; DROP TABLE victim; --';\nCOMMENT ON COLUMN {sc}.{t}.{c} IS '{HOSTILE}';\n\
         ALTER TABLE {sc}.{t} OWNER TO {r};\nGRANT SELECT ON {sc}.{t} TO {r};\n\
         ALTER TABLE {sc}.{t} ADD CONSTRAINT {fk} FOREIGN KEY ({c}) REFERENCES {sc}.{t} ({c});\n",
        oc = qi(&format!("o{HOSTILE}")),
        extra = if variant == 0 { "" } else { " COLLATE \"C\" NOT NULL" },
        ck = qi(&format!("ck{HOSTILE}")),
        pk = qi(&format!("pk{HOSTILE}")),
        fk = qi(&format!("fk{variant}{HOSTILE}")),
    )
}

#[test]
fn hostile_names_are_always_quoted() {
    let roles = |r: &str| format!("map_{r}");
    let (a, b) = (hostile_schema(0), hostile_schema(1));
    let o = PlanOptions { concurrently: true, not_valid: true, single_transaction: true, whole_objects: false, backup: true };
    for (from, to) in [("", a.as_str()), (a.as_str(), ""), (a.as_str(), b.as_str()), (b.as_str(), a.as_str())] {
        let (steps, _) = migrate(&sch(from), &sch(to), &Renames::default(), &o, &roles);
        assert!(!steps.is_empty());
        assert_safe(&steps);
        let (steps, _) = migrate(&sch(from), &sch(to), &Renames::default(), &PlanOptions::default(), &|r| r.to_string());
        assert_safe(&steps);
        // The whole script too: the hostile text stays inside comments, quotes and literals.
        let script = script(&Plan { steps, ..Plan::default() }, "h", &PlanOptions::default());
        let r = pg_query::parse(&script, 0).unwrap();
        assert!(!serde_json::to_string(&r.protobuf).unwrap().contains("\"sval\":\"victim\""));
    }
    // Renames.
    let rn = Renames { tables: vec![(q("s", HOSTILE), q("s", &format!("n{HOSTILE}")))], columns: vec![(q("s", &format!("n{HOSTILE}")), HOSTILE.into(), format!("c{HOSTILE}"))] };
    let from = format!("CREATE TABLE s.{} ({} int);", qi(HOSTILE), qi(HOSTILE));
    let to = format!("CREATE TABLE s.{} ({} int);", qi(&format!("n{HOSTILE}")), qi(&format!("c{HOSTILE}")));
    let (steps, _) = migrate(&sch(&from), &sch(&to), &rn, &PlanOptions::default(), &plain);
    assert_eq!(steps.len(), 3);
    assert_safe(&steps);
    // Hostile objects kept as text: DROP statements quote what they take from the name.
    let objs = format!("CREATE VIEW {sc}.{v} AS SELECT 1 AS x;\nCREATE SEQUENCE {sc}.{s};\nCREATE TYPE {sc}.{t} AS ENUM ('a');\nCREATE SCHEMA {sc};\nCREATE FUNCTION {sc}.{f}(a int) RETURNS int LANGUAGE sql AS 'select 1';", sc = qi(HOSTILE), v = qi(&format!("v{HOSTILE}")), s = qi(&format!("s{HOSTILE}")), t = qi(&format!("t{HOSTILE}")), f = qi(&format!("f{HOSTILE}")));
    let (steps, _) = migrate(&sch(&objs), &sch(""), &Renames::default(), &PlanOptions::default(), &plain);
    assert!(steps.len() >= 6);
    assert_safe(&steps);
    let ext = format!("CREATE EXTENSION {};", qi(HOSTILE));
    let (steps, _) = migrate(&sch(&ext), &sch(""), &Renames::default(), &PlanOptions::default(), &plain);
    assert_eq!(steps.len(), 2);
    assert_safe(&steps);
    let trig = |when: &str| format!("CREATE TABLE s.t (id int);\nCREATE FUNCTION s.f() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';\nCREATE TRIGGER {} {when} INSERT ON s.t FOR EACH ROW EXECUTE FUNCTION s.f();", qi(HOSTILE));
    let (steps, _) = migrate(&sch(&trig("BEFORE")), &sch(&trig("AFTER")), &Renames::default(), &PlanOptions::default(), &plain);
    assert_eq!(steps.len(), 3);
    assert_safe(&steps);
}

#[test]
fn script_header_and_notes_cannot_break_out_of_their_comment() {
    let hostile = "h\nDROP TABLE victim;\rDROP TABLE victim; --";
    let step = Step { sql: "SELECT 1;".into(), item: None, destructive: true, note: Some(hostile.into()), phase: Phase::Inside, restores: false, impact: None };
    let s = script(&Plan { steps: vec![step], ..Plan::default() }, hostile, &PlanOptions::default());
    let r = pg_query::parse(&s, 0).unwrap();
    assert!(!serde_json::to_string(&r.protobuf).unwrap().contains("victim"), "{s:?}");
}

// ---------------------------------------------------------------- adversarial review regressions

#[test]
fn new_column_gets_its_comment_and_rebuilt_fks_belong_to_no_item() {
    let v = mig("CREATE TABLE s.t (id int);", "CREATE TABLE s.t (id int, c text);\nCOMMENT ON COLUMN s.t.c IS 'nota';");
    assert_eq!(v, ["ALTER TABLE s.t ADD COLUMN c text;", "COMMENT ON COLUMN s.t.c IS 'nota';"]);
    let (steps, _) = mig_full(
        "CREATE TABLE s.p (id int, CONSTRAINT p_pkey PRIMARY KEY (id));\nCREATE TABLE s.c (p int, CONSTRAINT c_p_fkey FOREIGN KEY (p) REFERENCES s.p (id));",
        "CREATE TABLE s.p (id int, CONSTRAINT p_pk PRIMARY KEY (id));\nCREATE TABLE s.c (p int, CONSTRAINT c_p_fkey FOREIGN KEY (p) REFERENCES s.p (id));",
        &Renames::default(),
        &PlanOptions::default(),
    );
    assert!(steps.iter().filter(|s| s.sql.contains("c_p_fkey")).all(|s| s.item.is_none()), "{steps:?}");
    // Removing an index, a constraint or a foreign key is confirmed like a destructive step.
    let (steps, _) = mig_full("CREATE TABLE s.t (id int, CONSTRAINT k UNIQUE (id));\nCREATE INDEX i ON s.t (id);", "CREATE TABLE s.t (id int);", &Renames::default(), &PlanOptions::default());
    assert!(find(&steps, "DROP INDEX").destructive && find(&steps, "ALTER TABLE s.t DROP CONSTRAINT k").destructive);
}

// ---------------------------------------------------------------- mutation survivors

#[test]
fn views_are_created_after_the_views_they_read() {
    let v = mig("", "CREATE VIEW s.a AS SELECT x FROM s.z;\nCREATE VIEW s.z AS SELECT 1 AS x;\nCREATE TABLE s.t (id int);");
    assert!(pos(&v, "CREATE VIEW s.z") < pos(&v, "CREATE VIEW s.a"), "{v:#?}");
    assert!(pos(&v, "CREATE TABLE s.t") < pos(&v, "CREATE VIEW s.z"));
}

#[test]
fn kept_foreign_key_to_a_dropped_table_belongs_to_no_item() {
    let (steps, _) = mig_full(
        "CREATE TABLE s.a (id int PRIMARY KEY);\nCREATE TABLE s.b (a int, CONSTRAINT f FOREIGN KEY (a) REFERENCES s.a (id));",
        "CREATE TABLE s.b (a int, CONSTRAINT f FOREIGN KEY (a) REFERENCES s.a (id));",
        &Renames::default(),
        &PlanOptions::default(),
    );
    assert_eq!(find(&steps, "ALTER TABLE s.b DROP CONSTRAINT f").item, None);
}

#[test]
fn column_type_and_identity_details() {
    // Same length, other character type: no length check.
    let (steps, _) = col_stmts("c varchar(10)", "c char(10)");
    assert!(steps.iter().all(|s| s.impact.is_none()), "{steps:?}");
    // An identity column whose type changes keeps its identity: no SET GENERATED.
    let (_, v) = col_stmts("id int GENERATED ALWAYS AS IDENTITY", "id bigint GENERATED ALWAYS AS IDENTITY");
    assert!(!v.iter().any(|s| s.contains("SET GENERATED")), "{v:?}");
}

#[test]
fn owners_of_new_tables_follow_ignore_owner() {
    let d = ds("");
    let p = plan_all("CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO app;", "", None, &opts(&d));
    assert!(p.steps.iter().any(|s| s.sql == "ALTER TABLE s.t OWNER TO app;"), "{:?}", p.steps);
    let d = ds("  ignore_owner: true\n");
    let p = plan_all("CREATE TABLE s.t (id int);\nALTER TABLE s.t OWNER TO app;", "", None, &opts(&d));
    assert!(!p.steps.iter().any(|s| s.sql.contains("OWNER TO")));
}

#[test]
fn drop_order_and_existing_schemas() {
    // A schema the database has as an object (no table in it yet): no CREATE SCHEMA for a new table.
    let v = mig("CREATE SCHEMA nn;", "CREATE SCHEMA nn;\nCREATE TABLE nn.t (id int);");
    assert!(!v.iter().any(|s| s.contains("CREATE SCHEMA")), "{v:?}");
    // Removed objects: triggers, then views, then functions, before tables; types after tables.
    let a = "CREATE TABLE s.t (id int);\nCREATE TABLE s.gone (id int);\nCREATE FUNCTION s.a_f() RETURNS trigger LANGUAGE plpgsql AS 'begin return new; end';\n\
             CREATE TRIGGER z_trg BEFORE INSERT ON s.t FOR EACH ROW EXECUTE FUNCTION s.a_f();\nCREATE VIEW s.m_v AS SELECT 1 AS x;\nCREATE TYPE s.b_ty AS ENUM ('x');";
    let v = mig(a, "CREATE TABLE s.t (id int);");
    let at = |p: &str| pos(&v, p);
    assert!(at("DROP TRIGGER") < at("DROP VIEW") && at("DROP VIEW") < at("DROP FUNCTION") && at("DROP FUNCTION") < at("DROP TABLE s.gone") && at("DROP TABLE s.gone") < at("DROP TYPE"), "{v:#?}");
}

#[test]
fn a_schema_the_database_has_is_not_created_again() {
    let v = mig("CREATE SCHEMA nn;", "CREATE TABLE nn.t (id int);");
    assert!(!v.iter().any(|s| s.contains("IF NOT EXISTS nn")), "{v:?}");
}

#[test]
fn what_depends_on_a_waiting_change_waits_too() {
    let k = "CREATE TABLE s.k (m s.m);";
    let a = format!("CREATE TYPE s.m AS ENUM ('a');\n{k}\nCREATE SEQUENCE s.q;\nCREATE TABLE s.t (id int PRIMARY KEY, x int);\nCREATE TABLE s.old (id int);\nCREATE FUNCTION s.f() RETURNS int LANGUAGE sql AS 'select 1';\nCREATE VIEW s.held AS SELECT t.x, s.f() AS y FROM s.t, s.old;");
    let b = format!("CREATE TYPE s.m AS ENUM ('a', 'c');\n{k}\nCREATE SEQUENCE s.q OWNED BY s.u.id;\n\
        CREATE TABLE s.u (id int PRIMARY KEY, m s.m DEFAULT 'c');\n\
        CREATE TABLE s.t (id int PRIMARY KEY, m s.m DEFAULT 'c', u_id int, CONSTRAINT t_u FOREIGN KEY (u_id) REFERENCES s.u, CONSTRAINT t_m CHECK (m IS NOT NULL));\n\
        CREATE INDEX t_i ON s.t (m);\nGRANT SELECT ON TABLE s.u TO r;\n\
        CREATE VIEW s.v AS SELECT * FROM s.t;\nCREATE VIEW s.w AS SELECT x.id FROM s.v x;\n\
        CREATE VIEW s.held AS SELECT m FROM s.t WHERE m = 'c';");
    let (steps, ex) = mig_full(&a, &b, &Renames::default(), &PlanOptions::default());
    assert_eq!(steps_sql(&steps), ["ALTER TYPE s.m ADD VALUE 'c';", "ALTER TABLE s.t ADD COLUMN u_id integer;"], "{ex:#?}");
    let why = |id: &str| ex.iter().find(|(i, _)| i == id).unwrap_or_else(|| panic!("{id}: {ex:#?}")).1.as_str();
    assert!(why("table:s.u").contains("'c'"));
    for (id, on) in [("fk:s.t:t_u", "s.u,"), ("grants:s.u", "s.u,"), ("sequence:s.q", "s.u,"), ("constraint:s.t:t_m", "s.t.m,"), ("index:s.t:t_i", "s.t.m,"), ("view:s.v", "s.t.m,"), ("view:s.w", "s.v,")] {
        assert!(why(id).starts_with("It depends on") && why(id).contains(on), "{id}: {}", why(id));
    }
    // The old view stays, so what it reads stays too: a column, a table and a function.
    for id in ["column:s.t.x", "table:s.old", "function:s.f"] {
        assert!(why(id).starts_with("s.held still uses it"), "{id}: {}", why(id));
    }
}

/// A step that stays although its item waits does not count the item as applied.
#[test]
fn what_runs_of_a_waiting_change_belongs_to_no_item() {
    let a = "CREATE TYPE public.m AS ENUM ('a');\nCREATE TABLE public.k (m public.m);";
    let b = "CREATE TYPE public.m AS ENUM ('a', 'c');\nCREATE TABLE public.k (m public.m);\nCREATE TABLE nn.u (m public.m DEFAULT 'c');";
    let (steps, ex) = mig_full(a, b, &Renames::default(), &PlanOptions::default());
    assert!(ex.iter().any(|(id, _)| id == "table:nn.u"), "{ex:?}");
    assert_eq!(find(&steps, "CREATE SCHEMA").item, None);
}

#[test]
fn an_enum_nothing_uses_is_created_again_when_a_change_would_wait() {
    let a = "CREATE TYPE public.m AS ENUM ('a');";
    let b = "CREATE TYPE public.m AS ENUM ('a', 'c');\nCREATE TABLE public.u (m public.m DEFAULT 'c');";
    let (steps, ex) = mig_full(a, b, &Renames::default(), &PlanOptions::default());
    assert!(ex.is_empty(), "{ex:?}");
    let v = steps_sql(&steps);
    assert!(pos(&v, "DROP TYPE public.m") < pos(&v, "CREATE TYPE public.m") && pos(&v, "CREATE TYPE public.m") < pos(&v, "CREATE TABLE public.u"), "{v:?}");
    assert!(find(&steps, "DROP TYPE").destructive);
    // Nothing would wait: the value is added, nothing is dropped.
    assert_eq!(mig(a, "CREATE TYPE public.m AS ENUM ('a', 'c');"), ["ALTER TYPE public.m ADD VALUE 'c';"]);
    // Something may use it by its bare name: it is not dropped.
    let f = "CREATE FUNCTION public.f(x m) RETURNS int LANGUAGE sql AS 'select 1';";
    let (steps, ex) = mig_full(&format!("{a}\n{f}"), &format!("{b}\n{f}"), &Renames::default(), &PlanOptions::default());
    assert_eq!(steps_sql(&steps), ["ALTER TYPE public.m ADD VALUE 'c';"]);
    assert_eq!(ex.len(), 1, "{ex:?}");
}

#[test]
fn a_trigger_of_a_table_whose_rename_is_not_chosen_is_left_out() {
    let t = |name: &str, when: &str| format!("CREATE TRIGGER trg {when} ON public.{name} FOR EACH ROW EXECUTE FUNCTION public.f();");
    let db = sch(&format!("CREATE TABLE public.old_t (id int); {}", t("old_t", "BEFORE INSERT")));
    let project = sch(&format!("-- @prior old_t\nCREATE TABLE public.new_t (id int); {}", t("new_t", "BEFORE UPDATE")));
    let ds = ds("");
    let co = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    let cmp = compare(&project, &db, None, &co);
    let out = plan(&project, &db, &cmp, &["trigger:public.new_t".to_string()], &PlanOptions::default(), &co, None).unwrap();
    assert!(out.steps.is_empty(), "{:?}", out.steps);
    assert_eq!(out.excluded.len(), 1, "{:?}", out.excluded);
}

#[test]
fn what_uses_a_column_created_again_is_dropped_and_added() {
    let t = |b: &str| {
        format!(
            "CREATE TABLE public.t (id int PRIMARY KEY, a int, b int {b}, CONSTRAINT t_u UNIQUE (b), CONSTRAINT t_c CHECK (b > 0), CONSTRAINT t_a CHECK (a > 0));
             CREATE INDEX t_b ON public.t (b);
             CREATE TABLE public.o (b int, CONSTRAINT o_t FOREIGN KEY (b) REFERENCES public.t (b));"
        )
    };
    let v = mig(&t(""), &t("GENERATED ALWAYS AS (a * 2) STORED"));
    for (before, after) in [("DROP CONSTRAINT o_t", "ADD CONSTRAINT o_t"), ("DROP CONSTRAINT t_u", "ADD CONSTRAINT t_u"), ("DROP CONSTRAINT t_c", "ADD CONSTRAINT t_c"), ("DROP INDEX public.t_b", "CREATE INDEX t_b")] {
        let at = |x: &str| v.iter().position(|s| s.contains(x)).unwrap_or_else(|| panic!("{x} not in {v:#?}"));
        assert!(at(before) < at("DROP COLUMN b") && at("ADD COLUMN b") < at(after), "{v:#?}");
    }
    assert!(!v.iter().any(|s| s.contains("t_a")), "a check over another column stays: {v:#?}");
}

#[test]
fn a_view_comment_follows_its_view_and_a_foreign_key_follows_its_unique_index() {
    let t = |a: &str, b: &str| {
        format!(
            "CREATE TABLE public.t (a {a}, b int {b}); CREATE UNIQUE INDEX t_b ON public.t (b);
             CREATE TABLE public.o (b int, CONSTRAINT o_t FOREIGN KEY (b) REFERENCES public.t (b));
             CREATE VIEW public.v AS SELECT a FROM public.t; COMMENT ON VIEW v IS 'kept';
             COMMENT ON FUNCTION public.f() IS 'not a view';"
        )
    };
    let v = mig(&t("int", ""), &t("bigint", "GENERATED ALWAYS AS (a * 2) STORED"));
    assert!(pos(&v, "ALTER TABLE public.o DROP CONSTRAINT o_t") < pos(&v, "DROP INDEX public.t_b"), "{v:#?}");
    assert!(pos(&v, "CREATE UNIQUE INDEX t_b") < pos(&v, "ALTER TABLE public.o ADD CONSTRAINT o_t"), "{v:#?}");
    assert!(pos(&v, "CREATE VIEW public.v") < pos(&v, "COMMENT ON VIEW v"), "{v:#?}");
    assert!(!v.iter().any(|s| s.contains("ON FUNCTION")), "{v:#?}");
}

#[test]
fn a_view_that_waits_keeps_its_trigger() {
    let t = |values: &str, m: &str| {
        format!(
            "CREATE TYPE public.e AS ENUM ({values}); CREATE TABLE public.k (e public.e); CREATE TABLE public.t (m {m});
             CREATE VIEW public.v AS SELECT m FROM public.t;
             CREATE TRIGGER tg INSTEAD OF INSERT ON public.v FOR EACH ROW EXECUTE FUNCTION public.f();"
        )
    };
    let (steps, excluded) = mig_full(&t("'a'", "text"), &t("'a', 'c'", "public.e DEFAULT 'c'::public.e"), &Renames::default(), &PlanOptions::default());
    assert_eq!(steps_sql(&steps), ["ALTER TYPE public.e ADD VALUE 'c';"], "{excluded:?}");
}

#[test]
fn a_parameter_default_and_a_domain_with_a_new_enum_value_wait() {
    let e = |values: &str| format!("CREATE TYPE public.m AS ENUM ({values}); CREATE TABLE public.k (m public.m);");
    let new = "CREATE FUNCTION public.g(x public.m DEFAULT 'c'::public.m) RETURNS int LANGUAGE sql AS 'select 1';
        CREATE DOMAIN public.d AS public.m DEFAULT 'c'::public.m;
        CREATE TABLE public.u (n int DEFAULT public.g(), x public.d);";
    let (steps, excluded) = mig_full(&e("'a'"), &format!("{} {new}", e("'a', 'c'")), &Renames::default(), &PlanOptions::default());
    assert_eq!(steps_sql(&steps), ["ALTER TYPE public.m ADD VALUE 'c';"]);
    let items: Vec<&str> = excluded.iter().map(|(item, _)| item.as_str()).collect();
    assert_eq!(items, ["function:public.g", "table:public.u", "type:public.d"]);
}

#[test]
fn what_a_waiting_change_still_uses_waits_too() {
    let base = |values: &str| format!("CREATE TYPE s.m AS ENUM ({values}); CREATE TABLE s.k (id int PRIMARY KEY, m s.m);");
    let c = |r: &str| format!("CREATE TABLE s.c (id int PRIMARY KEY, r int, CONSTRAINT f FOREIGN KEY (r) REFERENCES s.{r} (id));");
    let moved = format!("CREATE TABLE s.u (id int PRIMARY KEY, m s.m DEFAULT 'c'::s.m); {}", c("u"));
    let old = "CREATE TYPE public.old AS ENUM ('z');";
    let x = |more: &str, own: &str| format!("{more} CREATE TABLE s.x ({own}); {}", c("x"));
    for (before, after, waits) in [
        (x(old, "id int PRIMARY KEY, o public.old"), moved.clone(), "type:public.old"),
        (x(old, "id int PRIMARY KEY, o text, CONSTRAINT k CHECK (o <> 'z'::old::text)"), moved.clone(), "type:public.old"),
        (x("CREATE FUNCTION s.g(a int) RETURNS int LANGUAGE sql AS 'select 1';", "id int PRIMARY KEY); CREATE INDEX i ON s.x (s.g(id)"), moved.clone(), "function:s.g"),
        (x("CREATE SEQUENCE s.sq;", "id int PRIMARY KEY, o int DEFAULT nextval('s.sq')"), moved.clone(), "sequence:s.sq"),
        (x("", "id int, n int, CONSTRAINT xk UNIQUE (id)"), format!("CREATE TABLE s.x (id int, n int); {moved}"), "constraint:s.x:xk"),
        (x("", "id int, n int); CREATE UNIQUE INDEX xi ON s.x (id"), format!("CREATE TABLE s.x (id int, n int); {moved}"), "index:s.x:xi"),
        (x("", "id int, n int, CONSTRAINT xk UNIQUE (id)"), format!("CREATE TABLE s.x (n int); {moved}"), "column:s.x.id"),
        (format!("{old} CREATE TABLE s.t (id int, o public.old);"), "CREATE TABLE s.t (id int, o s.m DEFAULT 'c'::s.m);".into(), "type:public.old"),
    ] {
        let (steps, left) = mig_full(&format!("{} {before}", base("'a'")), &format!("{} {after}", base("'a', 'c'")), &Renames::default(), &PlanOptions::default());
        assert!(left.iter().any(|(i, why)| i == waits && why.contains("still uses it")), "{waits}: {left:?}");
        assert!(steps_sql(&steps).iter().all(|s| !s.contains("DROP")), "{waits}: {:?}", steps_sql(&steps));
    }
    // What nothing uses goes at once.
    let free = format!("{} CREATE TYPE public.other AS ENUM ('z'); {}", base("'a'"), x("", "id int PRIMARY KEY"));
    let (steps, _) = mig_full(&free, &format!("{} {moved}", base("'a', 'c'")), &Renames::default(), &PlanOptions::default());
    assert!(steps_sql(&steps).contains(&"DROP TYPE public.other;".to_string()));
}

#[test]
fn a_sequence_is_created_before_its_owner_and_not_dropped_after_it() {
    let new = "CREATE TABLE s.t (id int DEFAULT nextval('s.q'::regclass));\nCREATE SEQUENCE s.q INCREMENT BY 2 OWNED BY s.t.id;";
    let v = mig("CREATE SCHEMA s;", &format!("CREATE SCHEMA s;\n{new}"));
    assert!(pos(&v, "CREATE SEQUENCE s.q") < pos(&v, "CREATE TABLE s.t") && pos(&v, "CREATE TABLE s.t") < pos(&v, "ALTER SEQUENCE s.q OWNED BY s.t.id;"), "{v:?}");
    let old = "CREATE SEQUENCE s.q; CREATE TABLE s.t (id int, x int); ALTER SEQUENCE s.q OWNED BY s.t.x;";
    let drop = |to: &str| mig(old, to).into_iter().find(|s| s.starts_with("DROP SEQUENCE")).unwrap();
    assert_eq!(drop(""), "DROP SEQUENCE IF EXISTS s.q;");
    assert_eq!(drop("CREATE TABLE s.t (id int);"), "DROP SEQUENCE IF EXISTS s.q;");
    assert_eq!(drop("CREATE TABLE s.t (id int, x int);"), "DROP SEQUENCE s.q;");
}

#[test]
fn from_an_enum_to_another_through_text() {
    let s = |t: &str| format!("CREATE TYPE s.a AS ENUM ('x');\nCREATE TYPE s.b AS ENUM ('x');\nCREATE TABLE s.t (c {t});");
    let using = |a: &str, b: &str| mig(&s(a), &s(b)).into_iter().find(|x| x.contains(" USING ")).unwrap();
    assert!(using("s.a", "s.b").ends_with("USING c::text::s.b;"));
    assert!(using("s.a[]", "s.b[]").ends_with("USING c::text::s.b[];"));
    assert!(using("int", "s.b").ends_with("USING c::s.b;"));
}

#[test]
fn another_expression_creates_the_column_again_before_17() {
    let t = |e: &str| sch(&format!("CREATE TABLE public.t (a int, b int GENERATED ALWAYS AS ({e}) STORED);\nCREATE INDEX t_b ON public.t (b);\nCREATE VIEW public.v AS SELECT b FROM public.t;\nCOMMENT ON COLUMN public.t.b IS 'c';"));
    let steps = |version| open_schema_core::sql::plan::migrate(&t("a * 2"), &t("a * 3"), &Renames::default(), &PlanOptions::default(), version, &plain).0;
    assert_eq!(steps_sql(&steps(Some("17.2"))), ["ALTER TABLE public.t ALTER COLUMN b SET EXPRESSION AS (a * 3);"]);
    // Without a version (a Flyway migration) as on the oldest one.
    for version in [Some("16.4"), None] {
        let s = steps(version);
        let v = steps_sql(&s);
        assert!(!v.iter().any(|x| x.contains("SET EXPRESSION")), "{v:#?}");
        let order = ["DROP VIEW public.v", "ALTER TABLE public.t DROP COLUMN b", "ALTER TABLE public.t ADD COLUMN b integer GENERATED ALWAYS AS (a * 3) STORED", "CREATE INDEX t_b"];
        assert!(order.windows(2).all(|w| pos(&v, w[0]) < pos(&v, w[1])), "{v:#?}");
        assert!(pos(&v, "CREATE VIEW public.v") > pos(&v, order[2]) && pos(&v, "COMMENT ON COLUMN public.t.b") > pos(&v, order[2]), "{v:#?}");
        // The values are computed again: nothing is lost, so nothing asks to be confirmed.
        assert!(!find(&s, "ALTER TABLE public.t DROP COLUMN b").destructive);
    }
}

#[test]
fn a_column_a_policy_uses_changes_between_its_drop_and_its_creation() {
    let d = ds("");
    let o = opts(&d);
    // Only the changes of the columns are chosen, or all of them.
    let run = |project: &str, db: &str, all: bool| {
        let (p, db) = (sch(project), sch(db));
        let cmp = compare(&p, &db, None, &o);
        let ids: Vec<String> = all_ids(&cmp).into_iter().filter(|i| all || !i.starts_with("policy:")).collect();
        let made = plan(&p, &db, &cmp, &ids, &PlanOptions::default(), &o, Some("18.1")).unwrap();
        (made.steps.into_iter().map(|s| s.sql).filter(|s| !s.starts_with("SET ")).collect::<Vec<_>>(), made.excluded)
    };
    let policy = "CREATE POLICY own ON s.t USING (a > 1);\nCREATE POLICY again ON s.t USING (a > 2);";
    let old = format!("CREATE TABLE s.t (a int, b int);\n{policy}");
    let around = |steps: &[&str]| [&["DROP POLICY own ON s.t;", "DROP POLICY again ON s.t;"], steps, &["CREATE POLICY own ON s.t USING (a > 1);", "CREATE POLICY again ON s.t USING (a > 2);"]].concat().iter().map(|s| s.to_string()).collect::<Vec<_>>();

    // Its type. The policies come back, whether the Project has them or their removal is not chosen.
    let both = ["ALTER TABLE s.t ALTER COLUMN a TYPE bigint USING a::bigint;", "ALTER TABLE s.t ALTER COLUMN b TYPE bigint USING b::bigint;"];
    for project in [format!("CREATE TABLE s.t (a bigint, b bigint);\n{policy}"), "CREATE TABLE s.t (a bigint, b bigint);".into()] {
        assert_eq!(run(&project, &old, false), (around(&both), vec![]));
    }
    // The column itself: said once, whatever the number of policies. With them it goes.
    let why = vec![("column:s.t.a".to_string(), "The policy own uses the column: also choose the change of the policy".to_string())];
    assert_eq!(run("CREATE TABLE s.t (b int);", &old, false), (vec![], why));
    let (steps, left) = run("CREATE TABLE s.t (b int);", &old, true);
    assert_eq!((steps, left), (["DROP POLICY own ON s.t;", "DROP POLICY again ON s.t;", "ALTER TABLE s.t DROP COLUMN a;"].map(String::from).to_vec(), vec![]));
    // A rename is fine for PostgreSQL: the policies follow it, and only the type needs them away.
    let renamed = format!("-- @prior t\nCREATE TABLE s.t2 (\n  -- @prior a\n  a2 bigint\n);\n{}", policy.replace("s.t ", "s.t2 ").replace("(a ", "(a2 "));
    let (steps, left) = run(&renamed, &format!("CREATE TABLE s.t (a int);\n{policy}"), true);
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(steps[..4], ["ALTER TABLE s.t RENAME TO t2;", "ALTER TABLE s.t2 RENAME COLUMN a TO a2;", "DROP POLICY own ON s.t2;", "DROP POLICY again ON s.t2;"]);
    assert_eq!(steps[5..], ["CREATE POLICY own ON s.t2 TO public USING (a2 > 1);", "CREATE POLICY again ON s.t2 TO public USING (a2 > 2);"]);
    // A policy that does not use what changes stays where it is.
    let (steps, left) = run(&format!("CREATE TABLE s.t (a int DEFAULT 1, b bigint);\n{policy}"), &old, true);
    assert!(left.is_empty() && steps.len() == 2, "{steps:?} {left:?}");
}

#[test]
fn a_column_becomes_or_stops_being_a_serial() {
    let t = |id: &str| format!("CREATE TABLE s.x (id {id}, n int);");
    let steps = |from: &str, to: &str| -> Vec<String> {
        let (from, to) = (sch(from), sch(to));
        let lang = from.dialect.script_language().unwrap();
        lang.migrate(&from, &to, &Default::default(), &PlanOptions::default(), Some("18.1"), &|r| r.to_string()).steps.into_iter().map(|s| s.sql).filter(|s| !s.contains("check_function_bodies")).collect()
    };
    assert_eq!(steps(&t("serial"), &t("serial NOT NULL")).len(), 1);
    assert_eq!(
        steps(&t("int"), &t("serial")),
        [
            "ALTER TABLE s.x ALTER COLUMN id SET NOT NULL;",
            "CREATE SEQUENCE s.x_id_seq AS integer;",
            "ALTER SEQUENCE s.x_id_seq OWNED BY s.x.id;",
            "SELECT setval('s.x_id_seq'::regclass, (SELECT GREATEST(max(id), 0) + 1 FROM s.x), false);",
            "ALTER TABLE s.x ALTER COLUMN id SET DEFAULT nextval('s.x_id_seq'::regclass);",
        ]
    );
    let gone = "DO $$ BEGIN EXECUTE 'DROP SEQUENCE ' || pg_get_serial_sequence('s.x', 'id'); END $$;";
    assert_eq!(steps(&t("serial"), &t("int")), ["ALTER TABLE s.x ALTER COLUMN id DROP DEFAULT;", gone, "ALTER TABLE s.x ALTER COLUMN id DROP NOT NULL;"]);
    let big = steps(&t("serial"), &t("bigserial"));
    assert!(big.len() == 2 && big[0].contains("TYPE bigint") && big[1].contains("pg_get_serial_sequence('s.x', 'id')"), "{big:?}");
    // The same column, with its sequence written out: nothing to do.
    let spelled = "CREATE SEQUENCE s.x_id_seq AS integer;\nALTER SEQUENCE s.x_id_seq OWNED BY s.x.id;\nCREATE TABLE s.x (id int DEFAULT nextval('s.x_id_seq'::regclass) NOT NULL, n int);";
    assert_eq!(steps(&t("serial"), spelled), Vec::<String>::new());
    // The name is taken.
    let taken = steps(&format!("CREATE SEQUENCE s.x_id_seq;\n{}", t("int")), &format!("CREATE SEQUENCE s.x_id_seq;\n{}", t("serial")));
    assert!(taken.iter().any(|s| s == "CREATE SEQUENCE s.x_id_seq1 AS integer;"), "{taken:?}");
}

/// The statements that bring one text to the other.
fn statements(from: &str, to: &str) -> Vec<String> {
    let (steps, excluded) = migrate(&sch(from), &sch(to), &Renames::default(), &PlanOptions::default(), &|r| r.to_string());
    assert_eq!(excluded, []);
    steps.into_iter().skip(1).map(|s| s.sql.split_whitespace().collect::<Vec<_>>().join(" ")).collect()
}

#[test]
fn what_uses_a_column_goes_before_its_type_changes() {
    let table = |a: &str| format!("CREATE TABLE s.x (a {a}, b int GENERATED ALWAYS AS (a * 2) STORED, c int GENERATED ALWAYS AS (1 + 1) STORED, CONSTRAINT k CHECK (b > 0)); COMMENT ON COLUMN s.x.b IS 'z';");
    let (from, to) = (sch(&table("int")), sch(&table("bigint")));
    let (steps, _) = migrate(&from, &to, &Renames::default(), &PlanOptions::default(), &|r| r.to_string());
    // All of it belongs to the column that changes, and nothing is lost.
    assert!(steps.iter().skip(1).all(|s| s.item.as_deref() == Some("column:s.x.a") && !s.destructive), "{steps:?}");
    assert_eq!(
        statements(&table("int"), &table("bigint")),
        [
            "ALTER TABLE s.x DROP CONSTRAINT k;",
            "ALTER TABLE s.x DROP COLUMN b;",
            "ALTER TABLE s.x ALTER COLUMN a TYPE bigint USING a::bigint;",
            "ALTER TABLE s.x ADD COLUMN b integer GENERATED ALWAYS AS (a * 2) STORED;",
            "ALTER TABLE s.x ADD CONSTRAINT k CHECK (b > 0);",
            "COMMENT ON COLUMN s.x.b IS 'z';",
        ]
    );
    assert_eq!(statements(&table("int"), "CREATE TABLE s.x (c int GENERATED ALWAYS AS (1 + 1) STORED);")[1..], ["ALTER TABLE s.x DROP COLUMN b;", "ALTER TABLE s.x DROP COLUMN a;"]);

    let trigger = |a: &str, on: &str| format!("CREATE TABLE s.x (a {a}, b int); CREATE TRIGGER t BEFORE UPDATE {on} EXECUTE FUNCTION s.f();");
    for on in ["OF a ON s.x FOR EACH ROW", "ON s.x FOR EACH ROW WHEN (new.a > 1)"] {
        let v = statements(&trigger("int", on), &trigger("bigint", on));
        assert!(v.len() == 3 && v[0] == "DROP TRIGGER t ON s.x;" && v[2].starts_with("CREATE TRIGGER t"), "{v:?}");
    }
    let on = "OF b ON s.x FOR EACH ROW";
    assert_eq!(statements(&trigger("int", on), &trigger("bigint", on)).len(), 1);
}

#[test]
fn a_body_postgres_reads_at_once_follows_what_it_names() {
    let body = |of: &str| format!("CREATE FUNCTION s.f() RETURNS bigint LANGUAGE sql BEGIN ATOMIC SELECT max(a) FROM {of}; END;");
    let table = |a: &str| format!("CREATE TABLE s.x (a {a}); CREATE VIEW s.v AS SELECT a FROM s.x;");
    let order = |v: &[String]| v.iter().map(|s| s.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
    let new = |of| order(&statements("", &format!("{}{}", table("int"), body(of))));
    assert_eq!(new("s.x"), ["CREATE SCHEMA", "CREATE TABLE", "CREATE FUNCTION", "CREATE VIEW"]);
    assert_eq!(new("s.v"), ["CREATE SCHEMA", "CREATE TABLE", "CREATE VIEW", "CREATE FUNCTION"]);
    let again = |of| order(&statements(&format!("{}{}", table("int"), body(of)), &format!("{}{}", table("bigint"), body(of))));
    assert_eq!(again("s.x"), ["DROP VIEW", "DROP FUNCTION", "ALTER TABLE", "CREATE FUNCTION", "CREATE VIEW"]);
    assert_eq!(again("s.v"), ["DROP FUNCTION", "DROP VIEW", "ALTER TABLE", "CREATE VIEW", "CREATE FUNCTION"]);
}

#[test]
fn a_foreign_key_waits_for_both_its_columns_to_change_type() {
    let sql = |y: &str, z: &str, of: &str| format!("CREATE TABLE s.y (a {y} PRIMARY KEY); CREATE TABLE s.z (a {z}, CONSTRAINT f FOREIGN KEY (a) REFERENCES s.y{of});");
    for of in ["", " (a)"] {
        let v = statements(&sql("int", "bigint", of), &sql("text", "varchar(9)", of));
        assert!(v.len() == 4 && v[0] == "ALTER TABLE s.z DROP CONSTRAINT f;" && v[3].starts_with("ALTER TABLE s.z ADD CONSTRAINT f FOREIGN KEY"), "{v:?}");
    }
    // PostgreSQL compares these: the key stays where it is.
    for (a, b) in [("int", "bigint"), ("varchar(5)", "text"), ("numeric(5,2)", "numeric(9,2)")] {
        assert_eq!(statements(&sql(a, a, ""), &sql(b, b, "")).len(), 2, "{a} {b}");
    }
}

#[test]
fn a_name_is_free_before_another_object_takes_it() {
    let table = "CREATE TABLE s.x (a int);";
    let objects = ["CREATE VIEW s.x AS SELECT 1 AS a;", "CREATE MATERIALIZED VIEW s.x AS SELECT 1 AS a;", "CREATE SEQUENCE s.x;", "CREATE TYPE s.x AS (a int);"];
    for o in objects {
        for (from, to) in [(table, o), (o, table)] {
            let v = statements(from, to);
            let first = |word: &str| v.iter().position(|s| s.starts_with(word) && !s.starts_with("CREATE SCHEMA")).unwrap();
            assert!(first("DROP ") < first("CREATE "), "{from} -> {to}: {v:?}");
        }
    }
    let v = statements(objects[2], objects[0]);
    assert_eq!(v[0], "DROP SEQUENCE s.x;");
    // A view that reads the table, and a foreign key towards it, go first.
    let v = statements("CREATE TABLE s.x (a int PRIMARY KEY); CREATE TABLE s.y (a int, CONSTRAINT f FOREIGN KEY (a) REFERENCES s.x); CREATE VIEW s.w AS SELECT a FROM s.x;", "CREATE TABLE s.y (a int); CREATE VIEW s.x AS SELECT a FROM s.y; CREATE VIEW s.w AS SELECT a FROM s.x;");
    assert_eq!(v[..3], ["ALTER TABLE s.y DROP CONSTRAINT f;", "DROP VIEW s.w;", "DROP TABLE s.x;"]);
}

#[test]
fn a_table_does_not_lose_its_rows_to_become_partitioned_or_stop_being() {
    let (plain, parted) = ("CREATE TABLE s.x (a int);", "CREATE TABLE s.x (a int) PARTITION BY LIST (a);");
    for (from, to) in [(plain, parted), (parted, plain)] {
        let (steps, excluded) = migrate(&sch(from), &sch(to), &Renames::default(), &PlanOptions::default(), &|r| r.to_string());
        let items: BTreeSet<&str> = excluded.iter().map(|(i, _)| i.as_str()).collect();
        assert!(steps.iter().all(|s| s.item.is_none()), "{steps:?}");
        assert_eq!(items, BTreeSet::from(["table-text:s.x", "table:s.x"]));
    }
}

/// Types and functions that need one another, against the order of their names.
const IN_ORDER: &str = "CREATE DOMAIN s.z AS int CHECK (VALUE > 0); CREATE DOMAIN s.a AS s.z CHECK (s.y(VALUE) > 0); CREATE TYPE s.b AS (q s.c); CREATE TYPE s.c AS ENUM ('x');
    CREATE FUNCTION s.y(q int) RETURNS int LANGUAGE sql IMMUTABLE AS 'SELECT s.x(1)'; CREATE FUNCTION s.x(q int DEFAULT s.y(1)) RETURNS int LANGUAGE sql AS 'SELECT 1';
    CREATE AGGREGATE s.ag(int) (SFUNC = s.st, STYPE = int); CREATE FUNCTION s.st(a int, b int) RETURNS int LANGUAGE sql IMMUTABLE AS 'SELECT 1';";

#[test]
fn objects_come_after_the_ones_they_name() {
    let after = |v: &[String], verb: &str, one: &str, other: &str| {
        let at = |n: &str| v.iter().position(|s| s.starts_with(verb) && s.split(['(', ' ', ';']).nth(2) == Some(n)).unwrap_or_else(|| panic!("{n}: {v:?}"));
        assert!(at(one) < at(other), "{one} before {other}: {v:?}");
    };
    let script: Vec<String> = open_schema_core::ddl::full_script(&sch(IN_ORDER)).unwrap();
    for v in [statements("", IN_ORDER), script] {
        for (one, other) in [("s.z", "s.a"), ("s.y", "s.a"), ("s.c", "s.b"), ("s.y", "s.x"), ("s.st", "s.ag")] {
            after(&v, "CREATE ", one, other);
        }
    }
    let gone = statements(&IN_ORDER.replace("CREATE AGGREGATE s.ag(int) (SFUNC = s.st, STYPE = int);", ""), "");
    for (one, other) in [("s.a", "s.z"), ("s.b", "s.c"), ("s.x", "s.y")] {
        after(&gone, "DROP ", one, other);
    }
    // A body read at once comes after the view it names, in the script of a new database too.
    let body = "CREATE TABLE s.t (a int); CREATE VIEW s.v AS SELECT a FROM s.t; CREATE FUNCTION s.f() RETURNS bigint LANGUAGE sql BEGIN ATOMIC SELECT max(a) FROM s.v; END;";
    let v = open_schema_core::ddl::full_script(&sch(body)).unwrap();
    assert!(v.last().unwrap().contains("FUNCTION s.f"), "{v:?}");
}

#[test]
fn partitions_go_before_their_table() {
    let sql = "CREATE TABLE s.p (a int, b int) PARTITION BY LIST (a); CREATE TABLE s.q PARTITION OF s.p FOR VALUES IN (1) PARTITION BY LIST (b); CREATE TABLE s.r PARTITION OF s.q FOR VALUES IN (1); CREATE TABLE s.a (c int) INHERITS (s.z); CREATE UNLOGGED TABLE s.z (a int);";
    let v = statements(sql, "");
    let at = |n: &str| v.iter().position(|s| s == &format!("DROP TABLE s.{n};")).unwrap();
    assert!(at("r") < at("q") && at("q") < at("p") && at("a") < at("z"), "{v:?}");
}

#[test]
fn expressions_on_a_column_of_another_type_are_read_again() {
    let sql = |t: &str| format!("CREATE TYPE s.e AS ENUM ('a'); CREATE TABLE s.x (k {t}, n int, CONSTRAINT c CHECK (k <> 'b'), CONSTRAINT d CHECK (n > 0)); CREATE INDEX i ON s.x (n) WHERE k = 'a'; CREATE INDEX j ON s.x (k); CREATE INDEX l ON s.x (n) WHERE n > 0;");
    let v = statements(&sql("text"), &sql("s.e"));
    assert_eq!([&v[0], &v[1]], ["ALTER TABLE s.x DROP CONSTRAINT c;", "DROP INDEX s.i;"]);
    assert!(v.len() == 5 && v[3] == "ALTER TABLE s.x ADD CONSTRAINT c CHECK (k <> 'b');" && v[4].starts_with("CREATE INDEX i "), "{v:?}");
    // PostgreSQL compares these as they are.
    assert_eq!(statements(&sql("text"), &sql("varchar(9)")).len(), 1);
}

/// The first name of each step, in their order.
fn made(steps: &[String], names: &[&str]) -> Vec<String> {
    let first = |s: &String| s.split_once("public.")?.1.split(|c: char| !c.is_alphanumeric()).next().map(String::from);
    steps.iter().filter_map(first).filter(|n| names.contains(&n.as_str())).collect()
}

#[test]
fn objects_of_every_kind_follow_what_they_need() {
    // The tables are `b` and `f`, the views `a` and `d`; each function reads the one before it.
    let sql = "CREATE TABLE public.f (x int); CREATE VIEW public.d AS SELECT f.x FROM public.f;
        CREATE FUNCTION public.e() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT d.x FROM public.d; END;
        CREATE VIEW public.a AS SELECT public.e() AS x; CREATE FUNCTION public.c() RETURNS SETOF public.a LANGUAGE sql AS 'SELECT 1';
        CREATE TABLE public.b (y int DEFAULT public.c());";
    let names = ["f", "d", "e", "a", "c", "b"];
    assert_eq!(made(&mig("", sql), &names), names);
    assert_eq!(made(&open_schema_core::ddl::full_script(&sch(sql)).unwrap(), &names), names);
    let mut back = names.to_vec();
    back.reverse();
    assert_eq!(made(&mig(sql, ""), &names), back);
}

#[test]
fn names_are_found_wherever_a_statement_has_them() {
    // Each object needs `z`, and would come before it.
    for (z, a) in [
        ("CREATE TABLE public.z (i int);", "CREATE FUNCTION public.a(q public.z.i%TYPE) RETURNS int LANGUAGE sql AS 'SELECT 1';"),
        ("CREATE TYPE public.z AS RANGE (subtype = int);", "CREATE DOMAIN public.a AS public.z;"),
        ("CREATE TYPE public.z AS (i int);", "CREATE TYPE public.a AS (q public.z[]);"),
        ("CREATE SEQUENCE public.z;", "CREATE FUNCTION public.a() RETURNS bigint LANGUAGE sql BEGIN ATOMIC SELECT nextval('public.z') + 1; END;"),
        ("CREATE SEQUENCE public.\"Z z\";", "CREATE FUNCTION public.a(q regclass DEFAULT 'public.\"Z z\"'::regclass) RETURNS int LANGUAGE sql AS 'SELECT 1';"),
        ("CREATE MATERIALIZED VIEW public.z AS SELECT 1 AS i;", "CREATE FUNCTION public.a() RETURNS SETOF public.z LANGUAGE sql AS 'SELECT 1';"),
        ("CREATE FUNCTION public.z(i int, j int) RETURNS int LANGUAGE sql AS 'SELECT 1';", "CREATE AGGREGATE public.a(int) (SFUNC = public.z, STYPE = int);"),
    ] {
        let v = mig("", &format!("{a}{z}"));
        assert!(v[0].to_lowercase().contains("public.z") || v[0].contains("Z z"), "{v:#?}");
    }
    // Names of the database itself in other places than a call.
    assert_eq!(mig("", "CREATE TABLE public.x (r regclass); CREATE FUNCTION public.nextval(i int) RETURNS int LANGUAGE sql AS 'SELECT 1';").len(), 2);
    let v = mig("", "CREATE EXTENSION hstore SCHEMA e; CREATE SCHEMA e;");
    assert!(v[0].starts_with("CREATE SCHEMA e"), "{v:#?}");
}

#[test]
fn text_tables_that_point_at_each_other_are_made_and_dropped() {
    let sql = "CREATE UNLOGGED TABLE public.a (i int, j int); ALTER TABLE public.a ADD CONSTRAINT ab FOREIGN KEY (j) REFERENCES public.b (i); ALTER TABLE public.a ADD CONSTRAINT ap PRIMARY KEY (i);
        CREATE UNLOGGED TABLE public.b (i int, j int); ALTER TABLE public.b ADD CONSTRAINT ba FOREIGN KEY (j) REFERENCES public.a (i); CREATE UNIQUE INDEX bi ON public.b (i);
        COMMENT ON COLUMN public.b.j IS 'x';";
    for v in [mig("", sql), open_schema_core::ddl::full_script(&sch(sql)).unwrap()] {
        assert!(pos(&v, "CREATE UNIQUE INDEX bi") < pos(&v, "ALTER TABLE public.a ADD CONSTRAINT ab"), "{v:#?}");
        assert!(pos(&v, "ALTER TABLE public.a ADD CONSTRAINT ap") < pos(&v, "ALTER TABLE public.b ADD CONSTRAINT ba"), "{v:#?}");
        assert!(pos(&v, "CREATE UNLOGGED TABLE public.b") < pos(&v, "COMMENT ON COLUMN public.b.j"), "{v:#?}");
    }
    let v = mig(sql, "");
    assert_eq!(v, ["ALTER TABLE public.b DROP CONSTRAINT ba;", "DROP TABLE public.a;", "DROP TABLE public.b;"]);
}

#[test]
fn a_function_goes_between_the_columns_it_reads_and_the_ones_that_call_it() {
    let v = mig("CREATE TABLE public.x (a int); CREATE TABLE public.y (q int);",
        "CREATE TABLE public.x (a int, b int DEFAULT public.f()); CREATE INDEX i ON public.x (b); CREATE TABLE public.y (q bigint, r int);
        CREATE FUNCTION public.f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT y.r FROM public.y; END;");
    let at = |s: &str| pos(&v, s);
    assert!(at("ALTER TABLE public.y ALTER COLUMN q TYPE bigint") < at("CREATE FUNCTION public.f"), "{v:#?}");
    assert!(at("ALTER TABLE public.y ADD COLUMN r") < at("CREATE FUNCTION public.f"), "{v:#?}");
    assert!(at("CREATE FUNCTION public.f") < at("ALTER TABLE public.x ADD COLUMN b") && at("ALTER TABLE public.x ADD COLUMN b") < at("CREATE INDEX i"), "{v:#?}");
}

/// The steps and what is left out, with everything chosen.
fn chosen(db: &str, project: &str) -> (Vec<String>, Vec<(String, String)>) {
    let d = ds("");
    let o = opts(&d);
    let (p, db) = (sch(project), sch(db));
    let cmp = compare(&p, &db, None, &o);
    let made = plan(&p, &db, &cmp, &all_ids(&cmp), &PlanOptions::default(), &o, Some("18.1")).unwrap();
    (steps_sql(&made.steps), made.excluded)
}

#[test]
fn what_needs_a_dropped_function_or_view_goes_with_it() {
    let g = "CREATE FUNCTION public.g() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT public.f(); END;
        CREATE VIEW public.v AS SELECT public.g() AS a; CREATE TABLE public.t (a int);
        CREATE FUNCTION public.k() RETURNS SETOF public.v LANGUAGE sql AS 'SELECT 1';";
    let f = |t: &str| format!("CREATE FUNCTION public.f() RETURNS {t} LANGUAGE sql AS 'SELECT 1';{g}");
    let names = ["f", "g", "v", "k"];
    let (steps, left) = chosen(&f("int"), &f("smallint"));
    assert_eq!(left, []);
    assert_eq!(made(&steps, &names), ["k", "v", "g", "f", "f", "g", "v", "k"], "{steps:#?}");
    // A function replaced in place too, when the view it read goes away.
    let (steps, left) = chosen("CREATE VIEW public.v AS SELECT 1 AS a; CREATE OR REPLACE FUNCTION public.f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT v.a FROM public.v; END;", "CREATE OR REPLACE FUNCTION public.f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 2; END;");
    assert_eq!(left, []);
    assert_eq!(made(&steps, &names), ["f", "v", "f"], "{steps:#?}");
}

#[test]
fn what_a_function_in_use_reads_is_left_out() {
    let sql = |a: &str, view: &str, f: &str| format!("CREATE TABLE public.x ({a}b int); CREATE VIEW public.v AS SELECT {view} AS c FROM public.x; CREATE TABLE public.y (q int DEFAULT public.f());
        {f} public.f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT v.c FROM public.v; END;");
    let ids = |v: Vec<(String, String)>| v.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    let create = "CREATE FUNCTION";
    // The type of a column, through the view.
    let (steps, left) = chosen(&sql("a int, ", "a", create), &sql("a bigint, ", "a", create));
    assert_eq!(steps, Vec::<String>::new());
    assert_eq!(left, [("column:public.x.a".to_string(), "public.v uses the column and cannot be dropped, because other objects depend on it: apply the change by hand".to_string())]);
    // The view itself, and the column it stops reading; what nothing holds is applied.
    let (steps, left) = chosen(&sql("a int, ", "a", create), &sql("z text, ", "b", create));
    assert_eq!(steps, ["ALTER TABLE public.x ADD COLUMN z text;"]);
    let mut left = ids(left);
    left.sort();
    assert_eq!(left, ["column:public.x.a", "view:public.v"]);
    // A function replaced in place does not hold a column it stops reading.
    let f = |a: &str, c: &str, how: &str| format!("CREATE TABLE public.x ({a}b int); CREATE TABLE public.y (q int DEFAULT public.f()); {how} public.f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT x.{c} FROM public.x; END;");
    let (steps, left) = chosen(&f("a int, ", "a", create), &f("", "b", "CREATE OR REPLACE FUNCTION"));
    assert_eq!(left, []);
    assert!(pos(&steps, "CREATE OR REPLACE FUNCTION public.f") < pos(&steps, "ALTER TABLE public.x DROP COLUMN a"), "{steps:#?}");
    let (_, left) = chosen(&f("a int, ", "a", create), &f("", "b", create).replace("RETURNS int", "RETURNS bigint"));
    assert_eq!(ids(left), ["column:public.x.a", "function:public.f"]);
}

#[test]
fn a_name_still_in_use_is_put_aside() {
    // The new name is free, and short enough.
    let long = "z".repeat(63);
    let (steps, left) = chosen(&format!("CREATE TABLE public.x (a int); CREATE VIEW public.{long} AS SELECT 1 AS a; CREATE SEQUENCE public.{}_old;", &long[..55]), &format!("-- @prior x\nCREATE TABLE public.{long} (a int);\nCREATE SEQUENCE public.{}_old;", &long[..55]));
    assert_eq!(left, []);
    assert_eq!(steps, [format!("ALTER VIEW public.{long} RENAME TO {}_old2;", &long[..55]), format!("ALTER TABLE public.x RENAME TO {long};"), format!("DROP VIEW public.{}_old2;", &long[..55])]);
    // An index goes with its own change, under the name it has by then.
    for (what, drop) in [("CREATE INDEX z ON public.x (a);", "DROP INDEX public.z_old;"), ("ALTER TABLE public.x ADD CONSTRAINT z UNIQUE (a);", "ALTER TABLE public.z DROP CONSTRAINT z_old;")] {
        let (steps, left) = chosen(&format!("CREATE TABLE public.x (a int); {what}"), "-- @prior x\nCREATE TABLE public.z (a int);");
        assert_eq!(left, []);
        assert_eq!(steps, ["ALTER INDEX public.z RENAME TO z_old;", "ALTER TABLE public.x RENAME TO z;", drop]);
    }
    for (from, to, first) in [
        ("CREATE SEQUENCE public.i; CREATE TABLE public.y (a int DEFAULT nextval('public.i'));", "CREATE TABLE public.y (a int); CREATE INDEX i ON public.y (a);", "ALTER SEQUENCE public.i RENAME TO i_old;"),
        ("CREATE TYPE public.i AS ENUM ('a'); CREATE TABLE public.y (a int, b public.i);", "CREATE TABLE public.y (a int); CREATE TABLE public.i (a int);", "ALTER TYPE public.i RENAME TO i_old;"),
        ("CREATE TABLE public.i (a int); CREATE TABLE public.y (a int, b public.i);", "CREATE TABLE public.y (a int); CREATE INDEX i ON public.y (a);", "ALTER TABLE public.i RENAME TO i_old;"),
        ("CREATE TABLE public.x (a int, CONSTRAINT k UNIQUE (a)); CREATE TABLE public.y (a int);", "CREATE TABLE public.y (a int, CONSTRAINT k UNIQUE (a));", "ALTER TABLE public.x DROP CONSTRAINT k;"),
        ("CREATE TABLE public.x (a int); CREATE INDEX k ON public.x (a); CREATE TABLE public.y (a int);", "CREATE TABLE public.y (a int); CREATE INDEX k ON public.y (a);", "DROP INDEX public.k;"),
    ] {
        let v = mig(from, to);
        assert_eq!(v[0], first, "{v:#?}");
        assert!(v.last().unwrap().starts_with("DROP "), "{v:#?}");
    }
}

#[test]
fn a_new_overload_leaves_the_others_in_place() {
    let one = "CREATE FUNCTION s.f(a int) RETURNS int LANGUAGE sql AS 'select 1';";
    let v = mig(one, &format!("{one} create  function s.f(a text) RETURNS int LANGUAGE sql AS 'select 2';"));
    assert_eq!(v, ["CREATE OR REPLACE FUNCTION s.f(a int) RETURNS int LANGUAGE sql AS 'select 1';", "CREATE OR REPLACE  function s.f(a text) RETURNS int LANGUAGE sql AS 'select 2';"]);
}

#[test]
fn a_foreign_key_leaves_the_index_it_uses_before_it_changes() {
    let x = |key: &str| format!("CREATE TABLE public.x (a int, b int); {key}");
    let y = "CREATE TABLE public.y (a int, b int, CONSTRAINT f FOREIGN KEY (b, a) REFERENCES public.x (b, a));";
    let index = |name: &str| x(&format!("CREATE UNIQUE INDEX {name} ON public.x (a, b);"));
    let v = mig(&format!("{}{y}", index("i")), &format!("{}{y}", index("j")));
    let add = "ALTER TABLE public.y ADD CONSTRAINT f\n  FOREIGN KEY (b, a) REFERENCES public.x (b, a);";
    assert_eq!(v, ["ALTER TABLE public.y DROP CONSTRAINT f;", "DROP INDEX public.i;", "CREATE UNIQUE INDEX j ON public.x (a, b);", add]);
    // The key needs the index at once: it cannot be created outside the transaction.
    let o = PlanOptions { concurrently: true, ..Default::default() };
    let outside = |a: &str, b: &str| mig_full(a, b, &Renames::default(), &o).0.iter().any(|s| s.sql.contains("CONCURRENTLY"));
    assert!(!outside(&format!("{}{y}", index("i")), &format!("{}{y}", index("j"))));
    assert!(!outside(&x("CREATE TABLE public.y (a int, b int);"), &format!("{}{y}", index("j"))));
    assert!(outside(&x(""), &index("j")));

    // The same for a table kept as text, that says the columns or not.
    let p = |to: &str| format!("CREATE TABLE public.p (a int, b int) PARTITION BY LIST (b); ALTER TABLE public.p ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES public.x{to};");
    let key = |name: &str| x(&format!("ALTER TABLE public.x ADD CONSTRAINT {name} PRIMARY KEY (a);"));
    for to in ["", " (a)"] {
        let v = mig(&format!("{}{}", key("k"), p(to)), &format!("{}{}", key("l"), p(to)));
        assert_eq!(v, ["ALTER TABLE public.p DROP CONSTRAINT f;".to_string(), "ALTER TABLE public.x DROP CONSTRAINT k;".into(), "ALTER TABLE public.x ADD CONSTRAINT l PRIMARY KEY (a);".into(), format!("ALTER TABLE public.p ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES public.x{to};")]);
    }
    // One that goes away does not get it back, and one that points at other columns keeps it.
    let v = mig(&format!("{}{}", key("k"), p("")), &key("l"));
    assert!(!v.iter().any(|s| s.contains("ADD CONSTRAINT f")), "{v:?}");
    let two = |name: &str| format!("{} CREATE UNIQUE INDEX {name} ON public.x (b);", key("k"));
    assert_eq!(mig(&format!("{}{}", two("i"), p("")), &format!("{}{}", two("j"), p(""))).len(), 2);
}

#[test]
fn what_uses_the_rows_of_a_table_follows_it_when_it_becomes_a_view() {
    let sql = |m: &str| format!("CREATE TABLE public.x (a int); {m} CREATE FUNCTION public.f() RETURNS SETOF public.m LANGUAGE sql AS 'SELECT * FROM public.m'; CREATE FUNCTION public.g() RETURNS int LANGUAGE sql AS 'SELECT 1';");
    let v = mig(&sql("CREATE TABLE public.m (a int);"), &sql("CREATE VIEW public.m AS SELECT a FROM public.x;"));
    let starts: Vec<String> = v.iter().map(|s| s.split(' ').take(3).collect::<Vec<_>>().join(" ")).collect();
    assert_eq!(starts, ["DROP FUNCTION public.f();", "DROP TABLE public.m;", "CREATE VIEW public.m", "CREATE FUNCTION public.f()"]);
}

#[test]
fn a_sequence_that_stays_leaves_the_column_that_goes() {
    let own = |t: &str| format!("CREATE SEQUENCE public.s; {t} ALTER SEQUENCE public.s OWNED BY");
    let x = own("CREATE TABLE public.x (a int DEFAULT nextval('public.s'), b int);") + " public.x.a;";
    let none = "ALTER SEQUENCE public.s OWNED BY NONE;";
    assert_eq!(mig(&x, "CREATE SEQUENCE public.s; CREATE TABLE public.x (b int);"), [none, "ALTER TABLE public.x DROP COLUMN a;"]);
    let v = mig(&x, &(own("CREATE TABLE public.y (a int DEFAULT nextval('public.s'));") + " public.y.a;"));
    assert!(v[0] == none && v[2] == "ALTER SEQUENCE public.s OWNED BY public.y.a;" && v[3] == "DROP TABLE public.x;", "{v:#?}");
    // A renamed column still owns it.
    let (steps, _) = chosen(&x, "CREATE SEQUENCE public.s;\n-- @prior x\nCREATE TABLE public.y (\n-- @prior a\nc int DEFAULT nextval('public.s'), b int);");
    assert!(steps.len() == 2 && steps.iter().all(|s| s.contains("RENAME")), "{steps:?}");
    // The one of a serial, that the Project now writes by itself.
    let serial = "CREATE TABLE public.x (a serial, b int);";
    let v = mig(serial, "CREATE SEQUENCE public.x_a_seq; CREATE TABLE public.x (b int);");
    assert_eq!(v, ["ALTER SEQUENCE public.x_a_seq OWNED BY NONE;", "ALTER SEQUENCE public.x_a_seq AS bigint NO MAXVALUE;", "ALTER TABLE public.x DROP COLUMN a;"]);
    // Its name goes to something else, or another default still reads it.
    let v = mig(serial, "CREATE TABLE public.x (b int); CREATE INDEX x_a_seq ON public.x (b);");
    assert_eq!(v, ["ALTER SEQUENCE IF EXISTS public.x_a_seq RENAME TO x_a_seq_old;", "CREATE INDEX x_a_seq ON public.x (b);", "ALTER TABLE public.x DROP COLUMN a;"]);
    let other = "b int DEFAULT nextval('public.x_a_seq'))";
    let v = mig(&format!("CREATE TABLE public.x (a serial, {other};"), &format!("CREATE TABLE public.x (a int, {other};"));
    assert!(!v.iter().any(|s| s.contains("DROP SEQUENCE")), "{v:?}");
}

/// What the model does not have comes with the table that is created, and only with it.
#[test]
fn the_statements_without_a_name_come_with_their_table() {
    let extra = [
        "ALTER TABLE s.t ENABLE ROW LEVEL SECURITY",
        "ALTER TABLE s.t ADD CONSTRAINT e EXCLUDE USING gist (a WITH =)",
        "CREATE POLICY p ON s.t USING (a > 0)",
        "CREATE RULE r AS ON INSERT TO s.t DO INSTEAD NOTHING",
        "CREATE STATISTICS s.st ON a, b FROM s.t",
        "COMMENT ON CONSTRAINT k ON s.t IS 'x'",
    ];
    let others = "\nALTER TABLE s.t ATTACH PARTITION u DEFAULT;\nCOMMENT ON FUNCTION f() IS 'x';\nCOMMENT ON TRIGGER g ON u IS 'x';\nALTER INDEX i SET (fillfactor=50);\nCOMMENT ON CONSTRAINT z ON DOMAIN d IS 'x';";
    for create in ["CREATE TABLE s.t (a int, b int, CONSTRAINT k CHECK (a > 0));", "CREATE UNLOGGED TABLE s.t (a int, b int, CONSTRAINT k CHECK (a > 0));"] {
        let project = format!("{create}\n{};{}", extra.join(";\n"), others);
        let d = ds("");
        let o = CompareOptions { ds: &d, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
        let (p, db) = (sch(&project), sch(""));
        let cmp = compare(&p, &db, None, &o);
        let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
        let made = plan(&p, &db, &cmp, &ids, &PlanOptions::default(), &o, None).unwrap();
        let steps: Vec<&Step> = made.steps.iter().filter(|s| extra.iter().any(|e| s.sql.trim_end_matches(';') == *e)).collect();
        assert_eq!(steps.len(), 6, "{:#?}", made.steps);
        assert!(steps.iter().all(|s| s.item.as_ref() == Some(&ids[0])));
        assert_eq!(made.steps.iter().filter(|s| s.sql.contains("FUNCTION") || s.sql.contains("ATTACH") || s.sql.contains(" u ") || s.sql.contains("INDEX i")).count(), 0);
        // The table is there: nothing of it is run again.
        let changed = sch(&project.replace("b int,", "b int, c int,"));
        // What is compared one by one comes also where the table is.
        let whole = Dialect::Postgres.script_language().unwrap().migrate(&sch(create), &sch(&project), &Renames::default(), &PlanOptions::default(), Some("18.1"), &plain);
        assert_eq!(steps_sql(&whole.steps), ["ALTER TABLE s.t ENABLE ROW LEVEL SECURITY;", "CREATE POLICY p ON s.t USING (a > 0);", "CREATE RULE r AS ON INSERT TO s.t DO INSTEAD NOTHING;", "CREATE STATISTICS s.st ON a, b FROM s.t;", "COMMENT ON CONSTRAINT k ON s.t IS 'x';"]);
        assert!(!migrate(&sch(create), &changed, &Renames::default(), &PlanOptions::default(), &plain).0.iter().any(|s| s.sql.contains("EXCLUDE")));
    }
}

/// The comment of a view is a part of it. One of a view that is not there stays out.
#[test]
fn a_new_view_has_its_comment() {
    let d = ds("");
    let o = CompareOptions { ds: &d, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
    let with = "CREATE VIEW s.v AS SELECT 1 AS a; COMMENT ON VIEW s.v IS 'c'; CREATE MATERIALIZED VIEW s.m AS SELECT 1 AS a; COMMENT ON MATERIALIZED VIEW s.m IS 'c'; COMMENT ON VIEW s.other IS 'x';";
    let (p, db) = (sch(with), sch("CREATE MATERIALIZED VIEW s.m AS SELECT 1 AS a;"));
    let cmp = compare(&p, &db, None, &o);
    let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    let v = steps_sql(&plan(&p, &db, &cmp, &ids, &PlanOptions::default(), &o, None).unwrap().steps);
    assert_eq!(v.iter().filter(|s| s.starts_with("COMMENT")).collect::<Vec<_>>(), ["COMMENT ON MATERIALIZED VIEW s.m IS 'c';", "COMMENT ON VIEW s.v IS 'c';"], "{v:#?}");
    assert!(!v.iter().any(|s| s.contains("DROP")), "{v:#?}");
}

/// What has a comment is not made again for it.
#[test]
fn a_comment_changes_alone() {
    let d = ds("");
    let o = CompareOptions { ds: &d, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
    let made = |project: &str, db: &str| {
        let (p, db) = (sch(project), sch(db));
        let cmp = compare(&p, &db, None, &o);
        let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
        let made = plan(&p, &db, &cmp, &ids, &PlanOptions::default(), &o, None).unwrap();
        assert!(made.excluded.is_empty(), "{:?}", made.excluded);
        (ids, steps_sql(&made.steps).into_iter().filter(|s| !s.starts_with("SET ")).collect::<Vec<_>>())
    };
    let objects = "CREATE TYPE e AS ENUM ('a'); CREATE DOMAIN d AS int; CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql AS 'SELECT 1'; CREATE PROCEDURE p() LANGUAGE sql AS 'SELECT 1'; CREATE VIEW v AS SELECT 1 AS a;";
    let old = format!("{objects} ALTER TABLE v OWNER TO x; COMMENT ON TYPE e IS 'e'; COMMENT ON TYPE d IS 'd'; COMMENT ON FUNCTION f(integer) IS 'f'; COMMENT ON VIEW v IS 'v';");
    let new = format!("{objects} COMMENT ON TYPE e IS 'it''s'; COMMENT ON DOMAIN d IS 'd'; COMMENT ON PROCEDURE p IS 'p'; COMMENT ON VIEW v IS NULL;");
    let (ids, steps) = made(&new, &old);
    assert_eq!(ids, ["function:public.f", "function:public.p", "type:public.e", "view:public.v"]);
    assert_eq!(steps, ["COMMENT ON FUNCTION public.f(integer) IS NULL;", "COMMENT ON VIEW public.v IS NULL;", "COMMENT ON PROCEDURE public.p IS 'p';", "COMMENT ON TYPE public.e IS 'it''s';"]);
    // The same comment, with the arguments written in another way.
    assert!(made(&format!("{objects} COMMENT ON FUNCTION f IS 'f';"), &format!("{objects} COMMENT ON FUNCTION public.f(int) IS 'f';")).0.is_empty());
    // A function that has to be dropped gets its comment again.
    let f = |t: &str| format!("CREATE FUNCTION f() RETURNS {t} LANGUAGE sql AS 'SELECT 1'; COMMENT ON FUNCTION f() IS 'f';");
    let (_, steps) = made(&f("bigint"), &f("int"));
    assert!(steps[0].starts_with("DROP FUNCTION") && steps[1].starts_with("CREATE FUNCTION") && steps[2] == "COMMENT ON FUNCTION public.f() IS 'f';", "{steps:?}");
}

#[test]
fn a_check_or_a_not_null_becomes_valid_and_back() {
    let valid = "CREATE TABLE t (a int NOT NULL, CONSTRAINT k CHECK (a > 0));";
    let not = "CREATE TABLE t (a int); ALTER TABLE t ADD NOT NULL a NOT VALID; ALTER TABLE t ADD CONSTRAINT k CHECK (a > 0) NOT VALID;";
    let (nn, k) = ("ALTER TABLE public.t ADD NOT NULL a NOT VALID;", "ALTER TABLE public.t ADD CONSTRAINT k CHECK (a > 0) NOT VALID;");
    assert_eq!(mig(not, valid), ["ALTER TABLE public.t DROP CONSTRAINT k;", "ALTER TABLE public.t ALTER COLUMN a SET NOT NULL;", "ALTER TABLE public.t ADD CONSTRAINT k CHECK (a > 0);"]);
    assert_eq!(mig(valid, not), ["ALTER TABLE public.t DROP CONSTRAINT k;", "ALTER TABLE public.t ALTER COLUMN a DROP NOT NULL;", nn, k]);
    assert_eq!(mig("", not)[1..], [nn, k]);
    assert_eq!(mig("CREATE TABLE t ();", not), ["ALTER TABLE public.t ADD COLUMN a integer;", nn, k]);
    assert_eq!(mig("CREATE TABLE t (a int); ALTER TABLE t ADD NOT NULL a NOT VALID;", "CREATE TABLE t (a int);"), ["ALTER TABLE public.t ALTER COLUMN a DROP NOT NULL;"]);
    // Asked for in the plan too, it is said once and stays so.
    let steps = mig_full("CREATE TABLE t (a int);", "CREATE TABLE t (a int); ALTER TABLE t ADD CONSTRAINT k CHECK (a > 0) NOT VALID;", &Renames::default(), &PlanOptions { not_valid: true, ..Default::default() }).0;
    assert_eq!(steps_sql(&steps), [k]);
}

#[test]
fn renames_in_a_schema_with_a_dot() {
    let d = sch("CREATE SCHEMA \"a.b\"; CREATE TABLE \"a.b\".t (id int PRIMARY KEY, d text); CREATE INDEX t_d ON \"a.b\".t (d); CREATE TABLE \"a.b\".c (t_id int CONSTRAINT c_fk REFERENCES \"a.b\".t (id));");
    let p = sch("CREATE SCHEMA \"a.b\";\n-- @prior t\nCREATE TABLE \"a.b\".u (id int CONSTRAINT t_pkey PRIMARY KEY,\n  -- @prior d\n  e text);\nCREATE INDEX t_d ON \"a.b\".u (e); CREATE TABLE \"a.b\".c (t_id int CONSTRAINT c_fk REFERENCES \"a.b\".u (id));");
    let ds = ds("");
    let o = CompareOptions { ds: &ds, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
    let cmp = compare(&p, &d, None, &o);
    let all: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    let steps = plan(&p, &d, &cmp, &all, &PlanOptions::default(), &o, None).unwrap().steps;
    assert_eq!(steps_sql(&steps), ["ALTER TABLE \"a.b\".t RENAME TO u;", "ALTER TABLE \"a.b\".u RENAME COLUMN d TO e;"]);
}

#[test]
fn objects_that_need_each_other_are_closed_at_the_end() {
    let body = |f: &str, returns: &str, what: &str| format!("CREATE FUNCTION public.{f}() RETURNS {returns} LANGUAGE sql BEGIN ATOMIC SELECT {what} FROM public.x; END;");
    let f = body("f", "bigint", "max(c)");
    let g = body("g", "boolean", "max(c) > 0");
    let to = format!("{f} {g} CREATE TABLE public.x (a int DEFAULT public.f(), c int DEFAULT 1, CONSTRAINT k CHECK (public.g()));");
    let end = ["ALTER TABLE public.x ALTER COLUMN a SET DEFAULT public.f();", "ALTER TABLE public.x ADD CONSTRAINT k CHECK (public.g());"];
    let (v, script) = (mig("", &to), open_schema_core::ddl::full_script(&sch(&to)).unwrap());
    assert_eq!(v[0], "CREATE TABLE public.x (a int, c int DEFAULT 1);");
    assert_eq!(v[3..], end);
    assert_eq!(script[1..], v);
    // Columns added to a table that is there: the one that the function reads goes first.
    let v = mig("CREATE TABLE public.x (z int);", &format!("{f} CREATE TABLE public.x (z int, a int DEFAULT public.f(), c int);"));
    assert_eq!([&v[0], &v[2]], ["ALTER TABLE public.x ADD COLUMN c integer;", "ALTER TABLE public.x ADD COLUMN a integer DEFAULT public.f();"]);

    // Tables kept as text, with every way to write the key.
    let two = |key: &str| format!("CREATE UNLOGGED TABLE public.a (a int PRIMARY KEY, b int {key}); CREATE UNLOGGED TABLE public.b (b int PRIMARY KEY, a int REFERENCES public.a (a));");
    for (key, add) in [
        ("NOT NULL REFERENCES public.b (b) DEFERRABLE INITIALLY DEFERRED DEFAULT 3", "ADD FOREIGN KEY (b) REFERENCES public.b (b) DEFERRABLE INITIALLY DEFERRED;"),
        (", CONSTRAINT \"K\" FOREIGN KEY (b) REFERENCES public.b ON DELETE CASCADE", "ADD CONSTRAINT \"K\" FOREIGN KEY (b) REFERENCES public.b ON DELETE CASCADE;"),
    ] {
        for v in [mig("", &two(key)), open_schema_core::ddl::full_script(&sch(&two(key))).unwrap()[1..].to_vec()] {
            assert!(v.len() == 3 && !v[0].contains("public.b") && v[2] == format!("ALTER TABLE public.a {add}"), "{v:#?}");
            assert_eq!(key.contains("DEFAULT 3"), v[0].contains("NOT NULL DEFAULT 3"), "{v:#?}");
        }
    }
    // A key to itself closes no circle.
    let own = "CREATE UNLOGGED TABLE public.a (a int PRIMARY KEY, b int REFERENCES public.a (a));";
    assert_eq!(mig("", own), [own]);
}

#[test]
fn an_index_that_calls_a_function_on_the_rows_goes_before_both() {
    let from = "CREATE TABLE public.a (i int, CONSTRAINT k CHECK (public.f(a.*) > 0), CONSTRAINT l CHECK (i > 0)); CREATE FUNCTION public.f(q public.a) RETURNS int LANGUAGE sql IMMUTABLE AS 'SELECT 1'; CREATE INDEX i ON public.a (public.f(a.*)); CREATE INDEX j ON public.a (i);";
    assert_eq!(mig(from, ""), ["DROP INDEX public.i;", "ALTER TABLE public.a DROP CONSTRAINT k;", "DROP FUNCTION public.f(public.a);", "DROP TABLE public.a;"]);
}

#[test]
fn a_function_created_again_gets_back_its_owner_and_privileges() {
    let f = |name: &str, takes: &str, returns: &str| format!("CREATE FUNCTION public.{name}({takes}) RETURNS {returns} LANGUAGE sql AS 'SELECT 1';");
    let table = "CREATE TABLE public.t (a int);";
    let mut from = sch(&format!("{table} {} {}", f("f", "a integer, b character varying", "integer"), f("g", "a integer", "integer")));
    let rights = FunctionRights { owner: "Boss".into(), granted: vec![(None, false), (Some("app".into()), true)], revoked: vec![Some("other".into())] };
    let lang = from.dialect.script_language().unwrap();
    for (name, takes) in [("public.f", "a int, b varchar"), ("public.g", "a int")] {
        let key = lang.function_signature(&format!("CREATE FUNCTION {name}({takes}) RETURNS int LANGUAGE sql AS ''")).unwrap();
        from.function_rights.insert(key, rights.clone());
    }
    assert_eq!(from.function_rights.keys().collect::<Vec<_>>(), ["f(int4, varchar)", "g(int4)"]);
    assert_eq!(lang.function_signature("CREATE PROCEDURE s.p(OUT x int, a s.e[], b public.e, c numeric(5,2)) LANGUAGE sql AS ''").as_deref(), Some("s.p(s.e[], e, numeric)"));
    assert_eq!(lang.function_signature("SELECT 1"), None);

    // One returns another type, the other takes another one: that is a new function.
    let to = sch(&format!("{table} {} {}", f("f", "a t.a%TYPE, b varchar(9)", "bigint"), f("g", "a text", "integer")));
    let (steps, _) = migrate(&from, &to, &Renames::default(), &PlanOptions::default(), &|r| r.to_string());
    let v = steps_sql(&steps);
    let on = "FUNCTION public.f(t.a%type, varchar(9))".to_string();
    let end: Vec<&String> = v.iter().filter(|s| ["ALTER", "REVOKE", "GRANT"].iter().any(|w| s.starts_with(w))).collect();
    assert_eq!(end, [&format!("ALTER {on} OWNER TO \"Boss\";"), &format!("REVOKE ALL ON {on} FROM other;"), &format!("GRANT EXECUTE ON {on} TO PUBLIC;"), &format!("GRANT EXECUTE ON {on} TO app WITH GRANT OPTION;")], "{v:#?}");
    let drop = find(&steps, "DROP FUNCTION public.f(");
    assert!(!drop.destructive && drop.note.as_ref().unwrap().contains("same privileges"), "{drop:?}");
    // Another parameter is another function, and an overload can go: the plan does not say that all is kept.
    assert_eq!(find(&steps, "DROP FUNCTION public.g(").note, None);
    let two = |more: &str| sch(&format!("{} {more}", f("f", "a int, b varchar", if more.is_empty() { "bigint" } else { "int" })));
    let mut both = two(&f("f", "a date", "int"));
    both.function_rights = ["f(int4, varchar)", "f(date)"].map(|n| (n.to_string(), rights.clone())).into();
    let (steps, _) = migrate(&both, &two(""), &Renames::default(), &PlanOptions::default(), &|r| r.to_string());
    assert!(find(&steps, "DROP FUNCTION public.f(date)").note.is_none() && steps_sql(&steps).iter().any(|s| s.starts_with("GRANT")), "{steps:#?}");
    // Nothing is given to a function that stays, and it is never a difference.
    assert_eq!(migrate(&from, &from, &Renames::default(), &PlanOptions::default(), &|r| r.to_string()).0, []);
}

/// The whole plan from a database to a Project: policies and row level security are parts of the table there.
fn whole(db: &str, project: &str, d: &Datasource) -> Plan {
    let mut p = plan_all(project, db, None, &opts(d));
    p.steps.retain(|s| !s.sql.starts_with("SET "));
    p
}

fn whole_sql(db: &str, project: &str) -> Vec<String> {
    steps_sql(&whole(db, project, &ds("")).steps)
}

#[test]
fn row_level_security_goes_on_and_off_word_by_word() {
    let t = "CREATE TABLE s.t (a int);\n";
    let on = format!("{t}ALTER TABLE s.t ENABLE ROW LEVEL SECURITY;\nALTER TABLE s.t FORCE ROW LEVEL SECURITY;");
    let enabled = format!("{t}ALTER TABLE s.t ENABLE ROW LEVEL SECURITY;");
    assert_eq!(whole_sql(&enabled, &on), ["ALTER TABLE s.t FORCE ROW LEVEL SECURITY;"]);
    let steps = whole(&on, t, &ds("")).steps;
    let off: Vec<_> = steps.iter().filter(|s| s.item.is_some()).map(|s| (s.sql.as_str(), s.destructive, s.note.is_some())).collect();
    assert_eq!(off, [("ALTER TABLE s.t DISABLE ROW LEVEL SECURITY;", true, true), ("ALTER TABLE s.t NO FORCE ROW LEVEL SECURITY;", true, true)]);
}

#[test]
fn a_policy_is_compared_by_what_it_says() {
    let t = "CREATE TABLE s.t (a int);\n";
    let same = |a: &str, b: &str| whole_sql(&format!("{t}{a};"), &format!("{t}{b};")).is_empty();
    // What PostgreSQL gives when nothing is said, the name of the table before its columns, the order of the roles.
    assert!(same("CREATE POLICY p ON s.t USING (a > 1)", "CREATE POLICY p ON s.t AS PERMISSIVE FOR ALL TO public USING (t.a > 1)"));
    assert!(same("CREATE POLICY p ON s.t USING (s.t.a > 1)", "CREATE POLICY p ON s.t USING (a > 1)"));
    assert!(same("CREATE POLICY p ON s.t TO x, y USING (true)", "CREATE POLICY p ON s.t TO y, x USING (true)"));
    for other in ["AS RESTRICTIVE USING (a > 1)", "FOR SELECT USING (a > 1)", "TO CURRENT_ROLE USING (a > 1)", "TO CURRENT_USER USING (a > 1)", "TO SESSION_USER USING (a > 1)", "USING (a > 1) WITH CHECK (a > 2)", "USING (a > (SELECT 1))"] {
        let new = format!("CREATE POLICY p ON s.t {other}");
        assert_eq!(whole_sql(&format!("{t}CREATE POLICY p ON s.t USING (a > 1);"), &format!("{t}{new};")), ["DROP POLICY p ON s.t;".to_string(), format!("{new};")], "{other}");
    }
    // The one that goes is marked: who sees the rows changes.
    let steps = whole(&format!("{t}CREATE POLICY p ON s.t USING (a > 1);"), t, &ds("")).steps;
    let gone = steps.iter().find(|s| s.sql == "DROP POLICY p ON s.t;").unwrap();
    assert!(gone.destructive && gone.note.is_some());
}

#[test]
fn a_policy_is_created_with_the_roles_of_the_database() {
    let t = "CREATE TABLE s.t (a int);\n";
    let to = |sql: &str| whole(t, &format!("{t}{sql};"), &ds("  role_map: {app: app_dev}\n")).steps;
    assert_eq!(steps_sql(&to("CREATE POLICY p ON s.t TO app USING (a > 1)")), ["CREATE POLICY p ON s.t TO app_dev USING (a > 1);"]);
    // Without a role to change, the words of the Project.
    assert_eq!(steps_sql(&to("CREATE POLICY p ON s.t   TO other USING (a > 1)")), ["CREATE POLICY p ON s.t   TO other USING (a > 1);"]);
}

#[test]
fn a_policy_leaves_before_what_it_uses() {
    let at = |steps: &[String], sql: &str| steps.iter().position(|s| s.starts_with(sql)).unwrap_or_else(|| panic!("{sql}: {steps:?}"));
    let t = "CREATE TABLE s.t (a int);\n";
    for (used, by, drop) in [
        ("CREATE FUNCTION s.f(int) RETURNS boolean LANGUAGE sql AS 'SELECT true';", "s.f(a)", "DROP FUNCTION"),
        ("CREATE TABLE s.u (b int);", "a IN (SELECT b FROM s.u)", "DROP TABLE"),
        ("CREATE VIEW s.v AS SELECT 1 AS b;", "a IN (SELECT b FROM s.v)", "DROP VIEW"),
        ("CREATE TYPE s.e AS ENUM ('x');", "'x'::s.e = 'x'::s.e", "DROP TYPE"),
    ] {
        let steps = whole_sql(&format!("{used}\n{t}CREATE POLICY p ON s.t USING ({by});"), t);
        assert!(at(&steps, "DROP POLICY p ON s.t") < at(&steps, drop), "{steps:?}");
    }
    // It goes with its table, without a statement of its own.
    let steps = whole_sql(&format!("{t}CREATE POLICY p ON s.t USING (a > 1);"), "");
    assert_eq!(steps, ["DROP TABLE s.t;"]);
    // Two tables that go, one named by the policy of the other: first the policy.
    let steps = whole_sql(&format!("CREATE TABLE s.a (b int);\n{t}CREATE POLICY p ON s.t USING (a IN (SELECT b FROM s.a));"), "");
    assert_eq!(at(&steps, "DROP POLICY p ON s.t"), 0, "{steps:?}");
}

#[test]
fn a_function_that_a_policy_calls_stays() {
    let t = "CREATE TABLE s.t (a int);\n";
    let f = "CREATE FUNCTION s.f(int) RETURNS boolean LANGUAGE sql AS 'SELECT true';\n";
    let p = "CREATE POLICY p ON s.t USING (s.f(a));";
    let made = whole(&format!("{f}{t}{p}"), &format!("{t}{p}"), &ds(""));
    let left = &made.excluded;
    assert_eq!(steps_sql(&made.steps), Vec::<String>::new());
    assert_eq!(left.len(), 1);
    assert!(left[0].0.starts_with("function:s.f") && left[0].1.contains("policy p"), "{left:?}");
}

#[test]
fn rules_and_statistics_are_compared_by_what_they_say() {
    let t = "CREATE TABLE public.t (a int, b int);\n";
    let same = |a: &str, b: &str| whole_sql(&format!("{t}{a};"), &format!("{t}{b};")).is_empty();
    assert!(same("CREATE RULE r AS ON INSERT TO t DO ALSO NOTHING", "CREATE OR REPLACE RULE r AS ON INSERT TO public.t DO NOTHING"));
    assert!(!same("CREATE RULE r AS ON INSERT TO t DO INSTEAD NOTHING", "CREATE RULE r AS ON INSERT TO t DO NOTHING"));
    assert!(same("CREATE STATISTICS st ON a, b FROM t", "CREATE STATISTICS public.st (mcv, dependencies, ndistinct) ON b, a FROM public.t"));
    assert!(same("CREATE STATISTICS st ON b, (a + 1) FROM t", "CREATE STATISTICS st ON (t.a + 1), b FROM t"));
    assert!(!same("CREATE STATISTICS st ON (a + 1) FROM t", "CREATE STATISTICS st ON (a + 2) FROM t"));
    assert!(!same("CREATE STATISTICS st (mcv) ON a, b FROM t", "CREATE STATISTICS st ON a, b FROM t"));
    // Dropped with a confirmation; changed, without.
    let steps = |db: &str, project: &str| whole(&format!("{t}{db}"), &format!("{t}{project}"), &ds("")).steps.into_iter().map(|s| (s.sql, s.destructive)).collect::<Vec<_>>();
    let both = "CREATE RULE \"R 1\" AS ON DELETE TO t DO INSTEAD NOTHING; CREATE SCHEMA o; CREATE STATISTICS o.st ON a, b FROM t;";
    assert_eq!(steps(both, "CREATE SCHEMA o;"), [("DROP RULE \"R 1\" ON public.t;".to_string(), true), ("DROP STATISTICS o.st;".to_string(), true)]);
    assert_eq!(steps("CREATE STATISTICS st ON a, b FROM t;", "CREATE STATISTICS st (mcv) ON a, b FROM t;"), [("DROP STATISTICS public.st;".to_string(), false), ("CREATE STATISTICS st (mcv) ON a, b FROM t;".to_string(), false)]);
}

#[test]
fn rules_and_statistics_follow_a_new_name_and_hold_their_columns() {
    let parts = "CREATE RULE r AS ON UPDATE TO s.t WHERE old.a > 1 DO ALSO INSERT INTO s.l (a) VALUES (new.\"a\");\nCREATE STATISTICS s.st ON a, b, (a + b) FROM s.t;";
    let l = "CREATE TABLE s.l (a int);";
    let db = format!("CREATE TABLE s.t (a int, b int); {l}\n{parts}");
    let renamed = format!("-- @prior t\nCREATE TABLE s.t2 (\n  -- @prior a\n  a2 int,\n  b int\n); {l}\n{}", parts.replace("s.t ", "s.t2 ").replace("s.t;", "s.t2;").replace("old.a", "old.a2").replace("new.\"a\"", "new.a2").replace("ON a, b, (a", "ON a2, b, (a2"));
    let steps = whole_sql(&db, &renamed);
    assert!(steps.len() == 2 && steps.iter().all(|s| s.contains("RENAME")), "{steps:#?}");

    let d = ds("");
    let o = CompareOptions { ds: &d, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
    let (rule, statistics) = parts.split_once('\n').unwrap();
    for (kept, why) in [(rule, "The rule r uses the column"), (statistics, "The statistics st use the column")] {
        let (p, b) = (sch(&format!("CREATE TABLE s.t (b int); {l}")), sch(&format!("CREATE TABLE s.t (a int, b int); {l}\n{kept}")));
        let made = plan(&p, &b, &compare(&p, &b, None, &o), &["column:s.t.a".into()], &PlanOptions::default(), &o, None).unwrap();
        assert!(made.steps.is_empty() && made.excluded[0].1.starts_with(why), "{made:#?}");
    }
    // A function that they call stays too.
    let f = "CREATE FUNCTION s.f(i int) RETURNS int LANGUAGE sql IMMUTABLE AS 'SELECT 1';";
    for (part, why) in [("CREATE RULE r AS ON UPDATE TO s.t WHERE s.f(old.a) > 1 DO INSTEAD NOTHING;", "The rule r uses it"), ("CREATE STATISTICS s.st ON a, s.f(b) FROM s.t;", "The statistics st use it")] {
        let t = "CREATE TABLE s.t (a int, b int);";
        let (p, b) = (sch(t), sch(&format!("{t} {f} {part}")));
        let cmp = compare(&p, &b, None, &o);
        let id = all_ids(&cmp).into_iter().find(|i| i.starts_with("function:")).unwrap();
        let made = plan(&p, &b, &cmp, &[id], &PlanOptions::default(), &o, None).unwrap();
        assert!(made.steps.is_empty() && made.excluded[0].1.starts_with(why), "{made:#?}");
    }
}

#[test]
fn a_rule_that_writes_leaves_before_a_new_type_and_a_view_keeps_its_own() {
    let l = "CREATE TABLE s.l (a int);";
    let rule = "CREATE RULE r AS ON INSERT TO s.t DO ALSO INSERT INTO s.l VALUES (new.a);\nCREATE RULE n AS ON DELETE TO s.t DO INSTEAD NOTHING;\nCREATE STATISTICS s.st ON a, b FROM s.t;";
    let steps = whole_sql(&format!("CREATE TABLE s.t (a int, b int); {l}\n{rule}"), &format!("CREATE TABLE s.t (a bigint, b int); {l}\n{rule}"));
    assert_eq!(steps.first().map(String::as_str), Some("DROP RULE r ON s.t;"), "{steps:#?}");
    assert!(steps.last().unwrap().starts_with("CREATE RULE r ") && !steps.iter().any(|s| s.contains("RULE n") || s.contains("STATISTICS")), "{steps:#?}");
    // The view cannot be replaced: its rule comes back with it.
    let view = |columns: &str| format!("CREATE TABLE s.t (a int, b int); CREATE VIEW s.v AS SELECT {columns} FROM s.t;\nCREATE RULE vr AS ON INSERT TO s.v DO INSTEAD INSERT INTO s.t (a) VALUES (new.a);");
    let steps = whole_sql(&view("a, b"), &view("a"));
    assert!(steps.iter().any(|s| s.starts_with("DROP VIEW")) && steps.iter().filter(|s| s.starts_with("CREATE RULE vr ")).count() == 1, "{steps:#?}");
    // It is written in the file of the view.
    let files = open_schema_core::project::layout::render_schema(&sch(&view("a")), &BTreeSet::new());
    assert!(files["schema/s/views/v.sql"].contains("CREATE RULE vr") && !files["schema/s/t.sql"].contains("RULE"), "{files:#?}");
}

#[test]
fn a_trigger_and_a_rule_are_disabled_word_by_word() {
    let t = "CREATE TABLE s.t (a int, b int);\nCREATE TRIGGER g BEFORE UPDATE OF a ON s.t FOR EACH ROW EXECUTE FUNCTION s.f();\nCREATE TRIGGER \"H h\" AFTER INSERT ON s.t FOR EACH ROW EXECUTE FUNCTION s.f();\nCREATE RULE r AS ON INSERT TO s.t DO INSTEAD NOTHING;\n";
    let steps = |db: &str, project: &str| whole(&format!("{t}{db}"), &format!("{t}{project}"), &ds("")).steps.into_iter().map(|s| (s.sql, s.destructive, s.item.unwrap())).collect::<Vec<_>>();
    let off = "ALTER TABLE s.t DISABLE TRIGGER \"H h\";\nALTER TABLE s.t DISABLE RULE r;";
    let one = |sql: &str, destructive: bool, item: &str| (sql.to_string(), destructive, item.to_string());
    assert_eq!(steps("", off), [one("ALTER TABLE s.t DISABLE RULE r;", true, "rule:s.t:r"), one("ALTER TABLE s.t DISABLE TRIGGER \"H h\";", true, "trigger:s.t")]);
    assert_eq!(steps(off, ""), [one("ALTER TABLE s.t ENABLE RULE r;", false, "rule:s.t:r"), one("ALTER TABLE s.t ENABLE TRIGGER \"H h\";", false, "trigger:s.t")]);
    assert_eq!(steps("", "ALTER TABLE s.t ENABLE ALWAYS TRIGGER g;"), [one("ALTER TABLE s.t ENABLE ALWAYS TRIGGER g;", false, "trigger:s.t")]);
    assert_eq!(steps("", "ALTER TABLE s.t ENABLE REPLICA RULE r;\nALTER TABLE s.t ENABLE ALWAYS TRIGGER g;")[0], one("ALTER TABLE s.t ENABLE REPLICA RULE r;", true, "rule:s.t:r"));
    // What is there anyway.
    assert_eq!(steps("", "ALTER TABLE s.t ENABLE TRIGGER g;\nALTER TABLE s.t ENABLE RULE r;"), []);
    // All of them, or one that is not there, say nothing of one trigger.
    assert_eq!(steps("", "ALTER TABLE s.t DISABLE TRIGGER USER;"), []);
}

#[test]
fn what_is_created_again_stays_disabled() {
    let parts = "CREATE TRIGGER g BEFORE UPDATE OF a ON s.t FOR EACH ROW EXECUTE FUNCTION s.f();\nCREATE RULE r AS ON UPDATE TO s.t WHERE old.a > 1 DO INSTEAD NOTHING;\nALTER TABLE s.t DISABLE TRIGGER g;\nALTER TABLE s.t ENABLE ALWAYS RULE r;";
    let steps = whole(&format!("CREATE TABLE s.t (a int);\n{parts}"), &format!("CREATE TABLE s.t (a bigint);\n{parts}"), &ds("")).steps;
    let at = |word: &str| steps.iter().position(|s| s.sql.starts_with(word)).unwrap_or_else(|| panic!("{word}: {steps:#?}"));
    assert!(at("DROP TRIGGER g") < at("CREATE TRIGGER g") && at("CREATE TRIGGER g") < at("ALTER TABLE s.t DISABLE TRIGGER g"), "{steps:#?}");
    assert!(at("DROP RULE r") < at("CREATE RULE r") && at("CREATE RULE r") < at("ALTER TABLE s.t ENABLE ALWAYS RULE r"), "{steps:#?}");
    assert!(steps.iter().all(|s| !s.destructive), "{steps:#?}");
    // A table with a new name keeps them as they are, and a new one gets them.
    let renamed = format!("-- @prior t\nCREATE TABLE s.t2 (a int);\n{}", parts.replace("s.t ", "s.t2 "));
    assert_eq!(whole_sql(&format!("CREATE TABLE s.t (a int);\n{parts}"), &renamed), ["ALTER TABLE s.t RENAME TO t2;"]);
    let new = whole("", &format!("CREATE TABLE s.t (a int);\n{parts}"), &ds("")).steps;
    assert!(new.iter().any(|s| s.sql.contains("DISABLE TRIGGER g") && !s.destructive) && new.last().unwrap().sql.contains("TRIGGER g"), "{new:#?}");
}

#[test]
fn a_comment_is_a_part_of_its_trigger_rule_policy_statistics_or_sequence() {
    let t = "CREATE TABLE s.t (a int, b int);\nCREATE SEQUENCE s.q;\nCREATE TRIGGER \"G g\" BEFORE UPDATE OF a ON s.t FOR EACH ROW EXECUTE FUNCTION s.f();\nCREATE RULE r AS ON INSERT TO s.t DO INSTEAD NOTHING;\nCREATE POLICY p ON s.t USING (a > 1);\nCREATE STATISTICS o.st ON a, b FROM s.t;\n";
    let on = ["SEQUENCE s.q", "TRIGGER \"G g\" ON s.t", "RULE r ON s.t", "POLICY p ON s.t", "STATISTICS o.st"];
    let ids = ["sequence:s.q", "trigger:s.t", "rule:s.t:r", "policy:s.t:p", "statistics:s.t:o.st"];
    let steps = |db: &str, project: &str| whole(&format!("{t}{db}"), &format!("{t}{project}"), &ds("")).steps.into_iter().map(|s| (s.sql, s.destructive, s.item.unwrap())).collect::<Vec<_>>();
    for (on, id) in on.iter().zip(ids) {
        let one = |text: &str| format!("COMMENT ON {on} IS {text};");
        assert_eq!(steps("", &one("'it''s'")), [(one("'it''s'"), false, id.to_string())]);
        assert_eq!(steps(&one("'x'"), &one("'y'")), [(one("'y'"), false, id.to_string())]);
        assert_eq!(steps(&one("'x'"), ""), [(one("NULL"), false, id.to_string())]);
        assert_eq!(steps(&one("'x'"), &one("'x'")), []);
        // On a new table, and of what is created again.
        let new = whole_sql("", &format!("{t}{}", one("'x'")));
        assert_eq!(new.last(), Some(&one("'x'")), "{new:#?}");
    }
    let all: String = on.iter().map(|on| format!("COMMENT ON {on} IS 'x';\n")).collect();
    let made = whole_sql(&format!("{t}{all}"), &format!("{}{all}", t.replace("(a int,", "(a bigint,")));
    let of = |word: &str| made.iter().filter(|s| s.starts_with(word)).count();
    // The statistics and the sequence are not made again.
    assert_eq!((of("CREATE "), of("COMMENT ON TRIGGER"), of("COMMENT ON RULE"), of("COMMENT ON POLICY"), of("COMMENT")), (2, 1, 0, 1, 2), "{made:#?}");
    // With a new name of the table they stay.
    let renamed = format!("{t}{all}").replace("CREATE TABLE s.t", "-- @prior t\nCREATE TABLE s.t2").replace(" ON s.t", " ON s.t2").replace("TO s.t ", "TO s.t2 ").replace("FROM s.t;", "FROM s.t2;");
    assert_eq!(whole_sql(&format!("{t}{all}"), &renamed), ["ALTER TABLE s.t RENAME TO t2;"]);
    // Of what is not there: a statement without a name.
    let lost = sch("CREATE TABLE s.t (a int);\nCOMMENT ON TRIGGER g ON s.t IS 'x';\nCOMMENT ON SEQUENCE s.none IS 'x';\nCOMMENT ON POLICY p ON s.t IS NULL;");
    assert!(lost.opaque.len() == 3 && lost.opaque.iter().all(|o| o.name.is_none() && o.kind == "other"), "{:#?}", lost.opaque);
    // They are in the file of their object, and last in a script.
    let files = open_schema_core::project::layout::render_schema(&sch(&format!("{t}{all}")), &BTreeSet::new());
    assert_eq!((files["schema/s/t.sql"].matches("COMMENT ON").count(), files["schema/s/_schema.sql"].matches("COMMENT ON").count()), (4, 1), "{files:#?}");
    let script = Dialect::Postgres.script_language().unwrap().full_script(&sch(&format!("{all}{t}")));
    assert!(script[script.len() - 5..].iter().all(|s| s.starts_with("COMMENT ON")), "{script:#?}");
}

#[test]
fn a_comment_is_a_part_of_its_index_or_constraint() {
    let u = "CREATE TABLE s.u (id int CONSTRAINT u_pk PRIMARY KEY);\n";
    let t = format!("{u}CREATE TABLE s.t (a int, b int, CONSTRAINT k CHECK (a > 0));\nALTER TABLE s.t ADD CONSTRAINT fk FOREIGN KEY (b) REFERENCES s.u (id);\nCREATE INDEX \"I i\" ON s.t (a);\n");
    let on = ["CONSTRAINT k ON s.t", "CONSTRAINT fk ON s.t", "INDEX s.\"I i\""];
    let ids = ["constraint:s.t:k", "fk:s.t:fk", "index:s.t:I i"];
    let steps = |db: &str, project: &str| whole(&format!("{t}{db}"), &format!("{t}{project}"), &ds("")).steps.into_iter().map(|s| (s.sql, s.destructive, s.item.unwrap())).collect::<Vec<_>>();
    for (on, id) in on.iter().zip(ids) {
        let one = |text: &str| format!("COMMENT ON {on} IS {text};");
        let read = sch(&format!("{t}{}", one("'x'")));
        assert!(read.opaque.is_empty(), "{:?}", read.opaque);
        assert_eq!(steps("", &one("'it''s'")), [(one("'it''s'"), false, id.to_string())]);
        assert_eq!(steps(&one("'x'"), &one("'y'")), [(one("'y'"), false, id.to_string())]);
        assert_eq!(steps(&one("'x'"), ""), [(one("NULL"), false, id.to_string())]);
        assert_eq!(steps(&one("'x'"), &one("'x'")), []);
        assert_eq!(whole_sql("", &format!("{t}{}", one("'x'"))).last(), Some(&one("'x'")));
    }
    let all: String = on.iter().map(|on| format!("COMMENT ON {on} IS 'x';\n")).collect();
    // One that changes is made again, and says it again; the others stay.
    let made = whole_sql(&format!("{t}{all}"), &format!("{}{all}", t.replace("a > 0", "a > 1").replace("ON s.t (a)", "ON s.t (a, b)")));
    let said: Vec<&String> = made.iter().filter(|s| s.starts_with("COMMENT")).collect();
    assert_eq!(said, ["COMMENT ON CONSTRAINT k ON s.t IS 'x';", "COMMENT ON INDEX s.\"I i\" IS 'x';"], "{made:#?}");
    let renamed = format!("{t}{all}").replace("CREATE TABLE s.t ", "-- @prior t\nCREATE TABLE s.t2 ").replace(" ON s.t", " ON s.t2").replace("TABLE s.t ADD", "TABLE s.t2 ADD");
    assert_eq!(whole_sql(&format!("{t}{all}"), &renamed), ["ALTER TABLE s.t RENAME TO t2;"]);
    // An index made out of the transaction gets it after, there.
    let d = ds("");
    let o = CompareOptions { ds: &d, manage_grants: false, ignore: vec![], lint_errors: BTreeSet::new() };
    let (p, b) = (sch(&format!("{t}{all}")), sch(&t.replace("CREATE INDEX \"I i\" ON s.t (a);\n", "")));
    let cmp = compare(&p, &b, None, &o);
    let made = plan(&p, &b, &cmp, &all_ids(&cmp), &PlanOptions { concurrently: true, ..PlanOptions::default() }, &o, None).unwrap().steps;
    let at = made.iter().position(|s| s.sql.starts_with("CREATE INDEX CONCURRENTLY")).unwrap();
    assert!(made[at + 1].sql.starts_with("COMMENT ON INDEX") && made[at + 1].phase == made[at].phase, "{made:#?}");
    // What is written is read back; the index of a key, or one that is not there, has no place for it.
    let files = open_schema_core::project::layout::render_schema(&sch(&format!("{t}{all}")), &BTreeSet::new());
    assert_eq!(sch(&files["schema/s/t.sql"]).tables.values().next(), sch(&format!("{t}{all}")).tables.get(&QName::new("s", "t")));
    assert_eq!(sch(&format!("{t}COMMENT ON INDEX s.u_pk IS 'x';\nCOMMENT ON CONSTRAINT z ON s.t IS 'x';")).opaque.iter().filter(|o| o.name.is_none()).count(), 2);
}

#[test]
fn a_table_kept_as_text_has_the_comments_of_its_parts() {
    let t = "CREATE TABLE public.p (a int, CONSTRAINT k CHECK (a > 0)) PARTITION BY LIST (a);\nALTER TABLE public.p ADD CONSTRAINT k2 CHECK (a < 9);\nCREATE INDEX i ON public.p (a);\n";
    let on = ["CONSTRAINT k ON public.p", "CONSTRAINT k2 ON public.p", "INDEX public.i"];
    let all: String = on.iter().map(|on| format!("COMMENT ON {on} IS 'x';\n")).collect();
    let (db, project) = (t.to_string(), format!("{t}{all}"));
    let made = whole(&db, &project, &ds("")).steps;
    assert!(made.len() == 3 && made.iter().all(|s| s.sql.starts_with("COMMENT ON") && s.item.as_deref() == Some("table-text:public.p")), "{made:#?}");
    assert!(whole_sql(&project, &db).iter().all(|s| s.ends_with(" IS NULL;")));
    assert_eq!(whole_sql(&project, &project.replace("INDEX public.i IS", "INDEX i IS")), Vec::<String>::new());
    assert_eq!(whole_sql("", &project).iter().filter(|s| s.starts_with("COMMENT ON")).count(), 3);
}

#[test]
fn a_not_null_has_the_name_it_was_given() {
    let table = |b: &str| format!("CREATE TABLE s.t (a int, b int{b});");
    let named = |n: &str| table(&format!(" CONSTRAINT {n} NOT NULL"));
    let changes = |db: &str, project: &str| compare(&sch(project), &sch(db), None, &opts(&ds(""))).changes.len();
    let at = |version: &str, db: &str, project: &str| {
        let (p, d, ds) = (sch(project), sch(db), ds(""));
        let cmp = compare(&p, &d, None, &opts(&ds));
        let made = open_schema_core::plan::plan(&p, &d, &cmp, &all_ids(&cmp), &PlanOptions::default(), &opts(&ds), Some(version)).unwrap();
        steps_sql(&made.steps)
    };
    // It counts only where both sides have one.
    assert_eq!([changes(&named("x"), &table(" NOT NULL")), changes(&table(" NOT NULL"), &named("x")), changes(&named("x"), &named("x")), changes(&named("x"), &named("y"))], [0, 0, 0, 1]);
    assert_eq!(at("18.1", &named("x"), &named("\"Y y\"")), ["ALTER TABLE s.t RENAME CONSTRAINT x TO \"Y y\";"]);
    // One that is new has it from 18.
    assert_eq!(at("18.1", &table(""), &named("x")), ["ALTER TABLE s.t ADD CONSTRAINT x NOT NULL b;"]);
    assert_eq!(at("17.4", &table(""), &named("x")), ["ALTER TABLE s.t ALTER COLUMN b SET NOT NULL;"]);
    assert_eq!(at("18.1", &named("x"), &table("")), ["ALTER TABLE s.t ALTER COLUMN b DROP NOT NULL;"]);
    // Another change of the column does not touch it.
    let typed = table(" NOT NULL").replace("b int", "b bigint");
    assert_eq!(at("18.1", &named("x"), &typed), at("18.1", &table(" NOT NULL"), &typed));
    // Not valid, then valid under the same name.
    let not = format!("{} ALTER TABLE s.t ADD CONSTRAINT x NOT NULL b NOT VALID;", table(""));
    assert_eq!(at("18.1", &table(""), &not), ["ALTER TABLE s.t ADD CONSTRAINT x NOT NULL b NOT VALID;"]);
    assert_eq!(at("18.1", &not, &named("y")), ["ALTER TABLE s.t ALTER COLUMN b SET NOT NULL;", "ALTER TABLE s.t RENAME CONSTRAINT x TO y;"]);
    assert_eq!(at("18.1", &named("x"), &not), ["ALTER TABLE s.t ALTER COLUMN b DROP NOT NULL;", "ALTER TABLE s.t ADD CONSTRAINT x NOT NULL b NOT VALID;"]);
    // However it is written, it is read the same.
    let q = QName::new("s", "t");
    let read = |sql: &str| sch(sql).tables[&q].columns[1].not_null_name.clone();
    assert_eq!(read(&format!("{} ALTER TABLE s.t ADD CONSTRAINT x NOT NULL b;", table(""))), Some("x".into()));
    assert_eq!(read(&format!("{not} ALTER TABLE s.t ALTER b SET NOT NULL;")), Some("x".into()));
    assert_eq!(read(&format!("{} ALTER TABLE s.t ALTER b DROP NOT NULL;", named("x"))), None);
    // Of a table kept as text it is kept, not compared.
    let text = |s: String| s.replace(";", " PARTITION BY LIST (a);");
    assert_eq!(changes(&text(named("x")), &text(named("y"))), 0);
    // Synchronize takes that of the database, or leaves the one of the Project where the database has none.
    let synced = |db: &str, project: &str| {
        let (p, d, ds) = (sch(project), sch(db), ds(""));
        let cmp = compare(&p, &d, None, &opts(&ds));
        let choice = open_schema_core::compare::sync::SyncChoice { import: all_ids(&cmp), ..Default::default() };
        let mut state = open_schema_core::ops::State { tables: p.tables.clone(), ..Default::default() };
        for op in open_schema_core::compare::sync::sync_ops(&p, &d, &cmp, &choice).unwrap() {
            open_schema_core::ops::apply_model_op(&mut state, op).unwrap();
        }
        state.tables[&q].columns[1].not_null_name.clone()
    };
    assert_eq!(synced(&named("x"), &named("y")), Some("x".into()));
    assert_eq!(synced(&typed, &named("y")), Some("y".into()));
}

#[test]
fn the_index_of_a_partition_is_a_piece_with_its_name() {
    let p = "CREATE TABLE s.p (a int, b int) PARTITION BY RANGE (a);";
    let parts = "CREATE TABLE s.p1 PARTITION OF s.p FOR VALUES FROM (1) TO (2) PARTITION BY RANGE (b); CREATE TABLE s.p11 PARTITION OF s.p1 DEFAULT;";
    let whole = "CREATE INDEX a_whole ON s.p (lower(b::text), (a + b));";
    let named = "CREATE INDEX m1 ON s.p1 (lower(b::text), (a + b)); CREATE INDEX \"M 11\" ON s.p11 (lower(b::text), (a + b));";
    let project = format!("{p} {parts} {whole} {named}");
    let order = |v: &[String]| -> Vec<String> { v.iter().filter(|s| s.contains("INDEX")).map(|s| s.split(" ON ").next().unwrap().replace("CREATE INDEX ", "")).collect() };
    // Made before what they are pieces of.
    let first = ["\"M 11\"", "m1", "a_whole"];
    assert_eq!(order(&open_schema_core::ddl::full_script(&sch(&project)).unwrap()), first);
    assert_eq!(order(&whole_sql("", &project)), first);
    // Where the whole one is there already, a new partition has its piece: it takes the name, from the top down.
    let made = whole_sql(&format!("{p} {whole}"), &project);
    let renames: Vec<&String> = made.iter().filter(|s| s.contains("INDEX")).collect();
    assert!(renames.len() == 2 && renames[0].contains("'s.a_whole'::regclass AND i.indrelid = 's.p1'::regclass), 'm1')") && renames[1].contains("'s.m1'::regclass AND i.indrelid = 's.p11'::regclass), 'M 11')"), "{made:#?}");
    // One with the usual name is not a difference; one that is not a piece is.
    let changes = |db: &str, project: &str| compare(&sch(project), &sch(db), None, &opts(&ds(""))).changes.len();
    let base = format!("{p} {parts} {whole}");
    assert_eq!(changes(&base, &format!("{base} CREATE INDEX p1_lower_expr_idx1 ON s.p1 (lower(b::text), (a + b));")), 0);
    assert_eq!(changes(&base, &format!("{base} CREATE INDEX p1_b_idx ON s.p1 (b);")), 1);
    assert_eq!(changes(&base, &project), 2);
    // Attached one by one, those with a name of their own stay.
    let only = format!("{p} {parts} {} {} ALTER INDEX s.m1 ATTACH PARTITION s.\"M 11\"; ALTER INDEX s.a_whole ATTACH PARTITION s.m1;", whole.replace("ON s.p", "ON ONLY s.p"), named.replace("ON s.p1 ", "ON ONLY s.p1 "));
    assert_eq!(changes(&only, &project), 0);
    // The database has a name that the Project does not say.
    let attached = |q: &str, name: &str| open_schema_core::compare::PlainTable {
        table: open_schema_core::model::Table::new(QName::new("s", q)),
        options: vec![],
        attached: Some(open_schema_core::compare::Attached { statement: format!("ALTER TABLE ONLY s.p ATTACH PARTITION s.{q}"), from_parent: vec![name.into()], instants: false, text: vec![] }),
    };
    let plain = [attached("p1", "m1"), attached("p11", "M 11")];
    for (project, left) in [(&base, 0), (&project, 2)] {
        let mut db = sch(&format!("{p} {parts} {whole} {named}"));
        open_schema_core::compare::follow_project(&sch(project), None, &mut db, &plain);
        assert_eq!(db.opaque.iter().filter(|o| o.sql.contains("INDEX m1") || o.sql.contains("M 11")).count(), left);
    }
}
