# Can sqlparser read native SQLite and MySQL schema files?

Research for [issue 35](https://github.com/mattia33011/open-schema/issues/35). Date: 2026-12-26.

## Short answer

| | Is `sqlparser` enough? | Recommendation |
|---|---|---|
| **SQLite** | No | Read with [`syntaqlite`](https://crates.io/crates/syntaqlite), pinned and behind our own reader interface. Check the result with SQLite itself (`rusqlite`). [`sqlite3-parser`](https://crates.io/crates/sqlite3-parser) is the fallback. |
| **MySQL** | Not alone, but it is the best Rust option found | Use `sqlparser`, with our own statement splitter, verbatim text for what it rejects, and a loss check. Check the result with a real MySQL server in tests. |

In both cases, **do not write canonical files with the parser's printer**. Take the statement text from the source and print modelled tables from our own model, as `crates/core/src/sql/write.rs` does today.

## How it was tested

A throwaway Rust program ran one statement at a time through each parser. The statements were written from the official grammar pages: SQLite [CREATE TABLE](https://www.sqlite.org/lang_createtable.html), [CREATE INDEX](https://www.sqlite.org/lang_createindex.html), [CREATE VIEW](https://www.sqlite.org/lang_createview.html), [CREATE TRIGGER](https://www.sqlite.org/lang_createtrigger.html), [CREATE VIRTUAL TABLE](https://www.sqlite.org/lang_createvtab.html), and MySQL 8.4 [CREATE TABLE](https://dev.mysql.com/doc/refman/8.4/en/create-table.html), [CREATE INDEX](https://dev.mysql.com/doc/refman/8.4/en/create-index.html), [CREATE VIEW](https://dev.mysql.com/doc/refman/8.4/en/create-view.html), [CREATE TRIGGER](https://dev.mysql.com/doc/refman/8.4/en/create-trigger.html).

- **SQLite**: 73 statements. SQLite 3.55.0 (bundled by `rusqlite` 0.44.0) accepts 72. The other one (`NULLS FIRST` in an index) is a deliberate negative case and is not counted.
- **MySQL**: 80 statements. MySQL 8.4.9 accepts 79. The other one is the `VECTOR` type, which 8.4 rejects.
- The printed text was run on the real engine too. The resulting schemas were compared with PRAGMAs (SQLite) and `SHOW CREATE …` (MySQL). The PRAGMAs do not show `CHECK` expressions, so for those only the tokens were compared.

The statements are a sample chosen to cover the grammar, including rare forms. The percentages are not the share of real files that would work.

Versions: `sqlparser` 0.64.0, `sqlite3-parser` 0.17.0, `turso_parser` 0.8.4, `syntaqlite` 0.14.0, `polyglot-sql` 0.14.12, `sql-parse` 0.28.0, `tree-sitter-sequel` 0.3.13. `sqlparser` `main` was also tested at commit [`0238f5f`](https://github.com/apache/datafusion-sqlparser-rs/commit/0238f5fe6215e80e00afca51994b565d2d805f0c).

## SQLite

### What sqlparser parses

Valid statements accepted (`sqlparser` `main` accepts 65 of 72):

| | Total | sqlparser 0.64 | sqlite3-parser | turso_parser | syntaqlite | tree-sitter-sequel |
|---|---|---|---|---|---|---|
| Tables, virtual tables | 38 | 29 | 38 | 37 | 38 | 10 |
| Indexes | 7 | 7 | 7 | 7 | 7 | 4 |
| Views | 10 | 9 | 10 | 10 | 10 | 7 |
| Triggers | 8 | 7 | 8 | 8 | 8 | 0 |
| ALTER, PRAGMA | 9 | 7 | 9 | 7 | 7 | 6 |
| **All** | **72** | **59** | **72** | **69** | **70** | **27** |

`sqlparser` does well on `STRICT`, `WITHOUT ROWID`, generated columns, columns with no type, column-level `ON CONFLICT`, partial and expression indexes, deferrable foreign keys, quoting with `[ ]`, and normal trigger bodies.

It **rejects** this valid SQLite:

| Statement | 0.64.0 | `main` |
|---|---|---|
| Type names of several words: `UNSIGNED BIG INT`, `VARYING CHARACTER(255)` | rejected | rejected, [PR 2556](https://github.com/apache/datafusion-sqlparser-rs/pull/2556) is open |
| `PRIMARY KEY (a) ON CONFLICT …`, `UNIQUE (…) ON CONFLICT …`, `CHECK (…) ON CONFLICT …` on the table | rejected | works |
| Table constraints with no comma between them | rejected | rejected |
| `CONSTRAINT name` with nothing after it | rejected | rejected |
| `x ISNULL` in an expression | rejected | works |
| Virtual table arguments such as `content='p'` (FTS5) or `+label TEXT` (R*Tree) | rejected | works |
| `AS NOT MATERIALIZED (…)` in a view | rejected | works |
| `CREATE TRIGGER IF NOT EXISTS` | rejected | rejected |
| `PRAGMA foreign_keys = ON`, `PRAGMA table_info(c)` | rejected | rejected, [issue 3036](https://github.com/apache/datafusion-sqlparser-rs/issues/3036) is open |

It **changes the meaning with no error**:

- `DEFAULT 0xFF` is printed as `DEFAULT X'FF'`. The first is the number 255, the second is a blob ([literals](https://www.sqlite.org/lang_expr.html#literal_values_constants_)). The tokenizer already mixes the two, so comparing token values does not find it. [PR 3075](https://github.com/apache/datafusion-sqlparser-rs/pull/3075) is open.
- `c INT AUTO_INCREMENT` is valid SQLite, because a type name can be several words. The printed text is `c INT`: the words are lost. `b INT COMMENT 'x'` is read as a MySQL comment.

It **accepts what SQLite refuses**: `ENGINE=InnoDB`, `INDEX i (a)` inside a table, `CREATE INDEX … USING BTREE`, `CREATE OR REPLACE VIEW`, `CREATE MATERIALIZED VIEW`, `CREATE TABLE t ()`, `CREATE SEQUENCE`. So it cannot decide if a file is valid (`invalid-file`).

### Alternatives

| | Grammar | Comments | Positions | Licence | State |
|---|---|---|---|---|---|
| [`syntaqlite`](https://github.com/LalitMaganti/syntaqlite) | SQLite's own grammar and tokenizer, in C | Yes, attached to a token, before or after | Bytes, for tokens and AST nodes | Apache-2.0 | 0.14.0 of 2026-11-05. Many releases in 2026. Almost all commits by one person. The [README](https://github.com/LalitMaganti/syntaqlite/blob/main/README.md) says the API may change before 1.0 |
| [`sqlite3-parser`](https://github.com/gwenn/lemon-rs) | SQLite's grammar, ported to Rust. Last synced April 2026 | No, thrown away by the lexer | Only the end of each statement | Apache-2.0/MIT | 0.17.0 of 2026-06-30. Almost all commits by one person. About 1M recent downloads |
| [`turso_parser`](https://github.com/tursodatabase/turso/tree/main/parser) | Written by hand for Turso | No | Only the current offset | MIT | Very active, but it follows the needs of Turso |
| [`tree-sitter-sequel`](https://github.com/DerekStride/tree-sitter-sql) | "General/permissive" SQL, not a SQLite grammar | Yes | Bytes | MIT | Active, but rejects 45 of 72 |
| [`tree-sitter-sqlite`](https://github.com/dhcmrlchtdj/tree-sitter-sqlite) | SQLite | not tested | not tested | MIT | Archived, last push in 2023 |
| SQLite itself, with [`rusqlite`](https://github.com/rusqlite/rusqlite) | The real one | Kept inside the statement text | No | MIT | Very active |

**Asking SQLite itself** is the best judge, but not a reader. Running a file on an in-memory database tells if it is valid. After that:

- `sqlite_schema.sql` keeps the original text, with comments inside the statement, but [normalises the start](https://www.sqlite.org/schematab.html): `TEMP`, `IF NOT EXISTS` and the schema name go away. Comments above the statement are lost.
- `PRAGMA table_xinfo` gives names, types, defaults and keys, but not `CHECK` expressions, generated expressions or constraint names. Those still need a parser.
- It needs the objects a statement refers to, in the right order. A file on its own may fail.

**Problems found in `syntaqlite` 0.14.0**, to handle or report upstream:

- The range of a column node starts at the *first* column of the table, not at its own. The range of the column *name* is right and is enough to route annotations.
- Its formatter drops `AUTOINCREMENT` in `PRIMARY KEY (a AUTOINCREMENT)`. The AST has it.
- It rejects `ALTER TABLE … ADD CONSTRAINT` and `ALTER COLUMN … SET NOT NULL`, new in [SQLite 3.53](https://www.sqlite.org/changes.html). Canonical files made of `CREATE` statements do not need them.
- It compiles C code. On Windows with MSVC its build script asks for `clang-cl`.

**Problems found in `sqlite3-parser` 0.17.0**: it prints `WITHOUT ROWID STRICT` with no comma, which SQLite rejects. Its README lists "do not panic while parsing" as still to do.

### Recommendation for SQLite

1. Use `syntaqlite` as the reader, with an exact version, behind a small interface of ours. It is the only one tested with the real grammar, comments and byte positions together. This is the closest to what `pg_query` gives today.
2. Validate with `rusqlite` in memory, at least in tests and before applying.
3. Keep `sqlite3-parser` as the way out if `syntaqlite` stops. Annotations would then need a separate tokenizer.

The main risk is that `syntaqlite` is young and has one main author. If that is not acceptable, `sqlparser` with the same safety net as MySQL also works, but tables with the forms above become verbatim text.

## MySQL

### What sqlparser parses

| | Total | sqlparser 0.64 | sqlparser `main` | polyglot-sql | sql-parse | tree-sitter-sequel |
|---|---|---|---|---|---|---|
| Tables | 45 | 32 | 32 | 32 | 3 | 8 |
| Indexes | 11 | 7 | 7 | 7 | 1 | 4 |
| Views | 8 | 6 | 8 | 8 | 2 | 4 |
| Triggers | 6 | 1 | 2 | 2 | 2 | 0 |
| Functions, procedures, events | 3 | 0 | 0 | 2 | 1 | 0 |
| ALTER, dump `SET` | 7 | 4 | 4 | 6 | 1 | 2 |
| **All** | **80** | **50** | **53** | **57** | **10** | **18** |

`sqlparser` reads the usual InnoDB table well: `AUTO_INCREMENT`, `ON UPDATE CURRENT_TIMESTAMP`, character sets, `ENUM` and `SET`, generated columns, expression defaults, prefix, functional and multi-valued indexes, `FULLTEXT` and `SPATIAL` keys inside the table, foreign keys, `NOT ENFORCED` checks, most table options, and views as `SHOW CREATE VIEW` prints them.

It **rejects**:

| Statement | `main` |
|---|---|
| Every kind of `PARTITION BY`, and `ALTER TABLE … ADD PARTITION (PARTITION …)` | rejected |
| `INVISIBLE` on indexes, `VISIBLE` on columns | rejected |
| `CREATE FULLTEXT INDEX`, `CREATE SPATIAL INDEX` | rejected |
| `WITH PARSER ngram` | rejected |
| `VARCHAR(20) BINARY`, `TEXT ASCII`, `CHAR(3) UNICODE` | rejected, [PR 3101](https://github.com/apache/datafusion-sqlparser-rs/pull/3101) is open for `BINARY` |
| `NATIONAL CHAR(5)` | works |
| `LONG VARCHAR` | rejected |
| `COLUMN_FORMAT`, `STORAGE` on columns | rejected |
| `a MOD 2` in an expression | rejected |
| `WITH [CASCADED] CHECK OPTION` on a view | works |
| Trigger with a single `SET` as body | works |
| Triggers with `FOLLOWS`, `IF NOT EXISTS`, `DECLARE n INT`, `DECLARE … HANDLER` | rejected |
| `CREATE FUNCTION`, `CREATE PROCEDURE` in MySQL form, `CREATE EVENT` | rejected, [PR 3138](https://github.com/apache/datafusion-sqlparser-rs/pull/3138) is open for events |
| `ALTER TABLE … ENGINE=…`, `COMMENT=…`, `RENAME INDEX` | rejected |

`SHOW CREATE TABLE` output is therefore rejected when the table has partitions or an invisible index, also inside version comments.

It **changes text with no error**:

- `COMMENT 'a\\b'` is printed as `'a\b'`. On MySQL the backslash is lost. Turning off the parser option `with_unescape` fixes the printed text.
- `CREATE INDEX i USING BTREE ON c (a)` is printed as `… ON c USING BTREE (a)`, which MySQL refuses.
- `/*!80000 … */` is always expanded into normal SQL. MySQL [runs it only from that version on](https://dev.mysql.com/doc/refman/8.4/en/comments.html). The comment, and so the condition, is gone from the AST.

Of the 49 printed statements that could be compared, MySQL built the same schema for 47.

It **accepts what MySQL does not have**: `STRICT`, `WITHOUT ROWID`, `AUTOINCREMENT`, partial indexes, `CREATE INDEX IF NOT EXISTS`, materialized views, `TIMESTAMPTZ`. These were not run on the server; they are not in the MySQL grammar pages above.

### Alternatives

| | Result | Licence | State |
|---|---|---|---|
| [`polyglot-sql`](https://github.com/tobilg/polyglot) | Accepts a few more, but it is a translator: 14 of its 56 comparable outputs changed the schema or were refused by MySQL. It drops partitions and invisible indexes found in version comments, with no error | MIT | Very active, one main author |
| [`sql-parse`](https://github.com/antialize/sql-parse) | Made for MariaDB/MySQL, but rejects 70 of 80, among them `PRIMARY KEY (id)` in a table. It panicked on one | Apache-2.0 | Little activity |
| [`tree-sitter-sequel`](https://github.com/DerekStride/tree-sitter-sql) | Rejects 62 of 80 | MIT | Active |
| [Oracle's ANTLR grammar](https://github.com/antlr/grammars-v4/tree/master/sql/mysql/Oracle) | Says it aims at 100% of MySQL 8. It has no Rust version: we would have to generate it with [`antlr4rust`](https://crates.io/crates/antlr4rust) and port its support classes. Not tested | BSD-3 according to its README | Maintained |
| [TiDB parser](https://github.com/pingcap/tidb/tree/master/pkg/parser), [Vitess parser](https://github.com/vitessio/vitess/tree/main/go/vt/sqlparser) | Go, so they need a second runtime or FFI. TiDB [does not support triggers, routines and spatial types](https://github.com/pingcap/docs/blob/master/mysql-compatibility.md). Not tested | Apache-2.0 | Very active |
| [MySQL's own grammar](https://github.com/mysql/mysql-server/blob/trunk/sql/sql_yacc.yy) | The real one, but tied to the server | GPL-2.0, not suitable for this Apache-2.0 project | Active |
| [`sqruff`](https://github.com/quarylabs/sqruff) | A linter with a MySQL dialect. Not tested | Apache-2.0 | Active |

There is no equivalent of `pg_query` for MySQL in Rust. The only full judge is a MySQL server.

### Recommendation for MySQL

Use `sqlparser`, already in the project, with this safety net:

1. **Split the file ourselves** on the tokens, and parse one statement at a time.
2. **Keep what is rejected as Opaque**, with its verbatim text. Find its kind and name from the first tokens (`CREATE … TRIGGER name`).
3. **Check for loss** in tables and indexes: print the AST and compare it with the source, using the source text of each token. If something is missing, keep the statement as Opaque.
4. **Take expressions from the source text**, not from the printer.
5. Report or fix the most common gaps upstream. In order: partitions, `INVISIBLE`, `CREATE FULLTEXT INDEX`, `CREATE TRIGGER` bodies.

The cost to accept: a partitioned table is verbatim text, not a modelled table, until upstream supports it. If partitioned tables must be modelled in the first MySQL release, look at the ANTLR grammar first.

## Positions and comments in sqlparser (both databases)

This part is good enough, if the tokens are used and not the AST spans.

- **Tokens**: `Tokenizer::tokenize_with_location` gives line and column for every token, comments included. Cutting the source with them gave the exact comment text, also with accents, tabs and CRLF. Columns count characters, not bytes, so a conversion is needed. With CRLF the comment text ends with `\r`.
- **Comments**: `Parser::parse_sql_with_comments` returns them with positions. The AST does not have them, so printing always loses them.
- **AST spans are incomplete**, as the [README says](https://github.com/apache/datafusion-sqlparser-rs#source-locations-work-in-progress) ([issue 1548](https://github.com/apache/datafusion-sqlparser-rs/issues/1548)). `CREATE TABLE` starts at the table name and ends before the last `)`. A `CHECK (length(a) > (1 + 2))` ends at `2`. Triggers, `NOT NULL` and generated columns have an empty span.
- **Column names have an exact position**, and named constraints start at their name. That is enough to route `-- @…` to a column. An unnamed constraint starts at its first column or expression.
- **One bad statement stops the whole file** in `parse_sql`, with no partial result. This is why we must split first. `foreign.rs` already has a splitter that knows `BEGIN … END`.
- Tokens inside a MySQL version comment have a wrong column: the length of `/*!80000` is not counted.

Two rules for MySQL annotations:

- MySQL needs a space after `--`. `--@name` is not a comment there: `sqlparser` gives an error, and MySQL calculates `5--1` as 6. Always write `-- @name`.
- `DELIMITER` belongs to the [`mysql` client](https://dev.mysql.com/doc/refman/8.4/en/stored-programs-defining.html), not to SQL. We must decide if schema files may contain it.

## Is parse then print faithful enough?

No, for no parser tested.

| | What goes wrong |
|---|---|
| sqlparser | Comments and layout lost. `0xFF` and backslashes changed. `TEMP` → `TEMPORARY`, type names in upper case, clause order changed (`MATCH`, `USING`), some commas and `=` changed |
| sqlite3-parser | Comments lost, invalid `WITHOUT ROWID STRICT`, spaces added inside types and defaults |
| turso_parser | The same as `sqlite3-parser`, and it adds quotes to some names |
| syntaqlite | Best: comments kept, one loss found (`AUTOINCREMENT` in a table constraint) |
| polyglot-sql | Rewrites types, functions and index syntax |

## Gaps left open

**SQLite**

- One young dependency with one main author. We need our own tests on every update.
- `ALTER TABLE` of SQLite 3.53 is not read.
- Name lookup is not a parser's job: only SQLite tells that a column in an index does not exist.

**MySQL**

- Partitions, invisible indexes, `CREATE FULLTEXT/SPATIAL INDEX` and `WITH PARSER` are only verbatim text.
- Many triggers, and all routines and events tested, are only verbatim text. This matches how PostgreSQL ones are kept today.
- `sqlparser` cannot say that a file is valid MySQL.
- The version in `/*!80000 … */` is lost, unless the statement is kept verbatim.

**Not verified**

- MySQL 9.x and later: only 8.4.9 was run.
- MariaDB: out of scope.
- `sql_mode` changes such as `ANSI_QUOTES` and `NO_BACKSLASH_ESCAPES`, which change how text is read.
- The ANTLR, TiDB, Vitess and sqruff parsers were not run.
- `syntaqlite` was built only on macOS, not on Windows or Linux.
- No large real schema was tested, and speed was not measured.
