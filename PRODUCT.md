# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

(Desktop app: Tauri 2 webview with a React UI. The same UI also runs in a browser for tests and the
offline HTML documentation export.)

## Users

Primary: **DBAs and data architects** who own a PostgreSQL or SQLite database: they design and evolve its
model, keep it aligned across environments (dev, test, prod), review migrations and decide what
reaches production. They work in long sessions on large models (hundreds of tables), in a desktop
window next to a terminal and Git.

Secondary (inferred from the repository, not confirmed): backend developers in the same team who
edit the model, and coding agents that propose changes through MCP for those owners to review.

## Product Purpose

open-schema is a visual database modeller that keeps the schema as plain, canonical SQL in Git and
keeps it aligned with real databases, PostgreSQL and SQLite. Success: the model in Git, the diagrams and every
environment's database agree, and every change (human or agent) is visible and reviewed before it
lands.

## Positioning

**Built for AI coding agents, with the DBA in control.** Agents read and change the model through
the app's own operations (MCP server: `overview`, `describe`, `edit`, `plan`, `stats`, …); every
change they make is marked `@ai` on the smallest object it touched and waits in a review feed until
the owner accepts or rejects it. Agents can never apply to a database, see credentials, accept
reviews or run Git. The foundation that makes this possible: the schema is canonical SQL files in
Git, not a proprietary model file.

## Operating Context

- Project folder in Git: `schema/<schema>/<table>.sql`, `diagrams/*.yaml`, `open-schema.yaml`.
- Coding agents in the built-in terminal panel (Claude Code, Codex, Gemini CLI, Cursor, opencode,
  Copilot), linked with "Collega coding agent".
- PostgreSQL datasources (personal, with SSH tunnels and OS keyring) and SQLite files, Sync and Apply per environment,
  protected environments.
- CI: `open-schema lint | diff | plan | migrate | docs` on the command line; Flyway migrations.
- Imports from DbSchema `.dbs` models and from MySQL / SQL Server / SQLite DDL.

## Capabilities and Constraints

- PostgreSQL and SQLite; a Project is for one of them. Flyway migrations and imports from other databases are for PostgreSQL only. MySQL/MariaDB output planned.
- Dark theme by default, light variant; pop-over styles plain / frosted / liquid / smoke.
- Large models must stay fast (a 500-table export is ~2 MB and opens in ~1 s; perf e2e tests exist).
- Desktop window minimum 1100 × 700; below 1780 px wide, less used top-bar buttons move to a menu.
- Destructive steps (drops, data loss) are always highlighted and counted; protected environments
  require typing the database name.
- Terminology: Project, Schema SQL, Diagram, Datasource, Environment, Sincronizza (Sync), Applica
  (Apply), Accepted state, Review.

## Brand Commitments

- Name: **open-schema** (fixed).
- Logo and colours: free to change.
- Interface languages: **English** (the default), **Italian, Spanish, French, German and Dutch**; the choice made in the app is kept, and the command line follows it. Every new text needs all six: Italian and English in the code, the others in `app/src/lib/i18n/` and `crates/core/lang/`.
- Licence: Apache-2.0, open source, local-first: credentials never written to files or shown to agents.

## Evidence on Hand

- Example Projects: `examples/library`, `examples/clinic`, `examples/school`, `examples/recipes` (SQLite).
- Fixtures: synthetic `shop`, Pagila, AdventureWorks (`fixtures/`).
- Current logo: `docs/logo.svg`.
- No testimonials, user counts, benchmarks beyond the export figure above, or press: do not invent them.

## Product Principles

1. The files are the truth: SQL and YAML in Git, readable and diff-friendly; the app never rewrites
   what it cannot parse.
2. The owner decides: agents propose, the DBA reviews; nothing reaches a database without explicit
   confirmation.
3. Danger is never quiet: data loss, conflicts and protected environments are always visible.
4. Dense and precise over decorative: the work surface is large models, read for hours.
