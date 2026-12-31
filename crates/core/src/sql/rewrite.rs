//! Canonicalising user input and renaming inside SQL fragments, through the Postgres AST (never by
//! text replacement).

use super::pg::{deparse_expr, deparse_type, quote_ident};
use crate::model::QName;
use pg_query::protobuf::{KeywordKind, Node, Token};
use pg_query::{DeparseOptions, NodeEnum, NodeMut};
use std::collections::BTreeMap;

fn first_stmt(sql: &str) -> Result<NodeEnum, String> {
    let r = pg_query::parse(sql, 0).map_err(|e| e.to_string())?;
    match r.protobuf.stmts.as_slice() {
        [s] => s.stmt.as_ref().and_then(|n| n.node.clone()).ok_or_else(|| crate::lang::pick("istruzione vuota", "empty statement").into()),
        _ => Err(crate::lang::pick("attesa una sola istruzione", "expected a single statement").into()),
    }
}

/// `varchar ( 35 )`, `int8`, `character varying(35)` → canonical short type. Errors on invalid SQL.
pub fn canonical_type(t: &str) -> Result<String, String> {
    match first_stmt(&format!("CREATE TABLE t (c {t})"))? {
        NodeEnum::CreateStmt(c) => match c.table_elts.first().and_then(|e| e.node.as_ref()) {
            Some(NodeEnum::ColumnDef(cd)) if c.table_elts.len() == 1 && cd.constraints.is_empty() && cd.coll_clause.is_none() => {
                deparse_type(cd.type_name.as_ref().ok_or(crate::lang::pick("tipo mancante", "missing type"))?)
            }
            _ => Err(crate::tr!("tipo non valido: {t}", "invalid type: {t}")),
        },
        _ => Err(crate::tr!("tipo non valido: {t}", "invalid type: {t}")),
    }
}

/// Canonical text of a scalar expression (default, check). Errors on invalid SQL.
pub fn canonical_expr(e: &str) -> Result<String, String> {
    match first_stmt(&format!("SELECT {e}"))? {
        NodeEnum::SelectStmt(s) if s.target_list.len() == 1 && s.from_clause.is_empty() => match s.target_list[0].node.as_ref() {
            Some(NodeEnum::ResTarget(rt)) if rt.name.is_empty() => deparse_expr(rt.val.as_deref().ok_or(crate::lang::pick("espressione vuota", "empty expression"))?),
            _ => Err(crate::tr!("espressione non valida: {e}", "invalid expression: {e}")),
        },
        _ => Err(crate::tr!("espressione non valida: {e}", "invalid expression: {e}")),
    }
}

/// Renames column references `old` → `new` (plain or qualified by any table/alias).
fn rename_columns(root: &mut NodeEnum, old: &str, new: &str) {
    // SAFETY: the pointers come from `nodes_mut` on `root`, which is exclusively borrowed for the
    // whole loop; we only overwrite string fields, never restructure the tree.
    for (n, _, _) in unsafe { root.nodes_mut() } {
        if let NodeMut::ColumnRef(c) = n
            && let Some(Node { node: Some(NodeEnum::String(s)) }) = unsafe { (*c).fields.last_mut() }
            && s.sval == old
        {
            s.sval = new.to_string();
        }
    }
}

/// Expression with column `old` renamed to `new`.
pub fn rename_column_in_expr(expr: &str, old: &str, new: &str) -> Result<String, String> {
    let NodeEnum::SelectStmt(mut s) = first_stmt(&format!("SELECT {expr}"))? else { return Err(crate::lang::pick("espressione non valida", "invalid expression").into()) };
    let rt = s.target_list.first_mut().and_then(|n| n.node.as_mut());
    let Some(NodeEnum::ResTarget(rt)) = rt else { return Err(crate::lang::pick("espressione non valida", "invalid expression").into()) };
    let mut val = rt.val.as_deref().and_then(|n| n.node.clone()).ok_or(crate::lang::pick("espressione vuota", "empty expression"))?;
    rename_columns(&mut val, old, new);
    deparse_expr(&Node { node: Some(val) })
}

