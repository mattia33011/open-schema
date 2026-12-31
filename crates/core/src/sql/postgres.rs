//! PostgreSQL's [`Language`]: the functions of the modules beside this one.

use super::language::{CompareLanguage, Domains, Language, MigrationLanguage, ScriptLanguage, Sequence, TextFacts, TypeIssue, UserTypes};
use super::read::{Item, Stmt};
use super::{comments, partitions, alike, facts, flyway, grant, part_comments, pg, plan, rewrite, same, script, serial, table_parts, text_table, trigger_states, write};
use crate::compare::{ItemKey, Part};
use crate::model::*;
use crate::plan::{Plan, PlanOptions, Renames, Step};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub struct Postgres;

impl Language for Postgres {
    fn parse(&self, text: &str) -> Result<(Vec<Stmt>, Vec<Issue>), String> {
        super::parse_file(text)
    }

    fn assemble(&self, files: Vec<(String, Vec<Stmt>)>) -> (Schema, Vec<Issue>) {
        super::assemble(files)
    }

    fn write_table(&self, t: &Table) -> String {
        write::write_table(t)
    }

    fn write_opaque(&self, o: &Opaque) -> String {
        write::write_opaque(o)
    }

    fn write_column(&self, c: &Column) -> String {
        write::column_line(c)
    }

    fn write_constraint(&self, c: &Constraint) -> String {
        write::constraint_line(c)
    }

    fn write_foreign_key(&self, table: &QName, fk: &ForeignKey) -> String {
        write::fk_statement(table, fk)
    }

    fn new_index(&self, table: &QName, name: &str, columns: &[String], unique: bool) -> Result<Index, String> {
        let sql = format!("CREATE {}INDEX {} ON {} ({})", if unique { "UNIQUE " } else { "" }, pg::quote_ident(name), pg::quote_qname(table), pg::quote_list(columns));
        match self.parse(&sql)?.0.into_iter().next().map(|s| s.item) {
            Some(Item::Index { index, .. }) => Ok(index),
            _ => Err(crate::lang::pick("indice non valido", "invalid index").into()),
        }
    }

    fn check_name(&self, name: &str) -> Result<(), String> {
        if name.is_empty() || name.len() > 63 || name.contains('\0') {
            Err(crate::tr!("Nome non valido: {name:?} (1-63 byte)", "Invalid name: {name:?} (1-63 bytes)"))
        } else {
            Ok(())
        }
    }

    fn quote(&self, name: &str) -> String {
        pg::quote_ident(name)
    }

    fn normalize_type(&self, t: &str) -> Result<String, String> {
        rewrite::canonical_type(t)
    }

    fn normalize_expr(&self, e: &str) -> Result<String, String> {
        rewrite::canonical_expr(e)
    }

    fn rename_column_in_expr(&self, expr: &str, old: &str, new: &str) -> Result<String, String> {
        rewrite::rename_column_in_expr(expr, old, new)
    }

    fn rename_column_in_index(&self, definition: &str, old: &str, new: &str) -> Result<String, String> {
        rewrite::rename_in_index(definition, None, Some((old, new)))
    }

    fn rename_table_in_index(&self, definition: &str, table: &QName) -> Result<String, String> {
        rewrite::rename_in_index(definition, Some(table), None)
    }

    fn expr_uses_column(&self, expr: &str, column: &str) -> bool {
        rewrite::expr_uses_column(expr, column)
    }

    fn index_uses_column(&self, definition: &str, column: &str) -> bool {
        rewrite::index_uses_column(definition, column)
    }

    fn read_grant(&self, sql: &str) -> Option<(BTreeSet<String>, Vec<String>)> {
        grant::parse(sql)
    }

    fn facts(&self, sql: &str) -> Arc<TextFacts> {
        facts::facts(sql)
    }
}

impl CompareLanguage for Postgres {
    fn write_comment(&self, table: &QName, column: Option<&str>, comment: &str) -> String {
        let q = pg::quote_qname(table);
        match column {
            Some(c) => format!("COMMENT ON COLUMN {q}.{} IS {};", pg::quote_ident(c), pg::literal(comment)),
            None => format!("COMMENT ON TABLE {q} IS {};", pg::literal(comment)),
        }
    }

