# Working on open-schema

- **Terms**: `GLOSSARY.md`. **Product and constraints**: `PRODUCT.md`. Use their words in code, texts and issues.
- **Decisions**: the ones for databases other than PostgreSQL are in the tickets linked from the [map](https://github.com/mattia33011/open-schema/issues/34). Read those your issue names, comments included. Apply them, do not reopen them.

## One issue, one pull request

- One result that can be checked, about 600 changed lines at most, tests and moved code excluded. If it will not fit, stop and propose in the issue how to split it.
- If a decision is missing or does not work, stop and write it in the issue. Do not choose alone.
- The owner merges. Never merge or push to `main`.
- `main` can always be released: a database that is not released never shows in distributed versions.

## Defects

- Every defect found while working becomes an issue with the label `bug`: what happens, how to see it, what is expected, where. Look for an open one first.
- Fix it in its own pull request, not in the one where it was found.
- Say in the issue what was checked and what is only supposed.

## Checks

Report them in a table in the pull request, with what was not run and why.

1. `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, with Docker (`OPEN_SCHEMA_SKIP_DOCKER` not set). For the app, in `app/`: `npx tsc -b`, `npx eslint src e2e`, `npx vitest run --coverage`, `npm run e2e`.
2. No test removed or weakened. If one changes, the pull request says why.
3. Changes to shared code: PostgreSQL files, comparisons and scripts are byte for byte the same before and after, on the fixtures `shop`, `pagila` and `adventureworks`.
4. Code for a database is tested on a real one, not only on text.
5. New texts exist in all six languages: Italian and English in the code, the others in `app/src/lib/i18n/` and `crates/core/lang/`.
