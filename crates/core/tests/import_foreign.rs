//! DDL from other dialects → Postgres (SPEC §3.5): golden reports for the fixtures in
//! `fixtures/foreign/`, plus focused cases. `UPDATE_EXPECTED=1` rewrites the `.expected` files.
use open_schema_core::import::foreign::{convert as convert_with, detect, Conversion, NameStyle, SourceDialect};

fn convert(sql: &str, d: SourceDialect, schema: &str) -> Conversion {
    convert_with(sql, d, schema, NameStyle::default())
}
use open_schema_core::import::Level;

fn report(c: &Conversion) -> String {
    let mut out = format!("dialect: {:?}\ntables: {}\n", c.dialect, c.tables.iter().map(|t| t.name.to_string()).collect::<Vec<_>>().join(", "));
    for s in &c.statements {
        out.push_str(&format!("\n== lines {}-{}: {:?}\n", s.line, s.end_line, s.level));
        for n in &s.notes {
            out.push_str(&format!("  [{:?}] {}\n", n.level, n.message));
        }
        for a in &s.alternatives {
            out.push_str(&format!("  [alternative] {}\n{}\n", a.message, a.sql));
        }
        if !s.postgres.is_empty() {
            out.push_str(&format!("{}\n", s.postgres));
        }
    }
    out
}

