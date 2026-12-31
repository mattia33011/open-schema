<p align="center"><img src="docs/logo.svg" width="96" height="96" alt="open-schema logo"></p>

# open-schema

A visual schema modeller for PostgreSQL and SQLite: ER diagrams over plain, reviewable SQL files in Git. Coding agents
can propose changes to the model; you accept or reject each one.

<p align="center"><a href="https://mattia33011.github.io/open-schema/"><b>Website</b></a> · <a href="https://mattia33011.github.io/open-schema/docs/"><b>Documentation</b></a> · <a href="#install"><b>Install</b></a> · <a href="https://github.com/mattia33011/open-schema/releases/latest"><b>Download</b></a></p>

<p align="center"><a href="https://mattia33011.github.io/open-schema/"><img src="site/app-en.png" width="880" alt="The open-schema window: an ER diagram of six PostgreSQL tables, two of them changed by a coding agent and waiting for Accept or Reject"></a></p>

- **Schema as SQL.** Every table is a canonical file in the SQL of your database (`schema/<schema>/<table>.sql`),
  readable and diff-friendly. Views, functions and anything the editor does not model are kept
  exactly as written.
- **Diagrams as YAML.** Each diagram (`diagrams/*.yaml`) is a view over some of the tables:
  positions, colours, notes.
- **Desktop app.** Tauri 2 + React, with a Rust core that reads, edits and writes the Project.

