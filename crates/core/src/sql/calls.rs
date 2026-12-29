//! What PostgreSQL writes from the signature of a function: the arguments of a call are cast to its
//! parameters, and `t.a%TYPE` is the type that the column had. Only for keys, as [`super::alike`].

use super::language::Domains;
use super::same::type_of;
use super::{alike::type_key, serial};
use crate::model::*;
use pg_query::protobuf::FunctionParameterMode;
use pg_query::NodeEnum;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn bare(q: &QName) -> String {
    if q.schema == "public" { q.name.clone() } else { q.to_string() }
}

/// The name of a function with the types of its parameters, however they are written; `None` for anything else.
pub(super) fn signature(sql: &str, known: &Domains) -> Option<String> {
    let node = pg_query::parse(sql, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node?;
    let NodeEnum::CreateFunctionStmt(f) = node else { return None };
    let mut out = vec![];
    for p in &f.parameters {
        let Some(NodeEnum::FunctionParameter(p)) = &p.node else { return None };
        if matches!(p.mode(), FunctionParameterMode::FuncParamOut | FunctionParameterMode::FuncParamTable) {
            continue;
        }
        let mut t = serde_json::to_value(p.arg_type.as_ref()?).ok()?;
        of_column(&mut t, known);
        t["typmods"] = Value::Null;
        // The schema of a type is part of it, but for the ones found without it.
        let schema = match names(&t["names"])[..] {
            [schema, _] if !matches!(schema, "public" | "pg_catalog") => format!("{schema}."),
            _ => String::new(),
        };
        out.push(format!("{schema}{}", type_key(&t)?));
    }
    let name = super::pg::strings(&f.funcname).join(".");
    Some(format!("{}({})", name.strip_prefix("public.").unwrap_or(&name), out.join(", ")))
}

/// The types of the parameters a call gives values to; `None` when their number changes from call to call.
fn parameters(sql: &str) -> Option<Vec<Option<String>>> {
    let node = pg_query::parse(sql, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node?;
    let NodeEnum::CreateFunctionStmt(f) = node else { return None };
    let mut out = vec![];
    for p in &f.parameters {
        let Some(NodeEnum::FunctionParameter(p)) = &p.node else { return None };
        match p.mode() {
            FunctionParameterMode::FuncParamVariadic => return None,
            FunctionParameterMode::FuncParamOut | FunctionParameterMode::FuncParamTable => {}
            _ => out.push(p.arg_type.as_ref().and_then(|t| type_key(&serde_json::to_value(t).ok()?))),
        }
    }
    Some(out)
}

/// The functions that the tables may call, when there is only one with the name: only then it is known which one is called.
pub(super) fn functions(s: &Schema) -> BTreeMap<String, Vec<Option<String>>> {
    let checks = |t: &'_ Table| t.constraints.iter().filter_map(|c| if let ConstraintKind::Check { expr } = &c.kind { Some(expr.clone()) } else { None }).collect::<Vec<_>>();
    let columns = |c: &Column| c.default.iter().cloned().chain(c.generated.iter().map(|g| g.expr.clone())).collect::<Vec<_>>();
    let mut texts: Vec<String> = s.tables.values().flat_map(|t| checks(t).into_iter().chain(t.indexes.iter().map(|i| i.definition.clone())).chain(t.columns.iter().flat_map(columns))).filter(|x| x.contains('(')).collect();
    texts.extend(s.opaque.iter().filter(|o| matches!(o.kind.as_str(), "table" | "table-part")).map(|o| o.sql.clone()));
    let texts = texts.join("\n").to_lowercase();
    let mut found: BTreeMap<String, Vec<Option<Vec<Option<String>>>>> = BTreeMap::new();
    for o in s.opaque.iter().filter(|o| o.kind == "function" && crate::project::layout::stmt_rank(&o.sql) == 0) {
        if let Some(q) = o.name.as_ref().filter(|q| texts.contains(&q.name.to_lowercase())) {
            found.entry(bare(q)).or_default().push(parameters(&o.sql));
        }
    }
    found.into_iter().filter_map(|(q, v)| match <[_; 1]>::try_from(v) {
        Ok([Some(p)]) => Some((q, p)),
        _ => None,
    }).collect()
}

/// The types of the columns, when a function takes the one of a column.
pub(super) fn columns(s: &Schema) -> BTreeMap<String, String> {
    if !s.opaque.iter().any(|o| o.kind == "function" && o.sql.to_uppercase().contains("%TYPE")) {
        return BTreeMap::new();
    }
    let own = |t: &Table| t.columns.iter().map(|c| (format!("{}.{}", t.name, c.name), serial::base(&c.data_type).unwrap_or(&c.data_type).to_string())).collect::<Vec<_>>();
    s.tables.values().flat_map(own).collect()
}

fn names(list: &Value) -> Vec<&str> {
    list.as_array().into_iter().flatten().filter_map(|n| n["node"]["String"]["sval"].as_str()).collect()
}

/// `t.a%TYPE` is the type of the column.
pub(super) fn of_column(t: &mut Value, known: &Domains) {
    if t["pct_type"] != true {
        return;
    }
    let column = match names(&t["names"])[..] {
        [table, column] => format!("public.{table}.{column}"),
        [schema, table, column] => format!("{schema}.{table}.{column}"),
        _ => return,
    };
    if let Some(mut found) = known.columns.get(&column).and_then(|c| type_of(c)).and_then(|t| serde_json::to_value(t).ok()) {
        found["setof"] = t["setof"].take();
        *t = found;
    }
}

/// The arguments without the casts to the parameters, and the row of the table written as `t.*`.
pub(super) fn arguments(v: &mut Value, t: &Table, known: &Domains) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| arguments(x, t, known)),
        Value::Object(m) => {
            m.values_mut().for_each(|x| arguments(x, t, known));
            let Some(call) = m.get_mut("FuncCall") else { return };
            let Some(parameters) = known.functions.get(&names(&call["funcname"]).join(".")) else { return };
            for (a, p) in call["args"].as_array_mut().into_iter().flatten().zip(parameters) {
                let cast = &a["node"]["TypeCast"];
                if p.is_some() && type_key(&cast["type_name"]) == *p {
                    *a = cast["arg"].clone();
                }
                let Some(fields) = a.pointer_mut("/node/ColumnRef/fields") else { continue };
                if names(fields) == [t.name.name.as_str()] && !t.columns.iter().any(|c| c.name == t.name.name) {
                    *fields = json!([{"node": {"AStar": {}}}]);
                }
            }
        }
        _ => {}
    }
}