fn golden(name: &str, dialect: SourceDialect) {
    let dir = format!("{}/../../fixtures/foreign", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(format!("{dir}/{name}.sql")).unwrap();
    assert_eq!(detect(&src), dialect, "{name}: detected dialect");
    let got = report(&convert(&src, dialect, "public"));
    let path = format!("{dir}/{name}.expected");
    match std::fs::read_to_string(&path) {
        Ok(want) if std::env::var_os("UPDATE_EXPECTED").is_none() => assert_eq!(got, want, "{name}: report changed (UPDATE_EXPECTED=1 to accept)"),
        _ => {
            assert!(std::env::var_os("CI").is_none(), "{path} missing in CI");
            std::fs::write(&path, got).unwrap();
        }
    }
}

#[test]
fn mysql_dump_gives_the_expected_report() {
    golden("mysql", SourceDialect::Mysql);
}

#[test]
fn sql_server_script_gives_the_expected_report() {
    golden("mssql", SourceDialect::Mssql);
}

#[test]
fn sqlite_schema_gives_the_expected_report() {
    golden("sqlite", SourceDialect::Sqlite);
}

#[test]
fn levels_are_the_worst_note() {
    let c = convert("CREATE TABLE a (x int); CREATE TABLE b (y geometry);", SourceDialect::Mysql, "s");
    assert_eq!(c.statements.iter().map(|s| s.level).collect::<Vec<_>>(), [Level::Info, Level::Lost]);
    assert_eq!(c.tables.iter().map(|t| t.name.to_string()).collect::<Vec<_>>(), ["s.a", "s.b"]);
}

fn one(sql: &str, d: SourceDialect) -> (String, Vec<String>) {
    let c = convert(sql, d, "public");
    let s = &c.statements[0];
    (s.postgres.clone(), s.notes.iter().map(|n| format!("{:?} {}", n.level, n.message)).collect())
}

fn col_type(decl: &str, d: SourceDialect) -> String {
    let (pg, notes) = one(&format!("CREATE TABLE t (c {decl})"), d);
    pg.lines().nth(1).unwrap_or_else(|| panic!("{decl}: {notes:?}")).trim().trim_start_matches("c ").trim_end_matches(',').to_string()
}

#[test]
fn dialect_detection() {
    assert_eq!(detect("CREATE TABLE [t] ([a] NVARCHAR(10))"), SourceDialect::Mssql);
    assert_eq!(detect("CREATE TABLE t (a NVARCHAR(MAX))"), SourceDialect::Mssql);
    assert_eq!(detect("CREATE TABLE t (a INTEGER PRIMARY KEY AUTOINCREMENT)"), SourceDialect::Sqlite);
    assert_eq!(detect("-- MariaDB dump 10.19\nCREATE TABLE t (a int)"), SourceDialect::Mariadb);
    assert_eq!(detect("CREATE TABLE t (a int)"), SourceDialect::Mysql);
}

#[test]
fn types() {
    use SourceDialect::*;
    for (decl, d, want) in [
        ("tinyint", Mysql, "smallint"),
        ("tinyint", Sqlite, "smallint"),
        ("smallint unsigned", Mysql, "integer"),
        ("smallint", Mysql, "smallint"),
        ("mediumint", Mysql, "integer"),
        ("mediumint unsigned", Mysql, "integer"),
        ("int", Mysql, "integer"),
        ("bigint unsigned", Mysql, "numeric(20)"),
        ("decimal", Mysql, "numeric"),
        ("decimal(5)", Mysql, "numeric(5)"),
        ("float", Mysql, "real"),
        ("float(30)", Mysql, "double precision"),
        ("real", Sqlite, "double precision"),
        ("bit", Mssql, "boolean"),
        ("bit(1)", Mysql, "boolean"),
        ("bit(8)", Mysql, "bit(8)"),
        ("char(3)", Mysql, "char(3)"),
        ("nchar(2)", Mssql, "char(2)"),
        ("varchar(max)", Mssql, "text"),
        ("longtext", Mysql, "text"),
        ("longblob", Mysql, "bytea"),
        ("datetime", Mysql, "timestamp"),
        ("datetime(3)", Mysql, "timestamp(3)"),
        ("timestamp", Mssql, "bytea"),
        ("datetimeoffset", Mssql, "timestamptz"),
        ("time", Mysql, "time"),
        ("uuid", Mysql, "uuid"),
        ("xml", Mssql, "xml"),
        ("boolean", Sqlite, "boolean"),
        ("smallmoney", Mssql, "numeric(19,4)"),
        ("inet6", Mysql, "inet6"),
    ] {
        assert_eq!(col_type(decl, d), want, "{decl} ({d:?})");
    }
    let (pg, notes) = one("CREATE TABLE t (g geometry, h hierarchyid)", SourceDialect::Mssql);
    assert!(pg.is_empty() || !pg.contains(" g "), "{pg}");
    assert_eq!(notes.iter().filter(|n| n.starts_with("Lost")).count(), 2, "{notes:?}");
}

#[test]
fn defaults_and_functions() {
    use SourceDialect::*;
    for (decl, d, want) in [
        ("datetime DEFAULT NOW()", Mysql, "timestamp DEFAULT now()"),
        ("datetime DEFAULT (getutcdate())", Mssql, "timestamp DEFAULT timezone('utc', now())"),
        ("date DEFAULT (curdate())", Mysql, "date DEFAULT current_date"),
        ("varchar(10) DEFAULT N'abc'", Mssql, "varchar(10) DEFAULT 'abc'"),
        ("varchar(10) DEFAULT \"it's\"", Mysql, "varchar(10) DEFAULT 'it''s'"),
        ("int DEFAULT (len('ab'))", Mssql, "integer DEFAULT length('ab')"),
        ("int DEFAULT (isnull(NULL, 1))", Mssql, "integer DEFAULT COALESCE(NULL, 1)"),
        ("tinyint(1) DEFAULT b'1'", Mysql, "boolean DEFAULT true"),
        ("bit DEFAULT ((1))", Mssql, "boolean DEFAULT true"),
        ("int DEFAULT NULL", Mysql, "integer"),
    ] {
        assert_eq!(col_type(decl, d), want, "{decl}");
    }
    let (_, notes) = one("CREATE TABLE t (a int DEFAULT (SELECT 1 FROM x WHERE))", SourceDialect::Mysql);
    assert!(!notes.is_empty());
}

#[test]
fn identities_and_generated_columns() {
    let (pg, notes) = one("CREATE TABLE t (a varchar(5) AUTO_INCREMENT, b int AS (a + 1) VIRTUAL, c int GENERATED ALWAYS AS (abs(a)) STORED)", SourceDialect::Mysql);
    assert!(notes.iter().any(|n| n.contains("IDENTITY on varchar(5)")), "{notes:?}");
    assert!(pg.contains("b integer GENERATED ALWAYS AS (a + 1) VIRTUAL"), "{pg}");
    assert!(pg.contains("c integer GENERATED ALWAYS AS (abs(a)) STORED"), "{pg}");
    let (_, notes) = one("CREATE TABLE t (a text, b text GENERATED ALWAYS AS (upper(concat(a, a))) STORED)", SourceDialect::Mysql);
    assert!(notes.iter().any(|n| n.contains("must be rewritten")), "{notes:?}");
}

#[test]
fn alter_table_and_indexes() {
    let c = convert(
        "CREATE TABLE a (id int PRIMARY KEY, x int, y int);
         ALTER TABLE a ADD CONSTRAINT a_y CHECK (y > 0), ADD UNIQUE KEY (x), ADD KEY (y), DROP COLUMN x;
         ALTER TABLE a ADD COLUMN z enum('p','q') NOT NULL;
         CREATE INDEX i ON a (x) USING HASH;
         CREATE INDEX i ON a ((x + y));
         CREATE INDEX j ON a (x) WHERE x > 0;",
        SourceDialect::Mysql,
        "app",
    );
    let pg: Vec<&str> = c.statements.iter().map(|s| s.postgres.as_str()).collect();
    assert!(pg[1].contains("ALTER TABLE app.a ADD CONSTRAINT a_y CHECK (y > 0);"), "{}", pg[1]);
    assert!(pg[1].contains("ALTER TABLE app.a ADD CONSTRAINT a_x_key UNIQUE (x);"), "{}", pg[1]);
    assert!(pg[1].contains("CREATE INDEX a_y_idx ON app.a (y);"), "{}", pg[1]);
    assert!(c.statements[1].notes.iter().any(|n| n.message.contains("DROP COLUMN")), "{:?}", c.statements[1].notes);
    assert!(pg[2].contains("ADD COLUMN z text NOT NULL;") && pg[2].contains("ADD CONSTRAINT a_z_check CHECK (z IN ('p', 'q'))"), "{}", pg[2]);
    assert!(pg[3].contains("CREATE INDEX i ON app.a USING hash (x);"), "{}", pg[3]);
    assert!(pg[4].contains("CREATE INDEX a_i ON app.a ((x + y));"), "{}", pg[4]);
    assert!(c.statements[4].notes.iter().any(|n| n.message.contains("already used")));
    assert!(pg[5].contains("WHERE x > 0"), "{}", pg[5]);
}

#[test]
fn key_using_hash_inside_create_table() {
    let (pg, _) = one("CREATE TABLE t (a int, KEY k (a) USING HASH, KEY k2 USING BTREE (a))", SourceDialect::Mysql);
    assert!(pg.contains("CREATE INDEX k ON public.t USING hash (a);") && pg.contains("CREATE INDEX k2 ON public.t (a);"), "{pg}");
}

#[test]
fn sql_server_schemas_and_keys() {
    let c = convert("CREATE TABLE [hr].[Emp] ([Id] INT NOT NULL, [Boss] INT REFERENCES [hr].[Emp] ([Id]) ON DELETE NO ACTION ON UPDATE SET NULL, CONSTRAINT [PK] PRIMARY KEY ([Id]))\nGO\nCREATE TABLE [Emp2] ([Id] INT, CONSTRAINT [PK] PRIMARY KEY ([Id]))", SourceDialect::Mssql, "app");
    assert_eq!(c.tables.iter().map(|t| t.name.to_string()).collect::<Vec<_>>(), ["app.emp2", "hr.emp"]);
    assert!(c.statements[0].postgres.contains("REFERENCES hr.emp (id) ON DELETE NO ACTION ON UPDATE SET NULL"), "{}", c.statements[0].postgres);
    assert!(c.statements[1].postgres.contains("CONSTRAINT emp2_pk PRIMARY KEY"), "{}", c.statements[1].postgres);
    assert!(c.statements[0].notes.iter().any(|n| n.message.contains("Emp → emp")));
}

#[test]
fn what_cannot_be_converted_is_said() {
    use SourceDialect::*;
    for (sql, d, msg) in [
        ("CREATE TABLE t AS SELECT 1", Mysql, "AS/LIKE"),
        ("CREATE TABLE t (a int, SPATIAL KEY s (a))", Mysql, "SPATIAL"),
        ("CREATE TABLE t (a int, PRIMARY KEY ((a + 1)))", Mysql, "expressions"),
        ("CREATE TABLE t (a int REFERENCES u)", Sqlite, "without referenced columns"),
        ("CREATE TABLE t (a int CHECK (a >>>> 1))", Mysql, ""),
        ("CREATE VIEW v AS SELECT TOP 5 * FROM t", Mssql, "view"),
        ("GRANT SELECT ON t TO u", Mysql, "cannot be converted"),
        ("CREATE TABLE (", Mysql, "not recognized"),
        ("CREATE DATABASE shop", Mysql, "database"),
        ("CREATE INDEX i ON t (a) WHERE a >>>> 1", Sqlite, ""),
    ] {
        let c = convert(sql, d, "public");
        let notes: Vec<String> = c.statements.iter().flat_map(|s| s.notes.iter().map(|n| n.message.clone())).collect();
        assert!(!notes.is_empty() && notes.iter().any(|n| n.contains(msg)), "{sql}: {notes:?}");
    }
}

#[test]
fn statements_are_split_like_the_source() {
    let c = convert("CREATE TABLE a (s text DEFAULT ';');\n\n-- ; in a comment\nCREATE TABLE b (x int)", SourceDialect::Mysql, "public");
    assert_eq!(c.statements.iter().map(|s| (s.line, s.end_line)).collect::<Vec<_>>(), [(1, 1), (4, 4)]);
    let c = convert("CREATE TABLE a (s text DEFAULT 'unterminated)", SourceDialect::Mysql, "public");
    assert_eq!(c.statements.len(), 1);
    assert_eq!(c.statements[0].level, Level::Lost);
    let c = convert("DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\n", SourceDialect::Mysql, "public");
    assert_eq!(c.statements.iter().map(|s| (s.line, s.end_line)).collect::<Vec<_>>(), [(2, 2)]);
}

#[test]
fn names_become_lowercase_everywhere() {
    let (pg, _) = one("CREATE TABLE [Shop].[Order] ([OrderId] INT NOT NULL, [Total] MONEY CHECK ([Total] >= 0), CONSTRAINT [PK_Order] PRIMARY KEY ([OrderId]))", SourceDialect::Mssql);
    assert!(pg.contains("CREATE TABLE shop.\"order\" (") && pg.contains("order_id integer NOT NULL") && pg.contains("CHECK (total >= 0)") && pg.contains("CONSTRAINT pk_order PRIMARY KEY (order_id)"), "{pg}");
    assert!(!pg.contains("Order"), "{pg}");
    let c = convert("CREATE VIEW `Big` AS SELECT `Id` FROM `Orders`", SourceDialect::Mysql, "public");
    assert!(c.statements[0].postgres.contains("CREATE VIEW big AS SELECT id FROM orders"), "{}", c.statements[0].postgres);
    let (pg, notes) = one("CREATE TABLE t (a int, A int)", SourceDialect::Mysql);
    assert!(pg.is_empty() && notes.iter().any(|n| n.contains("two columns become a")), "{pg} {notes:?}");
}

#[test]
fn name_style_is_configurable() {
    for (name, lower, snake, want) in [
        ("ProductId", true, true, "product_id"),
        ("HTTPServerURL2", true, true, "http_server_url2"),
        ("OrderLineID", true, true, "order_line_id"),
        ("already_snake", true, true, "already_snake"),
        ("Product_Id", true, true, "product_id"),
        ("ProductId", true, false, "productid"),
        ("ProductId", false, true, "Product_Id"),
        ("ProductId", false, false, "ProductId"),
        ("v2Total", true, true, "v2_total"),
        ("My  Type", true, true, "my_type"),
        ("order-line Id", true, true, "order_line_id"),
        ("My Type", true, false, "my type"),
    ] {
        assert_eq!(NameStyle { lowercase: lower, snake_case: snake }.apply(name), want, "{name} {lower} {snake}");
    }
    let sql = "CREATE TABLE [SalesOrder] ([OrderId] INT PRIMARY KEY, [CustomerName] NVARCHAR(20) CHECK (LEN(CustomerName) > 0))";
    let keep = convert_with(sql, SourceDialect::Mssql, "public", NameStyle { lowercase: false, snake_case: false });
    assert!(keep.statements[0].postgres.contains("CREATE TABLE public.\"SalesOrder\" (") && keep.statements[0].postgres.contains("\"CustomerName\" varchar(20)"), "{}", keep.statements[0].postgres);
    assert!(keep.statements[0].notes.iter().all(|n| !n.message.contains("names converted")));
    let snake = convert_with(sql, SourceDialect::Mssql, "public", NameStyle::default());
    let pg = &snake.statements[0].postgres;
    assert!(pg.contains("CREATE TABLE public.sales_order (") && pg.contains("customer_name varchar(20)") && pg.contains("length(customer_name) > 0"), "{pg}");
    assert!(snake.statements[0].notes.iter().any(|n| n.message.contains("SalesOrder → sales_order")));
    let dup = convert_with("CREATE TABLE t (OrderId int, order_id int)", SourceDialect::Mysql, "public", NameStyle::default());
    assert!(dup.statements[0].notes.iter().any(|n| n.message.contains("two columns become order_id")));
}

#[test]
fn review_findings_in_the_converter() {
    // Non-ASCII text where DELIMITER is looked for must not panic.
    let c = convert("CREATE TABLE x (\n  nome_città varchar(10)\n);", SourceDialect::Mysql, "public");
    assert!(c.statements[0].postgres.contains("\"nome_città\" varchar(10)"), "{}", c.statements[0].postgres);
    // Timestamps with precision, MySQL zero dates, SET defaults.
    assert_eq!(col_type("datetime(6) DEFAULT CURRENT_TIMESTAMP(6)", SourceDialect::Mysql), "timestamp(6) DEFAULT current_timestamp(6)");
    assert_eq!(col_type("datetime DEFAULT NOW(3)", SourceDialect::Mysql), "timestamp DEFAULT current_timestamp(3)");
    let (pg, notes) = one("CREATE TABLE t (d datetime NOT NULL DEFAULT '0000-00-00 00:00:00')", SourceDialect::Mysql);
    assert!(pg.contains("d timestamp NOT NULL") && notes.iter().any(|n| n.contains("zero date")), "{pg} {notes:?}");
    assert_eq!(col_type("set('x','y') DEFAULT 'x,y'", SourceDialect::Mysql), "text[] DEFAULT ARRAY['x', 'y']::text[]");
    // Keyword-looking column names follow the name style inside expressions.
    let (pg, _) = one("CREATE TABLE t (TimeZone varchar(10), DayOfWeek int, CHECK (TimeZone <> ''), CHECK (DayOfWeek BETWEEN 1 AND 7))", SourceDialect::Mssql);
    assert!(pg.contains("CHECK (time_zone <> '')") && pg.contains("CHECK (day_of_week BETWEEN 1 AND 7)"), "{pg}");
    // Float precision.
    assert_eq!(col_type("float", SourceDialect::Mssql), "double precision");
    assert_eq!(col_type("float(10)", SourceDialect::Mssql), "real");
    assert_eq!(col_type("real", SourceDialect::Mssql), "real");
    assert_eq!(col_type("real", SourceDialect::Mysql), "double precision");
}

#[test]
fn detection_signals_one_by_one() {
    for (sql, want) in [
        ("CREATE TABLE [t] ([a] NVARCHAR(5))", SourceDialect::Mssql),
        ("CREATE TABLE [t] ([a] INT IDENTITY(1,1))", SourceDialect::Mssql),
        ("CREATE TABLE [t] ([a] INT)\nGO", SourceDialect::Mssql),
        ("CREATE TABLE [dbo].[t] (a int)", SourceDialect::Mssql),
        ("CREATE TABLE [t] (a int, PRIMARY KEY CLUSTERED (a))", SourceDialect::Mssql),
        ("CREATE TABLE t (a int IDENTITY(1,1))", SourceDialect::Mysql),
        ("CREATE TABLE t (a int) WITHOUT ROWID", SourceDialect::Sqlite),
        ("PRAGMA foreign_keys = ON;", SourceDialect::Sqlite),
    ] {
        assert_eq!(detect(sql), want, "{sql}");
    }
}

#[test]
fn output_postgres_cannot_read_is_dropped_with_a_reason() {
    let c = convert("CREATE TABLE t (a [My Type](10))", SourceDialect::Mssql, "public");
    assert!(c.statements[0].postgres.is_empty(), "{}", c.statements[0].postgres);
    assert!(c.statements[0].notes.iter().any(|n| n.message.contains("not valid for Postgres")));
}

#[test]
fn routines_without_delimiter_and_after_delimiter_blocks() {
    let c = convert("CREATE PROCEDURE p() BEGIN IF 1 THEN SELECT 1; END IF; SELECT 2; END;\nCREATE TABLE z (a int);", SourceDialect::Mysql, "public");
    assert_eq!(c.statements.iter().map(|s| (s.line, s.postgres.contains("CREATE TABLE public.z"))).collect::<Vec<_>>(), [(1, false), (2, true)]);
    let c = convert("DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nCREATE TABLE after (x int);", SourceDialect::Mysql, "public");
    assert_eq!(c.statements.iter().map(|s| s.line).collect::<Vec<_>>(), [2, 4]);
    assert!(c.statements[1].postgres.contains("CREATE TABLE public.after"));
}

#[test]
fn naming_corner_cases() {
    let c = convert("CREATE TABLE t (a int); CREATE INDEX `primary` ON t (a);", SourceDialect::Mysql, "public");
    assert!(c.statements[1].postgres.contains("CREATE INDEX t_a_idx"), "{}", c.statements[1].postgres);
    let c = convert("CREATE TABLE x (a int, KEY k (a)); ALTER TABLE x ADD KEY k (a); ALTER TABLE x ADD KEY k (a); ALTER TABLE x ADD KEY k (a);", SourceDialect::Mysql, "public");
    let names: Vec<String> = c.statements.iter().map(|s| s.postgres.split_whitespace().nth(2).unwrap_or("").to_string()).collect();
    assert_eq!(names, ["public.x", "x_k", "x_k_2", "x_k_3"]);
    // A table named like a keyword, used in a view, follows the name style there too.
    let c = convert("CREATE TABLE TimeZone (Id int); CREATE VIEW v AS SELECT Id FROM TimeZone;", SourceDialect::Mssql, "public");
    assert!(c.statements[1].postgres.contains("FROM time_zone"), "{}", c.statements[1].postgres);
}

#[test]
fn index_option_notes_and_expressions() {
    let (_, notes) = one("CREATE INDEX i ON t (a) COMMENT 'c'", SourceDialect::Mysql);
    assert!(notes.iter().any(|n| n.contains("index options")), "{notes:?}");
    let (_, notes) = one("CREATE INDEX i ON t (a) USING HASH", SourceDialect::Mysql);
    assert!(notes.is_empty(), "{notes:?}");
    let (pg, _) = one("CREATE INDEX i ON t ((abs(a)))", SourceDialect::Mysql);
    assert!(pg.contains("(abs(a))"), "{pg}");
    let (pg, _) = one("CREATE INDEX i ON t (left(a, 3))", SourceDialect::Mssql);
    assert!(!pg.contains("ON public.t (\"left\")"), "{pg}");
}

#[test]
fn unsigned_widths() {
    let (_, notes) = one("CREATE TABLE t (a mediumint unsigned)", SourceDialect::Mysql);
    assert!(notes.is_empty(), "{notes:?}");
    let (_, notes) = one("CREATE TABLE t (a mediumint)", SourceDialect::Mysql);
    assert!(notes.iter().any(|n| n.contains("MEDIUMINT")), "{notes:?}");
}

#[test]
fn user_types_and_char_zero() {
    use SourceDialect::*;
    assert_eq!(col_type("[My Type]", Mssql), "my_type");
    assert_eq!(col_type("[dbo].[PhoneNumber]", Mssql), "public.phone_number");
    assert_eq!(col_type("[Sales].[Code]", Mssql), "sales.code");
    assert_eq!(col_type("inet6", Mysql), "inet6");
    let (_, notes) = one("CREATE TABLE t (a [My Type])", Mssql);
    assert!(notes.iter().any(|n| n.contains("must exist in Postgres")), "{notes:?}");
    assert_eq!(col_type("char(0)", Mysql), "char(1)");
    let (_, notes) = one("CREATE TABLE t (a char(0))", Mysql);
    assert!(notes.iter().any(|n| n.contains("CHAR(0)")), "{notes:?}");
}

#[test]
fn more_type_boundaries() {
    use SourceDialect::*;
    let (_, n) = one("CREATE TABLE t (a tinyint)", Sqlite);
    assert!(n.is_empty(), "{n:?}");
    let (_, n) = one("CREATE TABLE t (a tinyint)", Mysql);
    assert!(n.iter().any(|x| x.contains("TINYINT")), "{n:?}");
    for (decl, d, want) in [
        ("float(24)", Mssql, "real"),
        ("float(25)", Mssql, "double precision"),
        ("float(24)", Mysql, "real"),
        ("float(25)", Mysql, "double precision"),
        ("bit", Mysql, "boolean"),
        ("int DEFAULT ((1) + (2))", Mssql, "integer DEFAULT 1 + 2"),
    ] {
        assert_eq!(col_type(decl, d), want, "{decl} {d:?}");
    }
    let (pg, _) = one("CREATE TABLE t (name varchar(50), KEY (name(10)))", Mysql);
    assert!(pg.contains("CREATE INDEX t_name_idx"), "{pg}");
}

/// Text that ignored case tells `ABC` from `abc` once in Postgres: the conversion is not exact.
#[test]
fn a_collation_that_ignores_case_is_approximated() {
    use SourceDialect::*;
    let note = |column: &str, collation: &str| format!("Warning {column}: COLLATE {collation} ignored: it does not tell upper case from lower case, Postgres does");
    for (sql, d, want) in [
        ("CREATE TABLE t (c TEXT COLLATE NOCASE UNIQUE)", Sqlite, note("c", "NOCASE")),
        ("CREATE TABLE t (c TEXT COLLATE \"nocase\")", Sqlite, note("c", "\"nocase\"")),
        ("CREATE TABLE t (c varchar(9) COLLATE utf8mb4_0900_ai_ci)", Mysql, note("c", "utf8mb4_0900_ai_ci")),
        ("CREATE TABLE t (c varchar(9) COLLATE uca1400_ai_ci)", Mariadb, note("c", "uca1400_ai_ci")),
        ("CREATE TABLE t (c nvarchar(9) COLLATE Latin1_General_100_CI_AS_SC)", Mssql, note("c", "Latin1_General_100_CI_AS_SC")),
        ("ALTER TABLE t ADD COLUMN c varchar(9) COLLATE utf8mb4_general_ci", Mysql, note("c", "utf8mb4_general_ci")),
    ] {
        let c = convert(sql, d, "public");
        assert_eq!(c.statements[0].level, Level::Warning, "{sql}");
        assert_eq!(one(sql, d).1, [want], "{sql}");
    }
    // These tell the two apart, as Postgres does.
    for (collation, d) in [("BINARY", Sqlite), ("RTRIM", Sqlite), ("utf8mb4_bin", Mysql), ("utf8mb4_0900_as_cs", Mysql), ("Latin1_General_CS_AS", Mssql)] {
        assert_eq!(one(&format!("CREATE TABLE t (c varchar(9) COLLATE {collation})"), d).1, [format!("Info c: COLLATE {collation} ignored")]);
    }
}

#[test]
fn the_collation_of_a_table_counts_for_its_text_columns() {
    let warnings = |sql: &str| one(sql, SourceDialect::Mysql).1.into_iter().filter(|n| n.starts_with("Warning") && n.contains("COLLATE")).collect::<Vec<_>>();
    // `b` has its own collation, `n` and `e` are not text.
    let columns = "n int, A varchar(9), b varchar(9) COLLATE utf8mb4_bin, d longtext, e enum('CHAR')";
    for option in ["DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci", "DEFAULT COLLATE utf8mb4_0900_ai_ci", "COLLATE='utf8mb4_0900_ai_ci'"] {
        let got = warnings(&format!("CREATE TABLE t ({columns}) ENGINE=InnoDB {option}"));
        assert_eq!(got.len(), 1, "{option}: {got:?}");
        assert!(got[0].starts_with("Warning a, d: COLLATE ") && got[0].contains("utf8mb4_0900_ai_ci"), "{option}: {got:?}");
    }
    assert!(warnings("CREATE TABLE t (n int, d date) COLLATE=utf8mb4_0900_ai_ci").is_empty());
    assert!(warnings(&format!("CREATE TABLE t ({columns}) COLLATE=utf8mb4_bin")).is_empty());
}

/// Postgres has none of these collations: a `COLLATE` left inside an expression makes the script fail.
#[test]
fn a_collation_inside_an_expression_is_left_out() {
    use SourceDialect::*;
    for (sql, d, want, level) in [
        ("CREATE UNIQUE INDEX i ON p (code COLLATE NOCASE DESC)", Sqlite, "ON public.p (code DESC);", Level::Warning),
        ("CREATE INDEX i ON p (lower(code) COLLATE BINARY)", Sqlite, "ON public.p ((lower(code)));", Level::Info),
        ("CREATE INDEX i ON p (code) WHERE code COLLATE NOCASE <> 'a'", Sqlite, "WHERE code <> 'a';", Level::Warning),
        ("CREATE TABLE p (code TEXT CHECK (code COLLATE NOCASE <> 'a'))", Sqlite, "CHECK (code <> 'a')", Level::Warning),
        ("CREATE TABLE p (a TEXT, b INTEGER GENERATED ALWAYS AS (a = 'x' COLLATE NOCASE) STORED)", Sqlite, "AS (a = 'x') STORED", Level::Warning),
        ("CREATE TABLE p (code TEXT, UNIQUE (code COLLATE NOCASE))", Sqlite, "CONSTRAINT p_code_key UNIQUE (code)", Level::Warning),
        ("CREATE TABLE p (a TEXT, b TEXT, PRIMARY KEY (a COLLATE NOCASE, b))", Sqlite, "PRIMARY KEY (a, b)", Level::Warning),
        ("CREATE VIEW v AS SELECT code FROM p ORDER BY code COLLATE NOCASE", Sqlite, "ORDER BY code;", Level::Warning),
        ("CREATE TABLE p (a varchar(9), CHECK (a COLLATE utf8mb4_bin <> 'a'))", Mysql, "CHECK (a <> 'a')", Level::Info),
        ("CREATE TABLE p (a varchar(9), KEY i ((a COLLATE utf8mb4_general_ci)))", Mysql, "CREATE INDEX i ON public.p (a);", Level::Warning),
        ("CREATE TABLE p (a nvarchar(9), CHECK (a COLLATE Latin1_General_CI_AS <> 'a'))", Mssql, "CHECK (a <> 'a')", Level::Warning),
    ] {
        let c = convert(sql, d, "public");
        let s = &c.statements[0];
        assert!(s.postgres.contains(want) && !s.postgres.contains("COLLATE"), "{sql}: {}", s.postgres);
        assert_eq!(s.level, level, "{sql}: {:?}", s.notes);
        assert_eq!(s.notes.iter().filter(|n| n.message.contains("COLLATE")).count(), 1, "{sql}: {:?}", s.notes);
    }
    // Neither a text nor a column of that name is a collation.
    let (pg, notes) = one("CREATE TABLE p (\"collate\" TEXT CHECK (\"collate\" <> 'x COLLATE NOCASE'))", Sqlite);
    assert!(pg.contains("CHECK (\"collate\" <> 'x COLLATE NOCASE')") && notes.is_empty(), "{pg} {notes:?}");
}

#[test]
fn the_character_set_in_front_of_a_text_is_left_out() {
    use SourceDialect::*;
    for (sql, d, want) in [
        ("CREATE TABLE p (a varchar(9), CHECK (a <> _utf8mb4'x'))", Mysql, "CHECK (a <> 'x')"),
        ("CREATE TABLE p (a varchar(9), CHECK (a <> _UTF8MB4 \"x\" COLLATE utf8mb4_bin))", Mysql, "CHECK (a <> 'x')"),
        ("CREATE TABLE p (a varchar(9), CHECK (a in (_utf8mb4'a',_binary'b')))", Mysql, "CHECK (a IN ('a', 'b'))"),
        ("CREATE TABLE p (a varchar(9) DEFAULT _latin1'x')", Mariadb, "a varchar(9) DEFAULT 'x'"),
        ("CREATE TABLE p (a varchar(9), b varchar(20) GENERATED ALWAYS AS (concat(a, _utf8mb4'-')) STORED)", Mysql, "COALESCE('-'::text, '')"),
        ("CREATE INDEX i ON p ((concat(a, _utf8mb4'x')))", Mysql, "(concat(a, 'x'))"),
        ("CREATE VIEW v AS SELECT a FROM p WHERE a = _utf8mb4'x'", Mysql, "WHERE a = 'x';"),
        // Columns that only look like a character set.
        ("CREATE TABLE p (_utf8mb4 varchar(9), CHECK (_utf8mb4 <> 'x'))", Mysql, "CHECK (_utf8mb4 <> 'x')"),
        ("CREATE VIEW v AS SELECT _name 'x' FROM p", Mysql, "_name 'x'"),
    ] {
        let (pg, notes) = one(sql, d);
        assert!(pg.contains(want), "{sql}: {pg} {notes:?}");
        assert!(!notes.iter().any(|n| n.starts_with("Lost")), "{sql}: {notes:?}");
    }
    // Bytes that are not this text: said, never guessed.
    for value in ["_utf8mb4 0x41", "_binary X'41'", "_ucs2'ab'"] {
        let c = convert(&format!("CREATE TABLE p (a varchar(9), CHECK (a <> {value}))"), Mysql, "public");
        assert_eq!(c.statements[0].level, Level::Lost, "{value}: {}", c.statements[0].postgres);
        assert!(!c.statements[0].postgres.contains("CHECK"), "{value}");
    }
}

/// In Postgres `x'41'` is a bit string: the value is converted where its meaning is known, else said.
#[test]
fn hexadecimal_values() {
    use SourceDialect::*;
    for d in [Mysql, Mariadb, Mssql, Sqlite] {
        let one = |body: &str| convert(&format!("CREATE TABLE p ({body})"), d, "public").statements.remove(0);
        for (body, want) in [
            ("a varbinary(5) DEFAULT 0x4142", "a bytea DEFAULT '\\x4142'::bytea"),
            ("a varbinary(5) DEFAULT (X'41')", "a bytea DEFAULT '\\x41'::bytea"),
            ("a binary(3) DEFAULT 0x141", "a bytea DEFAULT '\\x014100'::bytea"),
            ("a int DEFAULT 0x0F", "a integer DEFAULT 15"),
            ("a bigint DEFAULT 0xFFFFFFFF", "a bigint DEFAULT 4294967295"),
        ] {
            let s = one(body);
            assert!(s.postgres.contains(want) && s.level != Level::Lost, "{d:?} {body}: {}", s.postgres);
        }
        for body in ["a varchar(9) DEFAULT 0x41", "a int DEFAULT 0xFFFFFFFF", "a varchar(9), CHECK (a <> 0x41)", "a varbinary(9), CHECK (a <> X'41')"] {
            let s = one(body);
            assert!(s.level == Level::Lost && !s.postgres.contains("41'") && !s.postgres.contains("DEFAULT"), "{d:?} {body}: {}", s.postgres);
        }
    }
}