> **Status:** early development. PostgreSQL and SQLite datasources (sync, apply), coding agents (MCP), HTML
> export, Git and Flyway migrations (`open-schema migrate`) are available. [SQLite](#sqlite)
> needs version 0.1.5. MySQL/MariaDB output is planned. The interface is in English, Italian, Spanish, French, German and Dutch: it starts in
> English, and the language you choose stays ([names in Italian](#interface-names)).

## Install

**macOS** (Apple Silicon and Intel) and **Linux** (x86_64), in a terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/mattia33011/open-schema/main/install.sh | sh
```

**Windows**, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/mattia33011/open-schema/main/install.ps1 | iex
```

They download the latest release, check that it is intact and install it for you, without administrator
rights; run them again to reinstall. Read them first if you like: [install.sh](install.sh),
[install.ps1](install.ps1).

The packages they download are on the
[Releases page](https://github.com/mattia33011/open-schema/releases/latest), built from this code by GitHub.

The version is in the status bar. At start the app asks GitHub whether a newer release exists (nothing
about you or your Project is sent) and offers to install it; *Check for updates* in the "…" menu
does the same on request. Only packages signed with the project's key are installed.

## Editing

- **Diagrams.** *All tables* shows every table; other diagrams (in folders) show the tables you
  put there. Group tables in coloured areas (shift-click, then *Create area*), add notes, choose
  columns / keys / names only, lay out automatically (*Arrange*), export as PNG or SVG. Zoomed out, tables become cards with a readable name.
- **Keys by dragging.** Drag a column's dot onto a primary-key or unique column of another table, or
  onto its header, and pick the relationship: **N:1** (the foreign key on the dragged table), **1:1**
  (also a `UNIQUE` on it) or **1:N** (the foreign key on the other table; on its header a new column
  is created). The cardinality is not stored: a foreign key whose columns are already unique is 1:1.
  Arcs show it (crow's foot) and whether the key is optional (nullable); switch 1:1 / N:1 from the
  arc's right-click menu or the inspector.
- **Right click** on the canvas, a table, an arc, an area or a note for its actions.
- **Look.** Dark or light theme, from the "…" menu.
- **Lint.** Unknown types (with a suggested PostgreSQL type), missing references, FK type
  mismatches, duplicate names, tables without a key or comment, FKs without an index, redundant
  indexes, views left on a renamed table, and more. Levels go in `open-schema.yaml`:

  ```yaml
  lint:
    no-comment: off
    naming: warning          # off by default
    fk-without-index: { level: error }
  ```

  `-- @lint-ignore <rule> [reason]` above a table or column silences one rule there.
- **Find usages.** The inspector lists what uses a table: foreign keys, indexes, checks, triggers,
  views and possible uses in functions. Renaming or dropping a table used by views or functions
  lists them first, as they are kept as written and must be updated by hand.
- **Documentation.** A *Documentation* view with an index, coverage of commented tables and
  columns, and pages whose comments you edit in place; also as a tab in the inspector.
- **Ctrl+K** jumps to any table or column.

## Import

- **DbSchema models.** *Import from DbSchema*, on the start screen, turns a PostgreSQL `.dbs` model into a new Project:
  tables, keys, indexes, views, functions, triggers and types become Schema SQL; diagrams keep their
  folders, groups (areas), notes, visible columns and saved scripts. A report lists what has no
  PostgreSQL equivalent. Cassandra models are not supported.
- **DDL from other databases.** MySQL, MariaDB, SQL Server and SQLite DDL is converted to PostgreSQL:
  paste it or drop a `.sql` file on the diagram, or use *Import DDL* in the "…" menu to see source and
  result side by side. Each statement is marked exact, approximated or not converted, with the
  reason; names become lowercase (as PostgreSQL expects unquoted
  names); some gaps come with an alternative you can accept (a GIN index for `FULLTEXT`, a trigger for
  `ON UPDATE CURRENT_TIMESTAMP`). Tables whose name is already in the Project are imported under
  another name, or replace, extend or skip the existing one. Triggers and procedures are not
  converted. The import is one step you can undo.

## Databases (PostgreSQL)

- **Datasources** are personal: `datasources.yaml` in your config folder (`~/.config/open-schema/`
  on Linux, `~/Library/Application Support/open-schema/` on macOS, `%APPDATA%\open-schema\` on
  Windows), never in the Project. Each one has host, port, database, user, SSL mode
  (`disable` … `verify-full`, default `prefer`), an optional SSH tunnel through your system `ssh`
  (known host keys only), `read_only`, `ai_access`, `role_map`, `ignore_owner`, `ignore_grants`
  and `include`/`exclude` globs on `schema.table`.
- **Passwords** come from the OS keyring (saved from the app), `~/.pgpass`, or
  `OPEN_SCHEMA_PASSWORD_<ID>`. They are never written to a file, shown, logged or given to agents.
- **Environments** (`dev`, `test`, `prod` unless `open-schema.yaml` lists others) belong to the
  Project; each of you links your own datasources to them (`.open-schema/targets.yaml`, local).
  *Manage environments…* in the environment menu adds, renames, colours, protects and links them.
  A protected environment (and a datasource with no environment) asks you to type the database
  name before applying.
- **Synchronize** asks for the direction. *Into the Project* reads the database (always in a `READ ONLY`
  transaction) and imports what changed there since the last alignment. *Into the database* (apply)
  shows what changed in the Project as a migration script, with the statements that lose data
  highlighted and counted, and runs it in one transaction, with the result of every statement. Nothing
  changes until you confirm the last step. Something changed on both sides is a conflict,
  shown in both: keep the Project, take the database, or leave it for now. `@prior` renames become
  `RENAME`, never drop and add. The last alignment is kept in `.open-schema/baseline/`.
- **Two connections.** Compare, the plan and Read data use a session that PostgreSQL itself keeps
  read-only. The one that writes opens only when you confirm, and closes at the end; it goes to the
  database that was compared, even if the datasource was edited meanwhile.
- **Read data** (right click on a table) shows some of its rows, 5 by default, with an optional SQL
  condition: read-only too.
- GRANTs are managed only with `manage_grants: true`, and only on tables that have `GRANT` lines:
  a removed one becomes a `REVOKE`, confirmed like any destructive step.
  Without it they are never a difference, and a view that Apply has to create again gets its own back.
  `open-schema migrate` cannot know them: its file says which views lose them.
- **Policies, row level security, rules and statistics** (from version 0.2.0) are compared one by one, as parts of
  their table, and written in its file; the rules of a view are in the file of the view. Dropping one, or turning the
  security off, is confirmed like any destructive step. A policy or a rule that uses what changes, as a column with a
  new type, is dropped before and created again after, in the same transaction. A trigger or a rule that is disabled
  (`ALTER TABLE … DISABLE TRIGGER`) is compared too, and stays disabled when it is created again; disabling one is
  confirmed. The comments of all of these, and of the sequences, the indexes and the
  constraints, are compared with them.
- **The name of a `NOT NULL`** (from version 0.2.0) is read from PostgreSQL 18, which keeps it, unless it is the one
  that PostgreSQL gives by itself. It is a difference only when the Project and the database both have one.
- **The index of a partition with a name of its own** (from version 0.2.0) is written in the file of the partition, as
  any index: `CREATE INDEX my_name ON orders_2026 (customer_id);`. When it is like one of the partitioned table, it is
  a piece of that. As above, its name is a difference only when both have one.

## SQLite

From version 0.1.5. Up to 0.1.4 the app opens a SQLite Project as if it were PostgreSQL: update before you
share one.

- **A Project for SQLite.** *New Project* asks for the database. The files are written in SQLite's own SQL, in
  `schema/main/`: `STRICT`, `WITHOUT ROWID`, `AUTOINCREMENT`, `COLLATE` and `ON CONFLICT` are kept, compared and
  shown. They are changed in the SQL file. Virtual tables are kept as text.
- **Comments.** SQLite has none, so they stay in the Project, on the line above the table or the column:
  `-- @comment As on the cover.` The `--` comments in the text of the database are not imported.
- **Datasources** have a `path`, absolute or starting with `~/`, in place of host, user and password. The app
  makes a new, empty file only when you ask: a path that does not exist is an error.
- **Apply** always runs in one transaction. What SQLite cannot change in place is done by making the table again
  with its rows, indexes and triggers. Before that you see why, how many rows are copied, and how many `--`
  comments leave the database.
- **Rows first.** Rows that break a new rule (a `NOT NULL`, a unique key, a foreign key) stop Apply before it
  starts, and you can open them. Values that would change with a new type are counted and confirmed.
- **Backup.** Before a table is made again or data is lost, the database is copied beside itself, as
  `shop.backup-<date>.db`. You can turn it off (`--no-backup` on the command line). Backups are never deleted.
- **Checks before the commit.** The rows are as many as before, no foreign key is newly broken, views and
  triggers still work. If one fails, everything is undone.
- **Flyway migrations** (from version 0.2.0) work a little differently: see [Flyway and SQLite](#flyway-migrations).
- **Not available:** the conversion of DDL from other databases, usage statistics, and
  what SQLite does not have (schemas, owners, privileges).

## Coding agents

- **Connect coding agent** adds an `open-schema` MCP server entry to the Project's own config for
  Claude Code, Codex, Gemini CLI, Cursor, opencode and GitHub Copilot (`.mcp.json`,
  `.codex/config.toml`, `.gemini/settings.json`, `.cursor/mcp.json`, `opencode.json`) and a section
  in `AGENTS.md`. You see every file before it is written; malformed files and your user-level
  configs are never touched. **Disconnect** removes what was added.
- The **MCP server** (`open-schema mcp`) reads and changes the model with the app's own operations:
  `overview`, `describe`, `search`, `usages`, `validate`, `ddl`, `compatibility`, `review_status`,
  `edit`, `diagram_edit`, and on datasources with `ai_access: true` the read-only `compare`, `plan`
  and `stats` (table activity, unused indexes, `pg_stat_statements`). It cannot apply changes to a
  database, accept reviews, see credentials or run Git.
- **Review.** Every change not made in the app (by an agent through MCP, or by editing the files)
  is marked `-- @ai <origin> <time>` on the smallest object it touched (`ai:` in diagrams) and
  listed in the **Agent** panel, grouped by table and with its diff, until you accept or reject it.
  The diagram marks the changed tables, and a bar goes through them one at a time. Changes that
  arrive with a Git pull or checkout are not marked.
- **Being read.** The tables an agent asks the MCP server about are outlined on the diagram for a few
  seconds. Files it opens by itself, without the MCP server, are not seen.
- The **Agent** panel (right or bottom) works on the whole Project: it starts the agents it finds on
  the PATH, or a plain shell, in the Project folder.
- **Analyze** (with a connected agent) opens the agent in the Agent panel, asking it how to improve
  performance of the diagram on screen, the whole Project or one table (right click): indexes, keys,
  types. It reports first and changes the model only when you agree, through `edit`, so the changes
  land in the review. The same request is the MCP prompt `analyze`.

## Documentation export

In the Documentation view, **Export HTML** (or `open-schema docs --out <file>` in CI) writes one
offline HTML file: the documentation pages plus every diagram, read-only, with the saved positions.
Only structure, comments and layout leave the Project: annotations (`@flag`, `@note`, `@ai`), table
owners, AI marks, environments and `.open-schema/` are left out, and model text is always shown as
text, never as markup. A 500-table model is about 2 MB and opens in about a second.

## Git

The **Git** menu uses the `git` of your system and never handles credentials: whatever your Git is
set up to do (credential helper, ssh agent) is what happens. It needs Git on the PATH, a repository,
and `user.name`/`user.email`; otherwise it only tells you what is missing (and can run `git init`).
Choose **Clone from Git** on the start screen to open a repository.

- The app fetches in the background when a Project opens; a banner offers **Pull** when the remote
  has news. A pull never overwrites silently: with local changes it asks you to commit or to set
  them aside (stash, applied again after the pull).
- Conflicts are resolved per file: your version, theirs, or your Git merge tool. Concluding or
  cancelling the merge is always your choice.
- **Commit and push** proposes an English message from the model's semantic diff (editable). If there
  are changes still to review, it warns, and adds an `AI-Assisted: <agents>` trailer when an MCP
  agent made them. A rejected push offers a pull and a new attempt.
- **Compare with** shows the model differences with a branch or a commit, read-only.

Merging the model object by object, GitHub pull requests and credential management are not part of
the app.

## Command line

The app binary is also the `open-schema` command (the app can install it on the PATH):

```sh
open-schema lint [--strict]          # exit 1 on errors (or warnings with --strict)
open-schema ddl                      # the whole schema, dependency-ordered
open-schema diff --env dev           # differences with the environment's database (exit 1 if any)
open-schema sync --env dev           # import the database's changes into the Project
open-schema plan --env test          # the migration script that apply would run
open-schema apply --env prod --confirm shop   # run it (protected: database name required)
open-schema migrate --from-env dev   # Flyway migration files (see "Flyway migrations")
open-schema docs --out docs.html     # the documentation as one offline HTML file
open-schema mcp                      # MCP server on stdio
open-schema agent-setup              # how to connect any other agent
open-schema version
```

`--json` prints machine-readable output, `--project <dir>` picks the Project (default: the nearest
folder upwards with `open-schema.yaml`). Exit codes: 0 ok, 1 something found, 2 wrong usage,
3 runtime or connection error. `apply` refuses `read_only` datasources and, without
`--allow-destructive`, any plan that drops data. On SQLite it makes a backup first, unless you pass
`--no-backup`.

## Flyway migrations

`open-schema migrate` writes Flyway migration files from the Project. It only writes files, except
that `--from-env` reads the database of that environment.

- **Files.** `migrations/V<YYYYMMDDHHMM>__<desc>.sql` for each change. Views, functions and triggers
  are repeatable files, `R__<NN>_<schema>.<name>.sql`, with a rank `NN` that keeps dependency order
  (functions 00, views 10 and up by depth, privileges of views 80, triggers 90). Flyway runs repeatable files after the
  versioned ones.
- **Outside a transaction.** Steps that cannot run in one (such as `CREATE INDEX CONCURRENTLY`) go to
  their own `V…__<desc>_outside_tx.sql`, with a `.conf` file containing `executeInTransaction=false`.
- **Folder.** `migrations/` by default, or `flyway: { dir: db/migration }` in `open-schema.yaml`. It
  must be a relative folder inside the Project, without `..` and without symbolic links (exit 2).
- **First run: `--baseline`.** Writes `V…__baseline.sql` (the whole schema) and the repeatable files.
  If the folder already has `V` migrations, it is refused: add `--force` for a new baseline.
- **Next runs.** Only the difference is written. The starting point is the `-- open-schema: from
  <commit>` header of the last `V` migration, or `--from <ref>` (a Git ref), or `--from-env <env>`
  (the live database of that environment, read as `plan --env` reads it).
- **Committed first.** In a Git repository the Project files must be committed (exit 1).
- **Renames** are declared with `-- @prior <old name>` above the object. An undeclared rename is not
  guessed: the command stops (exit 1).
- **Destructive changes** (drops, data loss) stop the command (exit 1) unless you pass
  `--allow-destructive`; the step is then marked `-- DESTRUCTIVE: …` in the file.
- **Stale files.** `R__` files of removed objects, or whose rank changed, are deleted by `migrate`.
  Do not delete generated `R__` files by hand.
- **Options.** `--desc <text>` names the file (default `schema_changes`). `--json` prints
  `{"written", "deleted", "from", "to"}`. Without `--json`, it prints each file it
  wrote or deleted, or says that nothing changed (messages are in the
  language chosen in the app, or in `OPEN_SCHEMA_LANG`: `en`, `it`, `es`, `fr`, `de`, `nl`).
- **Exit codes.** 0 written or nothing to do · 1 blocked (uncommitted Project, undeclared rename,
  destructive change, `--baseline` over existing migrations) · 2 wrong usage, no starting point, unknown
  ref or unsafe folder · 3 runtime or connection error.
- **SQLite** (from version 0.2.0). All is in versioned files, views and triggers too. A migration that makes a table again, or drops one,
  runs outside Flyway's transaction (it has a `.conf` file) with a savepoint of its own and the checks on the rows:
  if one fails nothing changes, and it can run again after you correct the rows. Flyway makes no backup: make one first.
  Such a file leaves `foreign_keys` on, for the files that run after it on the same connection. Exclude
  `flyway_schema_history` in the datasource, so that Compare does not show it.
- **Not supported.** Liquibase and Flyway undo migrations (`U__`).
- **Known limits.** A changed view is dropped in the versioned file and recreated from its `R__` file;
  views that read it are rebuilt too. Functions used by table defaults or checks are not repeatable:
  they go in the versioned files, before the tables.

Running it with Flyway (the image used in the project's tests):

```sh
open-schema migrate --desc add_orders
git add migrations && git commit -m "Add orders"
docker run --rm --network host -v "$PWD/migrations:/flyway/sql:ro" flyway/flyway:11.20.3 \
  -url=jdbc:postgresql://localhost:5432/shop -user=shop -password=… \
  -postgresql.transactional.lock=false migrate
```

Keep `-postgresql.transactional.lock=false` whenever a `.conf` file is present: otherwise Flyway's own
connection holds a lock and `CREATE INDEX CONCURRENTLY` waits forever. Flyway applies the versioned
files first, then the repeatable ones.

## A Project

```
open-schema.yaml                       # name, dialect, …
schema/_extensions.sql                 # CREATE EXTENSION
schema/<schema>/_schema.sql            # CREATE SCHEMA, comment, free sequences
schema/<schema>/<table>.sql            # one table: columns, constraints, FKs, indexes, comments
schema/<schema>/views/<view>.sql       # kept verbatim
schema/<schema>/functions/<fn>.sql     # kept verbatim
schema/<schema>/types/<type>.sql       # enums, domains, composites
diagrams/<diagram>.yaml
.open-schema/                          # local, ignored by Git: Accepted state, baselines, targets
```

`dialect` is the SQL the schema files are written in, fixed when the Project is created; a Project
without it is PostgreSQL. The values are `postgres` and `sqlite`; any other is refused.

You can write SQL by hand or paste a `pg_dump` into any file under `schema/`: when the app saves,
each object moves to its canonical file. Metadata that SQL cannot express goes in annotations on
the line above an object:

```sql
-- @prior vendor          (previous name: a pending rename)
-- @flag red Check type   (a coloured flag)
CREATE TABLE store.supplier (
  -- @note natural key?
  code text NOT NULL,
  …
```

The app never rewrites a file it cannot parse: it reports the error and leaves the file alone.

## Interface names

| English | Italian |
| --- | --- |
| Check for updates | Controlla aggiornamenti |
| All tables | Tutte le tabelle |
| Create area, Arrange | Crea area, Disponi |
| Documentation, Export HTML | Documentazione, Esporta HTML |
| Import from DbSchema, Import DDL | Importa da DbSchema, Importa DDL |
| Synchronize | Sincronizza |
| Into the Project | Importa nel Progetto dal database |
| Into the database (apply) | Importa nel database dal Progetto (Applica) |
| Read data | Leggi dati |
| Connect coding agent, Disconnect | Collega coding agent, Scollega |
| Agent, Being read, Analyze | Agente, In lettura, Analizza |
| Accept, Reject | Accetta, Rifiuta |
| Clone from Git, Commit and push, Compare with | Clona da Git, Commit e push, Confronta con |

## Build and run

Requirements: Rust 1.90+, Node 22+, a C compiler and libclang (for `pg_query`), and the
[Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

```sh
cd app
npm ci
npm run build:export    # the documentation template (embedded by `cargo build`; without it `docs` says so)
npm run tauri dev        # desktop app
```

## Tests

```sh
cargo test --workspace                                   # core + app (Postgres tests need Docker)
OPEN_SCHEMA_SKIP_DOCKER=1 cargo test --workspace         # without Docker
cargo test -p open-schema-core --features ts --test bindings   # regenerate app/src/api/bindings.ts
cd app && npx vitest run --coverage && npm run e2e       # UI unit and end-to-end tests
```

The fixtures in `fixtures/` (a synthetic `shop` schema, Pagila, AdventureWorks) are opened,
checked to be canonical, and applied to an empty PostgreSQL 18 in Docker.
`examples/` holds four small Projects (`library`, `clinic`, `school`, and `recipes` for SQLite) to open in the app; they are
checked to be canonical too.

## Releasing

Set the version in `app/src-tauri/tauri.conf.json`, `app/package.json` and the crates, write
`docs/release-notes.md` and its translations (`release-notes.it.md`, …: the app shows them before an update, a
test checks that they have the same items), push the tag `v<version>`. The *Release* workflow builds the installers and the
update manifest into a draft release, to check and publish by hand: the installed apps see it from then on.
It needs the secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; without that
key the installed apps can no longer be updated, so keep a copy of it.

## License

[Apache-2.0](LICENSE). Test fixtures keep their own licenses: Pagila (PostgreSQL License,
`fixtures/pagila/LICENSE.txt`) and AdventureWorks for Postgres (MIT, `fixtures/adventureworks/LICENSE`).