    fn write_owner(&self, table: &QName, owner: &str) -> String {
        format!("ALTER TABLE {} OWNER TO {};", pg::quote_qname(table), pg::quote_ident(owner))
    }

    fn write_sequence_owner(&self, sequence: &QName, column: &str) -> String {
        format!("ALTER SEQUENCE {} OWNED BY {column};", pg::quote_qname(sequence))
    }

    fn write_grant(&self, object: &QName, privileges: &BTreeSet<String>, role: &str) -> String {
        grant::statement(object, privileges, role)
    }

    fn rename_table_in_trigger(&self, definition: &str, from: &QName, to: &QName) -> Result<String, String> {
        rewrite::rename_in_trigger(definition, from, to)
    }

    fn table_part(&self, o: &Opaque) -> Option<Part> {
        table_parts::part_of(o)
    }

    fn write_part_comment(&self, table: &QName, index: bool, name: &str, comment: &str) -> String {
        write::part_comment(table, index, name, comment)
    }

    fn is_comment(&self, o: &Opaque) -> bool {
        part_comments::is_one(o)
    }

    fn comparable_table_part(&self, o: &Opaque, s: &Schema, domains: &Domains) -> Option<String> {
        table_parts::key(o, s, domains)
    }

    fn table_part_roles(&self, sql: &str, role: &dyn Fn(&str) -> String) -> Option<String> {
        table_parts::with_roles(sql, role)
    }

    fn rename_column_in_table_part(&self, sql: &str, from: &str, to: &str) -> Option<String> {
        table_parts::rename_column(sql, from, to)
    }

    fn rewrites(&self, kind: &str, sql: &str) -> bool {
        kind == "view" || (kind == "function" && plan::reads_body(sql)) || table_parts::rewrites(kind, sql)
    }

    fn comparable_statement(&self, sql: &str) -> String {
        same::normalize_stmt(sql)
    }

    fn settle(&self, s: &mut Schema) {
        partitions::whole_indexes(s);
    }

    fn settle_both(&self, project: &mut Schema, db: &mut Schema, base: [&mut Schema; 2]) {
        partitions::names_on_both(project, db, base);
    }

    fn domains(&self, s: &Schema) -> Domains {
        alike::domains(s)
    }

    fn comparable_object(&self, sql: &str, domains: &Domains) -> String {
        same::normalize_with(sql, domains)
    }

    fn comparable_table(&self, t: &Table, domains: &Domains) -> Table {
        alike::table(t, domains)
    }

    fn text_primary_key(&self, stmts: &[&Opaque]) -> Vec<String> {
        text_table::primary_key(stmts)
    }

    fn comparable_text_table(&self, stmts: &[&Opaque], primary_key: &dyn Fn(&QName) -> Vec<String>, domains: &Domains) -> Option<String> {
        text_table::key(stmts, primary_key, domains)
    }

    fn read_sequence(&self, stmts: &[&Opaque], owner: Option<&String>) -> Option<Sequence> {
        same::sequence(stmts, owner)
    }

    fn read_role(&self, o: &Opaque) -> Option<String> {
        same::role_of(o)
    }

    fn read_sequence_owner(&self, o: &Opaque) -> Option<(QName, Option<String>)> {
        same::owner_statement(o)
    }

    fn is_serial(&self, data_type: &str) -> bool {
        serial::base(data_type).is_some()
    }

    fn as_serial(&self, table: &QName, c: &Column, owner: &dyn Fn(&QName) -> Option<String>) -> Option<(Column, QName)> {
        serial::shortened(table, c, owner)
    }

    fn is_serial_sequence(&self, o: &Opaque, data_type: &str) -> bool {
        serial::is_usual(o, data_type)
    }

    fn long_name(&self, name: &str, what: Option<&str>) -> Option<String> {
        (name.len() > 63).then(|| match what {
            Some(what) => crate::tr!("Nome di {what} oltre 63 byte: Postgres lo tronca", "Name of the {what} over 63 bytes: Postgres truncates it"),
            None => crate::tr!("{name}: nome oltre 63 byte", "{name}: name over 63 bytes"),
        })
    }

    fn is_reserved(&self, name: &str) -> bool {
        pg::quote_ident(name) != name && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && pg::is_reserved(name)
    }