/// `CREATE INDEX` definition with its table and/or a column renamed.
pub fn rename_in_index(def: &str, table: Option<&QName>, column: Option<(&str, &str)>) -> Result<String, String> {
    let NodeEnum::IndexStmt(mut ix) = first_stmt(def)? else { return Err(crate::lang::pick("definizione di indice non valida", "invalid index definition").into()) };
    if let (Some(t), Some(rv)) = (table, ix.relation.as_mut()) {
        rv.schemaname = t.schema.clone();
        rv.relname = t.name.clone();
    }
    if let Some((old, new)) = column {
        // Walked by hand: `nodes_mut` yields neither the index elements themselves nor INCLUDE
        // columns nor the WHERE clause.
        for p in ix.index_params.iter_mut().chain(ix.index_including_params.iter_mut()) {
            if let Some(NodeEnum::IndexElem(e)) = p.node.as_mut() {
                if e.name == old {
                    e.name = new.to_string();
                }
                if let Some(x) = e.expr.as_mut().and_then(|x| x.node.as_mut()) {
                    rename_columns(x, old, new);
                }
            }
        }
        if let Some(w) = ix.where_clause.as_mut().and_then(|w| w.node.as_mut()) {
            rename_columns(w, old, new);
        }
    }
    deparse_index(NodeEnum::IndexStmt(ix))
}

/// Same normalisation as the reader: default `btree` and apply-time flags are not part of the model.
fn deparse_index(node: NodeEnum) -> Result<String, String> {
    let NodeEnum::IndexStmt(mut ix) = node else { unreachable!() };
    if ix.access_method == "btree" {
        ix.access_method.clear();
    }
    ix.concurrent = false;
    ix.if_not_exists = false;
    NodeEnum::IndexStmt(ix).deparse(DeparseOptions::default()).map_err(|e| e.to_string())
}

/// `CREATE TRIGGER` with every mention of the table `from` (`ON`, and `FROM` of a constraint
/// trigger) changed to `to`, and so for the `ALTER TABLE` that enables or disables it
/// and for its comment.
pub fn rename_in_trigger(def: &str, from: &QName, to: &QName) -> Result<String, String> {
    let mut node = first_stmt(def)?;
    // `COMMENT ON TRIGGER g ON schema.table`: the names are a list.
    if let NodeEnum::CommentStmt(c) = &mut node
        && let Some(NodeEnum::List(l)) = c.object.as_mut().and_then(|o| o.node.as_mut())
        && let [table @ .., name] = super::pg::strings(&l.items).as_slice()
    {
        if super::pg::qname_of(table).as_ref() == Some(from) {
            let string = |s: &String| Node { node: Some(NodeEnum::String(pg_query::protobuf::String { sval: s.clone() })) };
            l.items = [&to.schema, &to.name, name].map(string).to_vec();
        }
        return node.deparse(DeparseOptions::default()).map_err(|e| e.to_string());
    }
    let tables: Vec<&mut pg_query::protobuf::RangeVar> = match &mut node {
        NodeEnum::CreateTrigStmt(t) => t.relation.iter_mut().chain(t.constrrel.iter_mut()).collect(),
        // `DISABLE TRIGGER`.
        NodeEnum::AlterTableStmt(a) => a.relation.iter_mut().collect(),
        _ => return Err(crate::lang::pick("definizione di trigger non valida", "invalid trigger definition").into()),
    };
    for rv in tables {
        let schema = if rv.schemaname.is_empty() { "public" } else { &rv.schemaname };
        if schema == from.schema && rv.relname == from.name {
            rv.schemaname = to.schema.clone();
            rv.relname = to.name.clone();
        }
    }
    node.deparse(DeparseOptions::default()).map_err(|e| e.to_string())
}

const PROBE: &str = "\u{1}probe";

