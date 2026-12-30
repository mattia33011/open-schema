//! What a coding agent must know about a Project: the `AGENTS.md` section and the MCP prompt
//! `open-schema-guide` share this text (SPEC §7.3).

use open_schema_core::dialect::Dialect;
use open_schema_core::lang;
use open_schema_core::project::{Config, CONFIG_FILE};
use std::path::Path;

/// `{DATABASE}`: see [`guide`].
const GUIDE: &str = "\
## open-schema

This folder is an open-schema Project. The database model lives in Schema SQL files \
(`schema/<schema>/<table>.sql`, {DATABASE} syntax, one table per file, with its indexes, foreign \
keys and comments), diagrams in `diagrams/*.yaml`, settings in `open-schema.yaml`.

- **Change the model through the `open-schema` MCP server** when it is available: `overview`, \
`describe`, `search` and `usages` to read; `validate`, `ddl` and `compatibility` to check; `edit` \
and `diagram_edit` to change; `compare`, `plan` and `stats` (read-only) for the database of an \
environment, when the user allowed agents on it. A batch is all-or-nothing, files are written in canonical form, \
renames also update foreign keys, indexes and diagrams.
- Rename with `RenameTable` / `RenameColumn` (or keep a `-- @prior <old name>` line above the \
object): the database migration then renames instead of dropping data.
- Editing the files directly also works: keep one table per file and {DATABASE} syntax, then run \
`open-schema lint`.
- Every change you make is marked for the user's review. Never edit or remove `-- @ai …` lines or \
`ai:` keys, and never touch `.open-schema/`.
- You cannot apply changes to a database, accept or reject reviews, see credentials or run Git \
through open-schema: the user does that in the app.
";

/// The text for a Project of this dialect.
pub fn guide(dialect: Dialect) -> String {
    GUIDE.replace("{DATABASE}", dialect.label())
}

/// The dialect of the Project at `root`. The default one where there is none, or its file cannot be read.
pub fn dialect_at(root: &Path) -> Dialect {
    let text = std::fs::read_to_string(root.join(CONFIG_FILE)).unwrap_or_default();
    Config::parse(&text).map(|c| c.dialect).unwrap_or_default()
}

/// First message of an "Analizza" session and the MCP prompt `analyze` (SPEC §7.2): the agent
/// collects what it needs with the read tools and changes nothing before the user agrees.
/// `tables` limits the analysis (a diagram, one table); empty = the whole Project. The report is in the
/// language chosen in the app.
pub fn analyze_prompt(tables: &[String]) -> String {
    let scope = if tables.is_empty() { "the whole Project".to_string() } else { format!("only these tables: {}", tables.join(", ")) };
    // As in `Lang::ALL`.
    let language = ["English", "Italian", "Spanish", "French", "German", "Dutch"][lang::current() as usize];
    format!(
        "Analyze the open-schema Project model to improve database performance, {scope}. \
Read it with the open-schema MCP tools (overview, describe, search, usages, validate); if the \
`stats` tool is available, use it for real usage statistics. Look for foreign keys without an \
index, missing or redundant indexes, columns that are filtered or joined without an index, \
unsuitable types (e.g. text keys, numeric without precision), tables without a primary key, and \
very large tables that could be partitioned. Report your findings first, ordered by estimated \
impact, each with the reason and the exact change. Do not change anything until the user agrees; \
then apply the agreed changes with `edit` (they are marked for the user's review). Never apply \
changes to a database. Write the report in {language}."
    )
}