    fn type_issue(&self, data_type: &str, user: &UserTypes) -> Option<TypeIssue> {
        facts::type_issue(data_type, user)
    }

    fn type_family(&self, data_type: &str, user: &UserTypes) -> String {
        facts::family(data_type, user, 0)
    }

    fn is_plain_index(&self, index: &Index) -> bool {
        facts::plain_columns(index)
    }

    fn full_script(&self, schema: &Schema) -> Vec<String> {
        let (schema, comments) = comments::last(schema);
        let (mut schema, of_parts) = part_comments::last(&schema);
        partitions::whole_indexes(&mut schema);
        let mut script = partitions::script(&schema, script::full_script(&schema));
        script.extend(comments.into_iter().chain(of_parts));
        script.into_iter().flat_map(|s| write::storage_apart(&s).map_or(vec![s], |(create, later)| std::iter::once(create).chain(later).collect())).collect()
    }

    fn index_place(&self, definition: &str) -> Option<(String, String)> {
        facts::index_place(definition)
    }

    fn rename_index(&self, definition: &str, name: &str) -> Result<String, String> {
        rewrite::rename_index(definition, name)
    }

    fn rename_tables(&self, sql: &str, renamed: &BTreeMap<QName, QName>) -> String {
        rewrite::rename_tables_in(sql, renamed)
    }
}

impl ScriptLanguage for Postgres {
    fn function_signature(&self, sql: &str) -> Option<String> {
        super::calls::signature(sql, &Domains::new())
    }

    fn held_columns(&self, from: &Schema, to: &Schema, renames: &Renames, version: Option<&str>) -> Vec<(QName, String, String)> {
        plan::held_columns(from, to, renames, version)
    }

    fn follow_types(&self, from: &Schema, to: &mut Schema, project: &Schema, renames: &Renames, unchanged: &dyn Fn(&ItemKey) -> bool) {
        plan::follow_types(from, to, project, renames, unchanged)
    }

    fn migrate(&self, from: &Schema, to: &Schema, renames: &Renames, o: &PlanOptions, version: Option<&str>, roles: &dyn Fn(&str) -> String) -> Plan {
        let (steps, excluded) = comments::after(from, to, o, |from, to| part_comments::after(from, to, renames, |from, to| trigger_states::after(from, to, renames, |from, to| {
            table_parts::around(from, to, renames, roles, |from, to| plan::migrate(from, to, renames, o, version, roles))
        })));
        // Not known: the statements are only those that every version has.
        let old = version.and_then(|v| v.split('.').next()?.parse::<u32>().ok()).is_none_or(|v| v < 16);
        let apart = |s: Step| match write::storage_apart(&s.sql).filter(|_| old) {
            Some((create, later)) => std::iter::once(create).chain(later).map(|sql| Step { sql, ..s.clone() }).collect(),
            None => vec![s],
        };
        Plan { steps: partitions::plan(to, steps.into_iter().flat_map(apart).collect()), excluded, ..Plan::default() }
    }

    fn about_tables(&self, sql: &str) -> Vec<QName> {
        facts::about_tables(sql)
    }
}

impl MigrationLanguage for Postgres {
    fn view_deps(&self, sql: &str) -> BTreeSet<String> {
        script::view_deps(sql)
    }

    fn named_by(&self, objects: &[Vec<&str>]) -> BTreeMap<usize, BTreeSet<usize>> {
        super::order::named_by(objects)
    }

    fn drop_object(&self, kind: &str, name: &QName, stmts: &[&Opaque]) -> Option<Vec<(String, bool)>> {
        plan::drop_object(kind, name, stmts)
    }

    fn if_exists(&self, drop: &str) -> String {
        flyway::if_exists(drop)
    }

    fn if_view_exists(&self, view: &QName, sql: &str) -> String {
        flyway::if_view_exists(view, sql)
    }

    fn no_body_check(&self) -> &'static str {
        flyway::NO_BODY_CHECK_LOCAL
    }

    fn local_setting(&self, sql: &str) -> Option<&'static str> {
        flyway::local_setting(sql)
    }

    fn outside_conflict(&self, tx: &[String], outside: &[String]) -> Option<String> {
        flyway::outside_conflict(tx, outside)
    }
}