/// True if the expression references column `col` (checked through the AST).
pub fn expr_uses_column(expr: &str, col: &str) -> bool {
    rename_column_in_expr(expr, col, PROBE).is_ok_and(|e| e != expr)
}

/// True if the index (elements, expressions or WHERE) references column `col`.
pub fn index_uses_column(def: &str, col: &str) -> bool {
    rename_in_index(def, None, Some((col, PROBE))).is_ok_and(|d| d != def)
}

/// `CREATE INDEX` definition with a new index name.
pub fn rename_index(def: &str, name: &str) -> Result<String, String> {
    let NodeEnum::IndexStmt(mut ix) = first_stmt(def)? else { return Err(crate::lang::pick("definizione di indice non valida", "invalid index definition").into()) };
    ix.idxname = name.to_string();
    deparse_index(NodeEnum::IndexStmt(ix))
}

/// Text of a view, trigger or comment with renamed tables replaced: every name token equal to an
/// old table name, unqualified or qualified with its schema (`users`, `public.users`, `users.id`).
/// shortcut: a column that has exactly the old table's name is renamed too; upgrade to an AST
/// rewrite if that ever matters.
pub fn rename_tables_in(sql: &str, renamed: &BTreeMap<QName, QName>) -> String {
    let Ok(tokens) = pg_query::scan_tokens(sql) else { return sql.to_string() };
    let text = |t: &pg_query::protobuf::ScanToken| &sql[t.start as usize..t.end as usize];
    let name_of = |t: &pg_query::protobuf::ScanToken| {
        let is_name = t.token == Token::Ident as i32 || matches!(KeywordKind::try_from(t.keyword_kind), Ok(KeywordKind::UnreservedKeyword | KeywordKind::ColNameKeyword));
        is_name.then(|| {
            let raw = text(t);
            if raw.starts_with('"') { raw.trim_matches('"').replace("\"\"", "\"") } else { raw.to_lowercase() }
        })
    };
    let mut edits = vec![];
    for (i, t) in tokens.iter().enumerate() {
        let Some(name) = name_of(t) else { continue };
        let qualifier = (i >= 2 && text(&tokens[i - 1]) == ".").then(|| name_of(&tokens[i - 2])).flatten();
        for (old, new) in renamed {
            // `public.users`, `public.users.id`, `users.id`, `users`; but not `o.users`, where
            // `o` is an alias and `users` a column.
            let hit = name == old.name
                && match &qualifier {
                    Some(s) => *s == old.schema,
                    None => i == 0 || text(&tokens[i - 1]) != ".",
                };
            if hit {
                edits.push((t.start as usize, t.end as usize, quote_ident(&new.name)));
            }
        }
    }
    let mut out = sql.to_string();
    for (start, end, with) in edits.into_iter().rev() {
        out.replace_range(start..end, &with);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalises_input() {
        assert_eq!(canonical_type("character varying ( 35 )").unwrap(), "varchar(35)");
        assert_eq!(canonical_type("int8").unwrap(), "bigint");
        assert!(canonical_type("varchar(35) NOT NULL").is_err());
        assert!(canonical_type("not a ( type").is_err());
        assert_eq!(canonical_expr("NOW( )").unwrap(), "now()");
        assert!(canonical_expr("1; drop table x").is_err());
        assert!(canonical_expr("a FROM t").is_err());
    }

    #[test]
    fn renames_through_the_ast() {
        assert_eq!(rename_column_in_expr("price >= 0 AND t.price < 10 AND prices > 1", "price", "cost").unwrap(), "cost >= 0 AND t.cost < 10 AND prices > 1");
        let def = "CREATE INDEX ix ON public.t (lower(name), id) WHERE name <> ''";
        assert_eq!(
            rename_in_index(def, Some(&QName::new("s", "u")), Some(("name", "title"))).unwrap(),
            "CREATE INDEX ix ON s.u (lower(title), id) WHERE title <> ''"
        );
        assert_eq!(rename_index(def, "ix2").unwrap(), "CREATE INDEX ix2 ON public.t (lower(name), id) WHERE name <> ''");
    }
}
