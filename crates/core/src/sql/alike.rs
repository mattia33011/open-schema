//! Expressions that PostgreSQL writes again in its own words: `a IN (1, 2)` comes back as
//! `a = ANY (ARRAY[1, 2])`, `'x'` as `'x'::text`. Both give the same key here. A key is only compared:
//! what is shown and what is applied keep their text.

use super::same::type_of;
use crate::model::*;
use pg_query::protobuf::{AExprKind, BoolExprType, FunctionParameterMode};
use pg_query::NodeEnum;
use serde_json::{json, Value};

/// The columns an expression may name, with the key of their type.
pub(super) type Types = Vec<(String, String)>;

const TEXT: [&str; 3] = ["text", "varchar", "bpchar"];

/// `None` for a type with a length: a cast to it changes the value.
fn type_key(t: &Value) -> Option<String> {
    let name = t["names"].as_array()?.last()?["node"]["String"]["sval"].as_str()?;
    let list = |k: &str| t[k].as_array().is_some_and(|a| !a.is_empty());
    (!list("typmods")).then(|| format!("{name}{}", if list("array_bounds") { "[]" } else { "" }))
}

pub(super) fn types(t: &Table) -> Types {
    let key = |c: &Column| {
        let mut v = serde_json::to_value(type_of(&c.data_type)?).ok()?;
        v["typmods"] = Value::Null;
        Some((c.name.clone(), type_key(&v)?))
    };
    t.columns.iter().filter_map(key).collect()
}

fn node<'a>(v: &'a Value, kind: &str) -> Option<&'a Value> {
    v["node"].get(kind)
}

fn column_type<'a>(v: &Value, types: &'a Types) -> Option<&'a str> {
    let [field] = node(v, "ColumnRef")?["fields"].as_array()?.as_slice() else { return None };
    let name = node(field, "String")?["sval"].as_str()?;
    types.iter().find(|(c, _)| c == name).map(|(_, t)| t.as_str())
}

/// The argument and the type of a cast.
fn cast(v: &Value) -> Option<(&Value, String)> {
    let c = node(v, "TypeCast")?;
    Some((&c["arg"], type_key(&c["type_name"])?))
}

/// The constant without the cast to `to`, the type it has there anyway.
fn uncast(v: &mut Value, to: &str) {
    if let Some((arg, t)) = cast(v)
        && t == to
        && node(arg, "AConst").is_some()
    {
        *v = arg.clone();
    }
}

fn operation(op: &str, l: &Value, r: &Value) -> Value {
    json!({"node": {"AExpr": {"kind": AExprKind::AexprOp as i32, "name": [{"node": {"String": {"sval": op}}}], "lexpr": l, "rexpr": r}}})
}

fn both(kind: BoolExprType, args: [Value; 2]) -> Value {
    json!({"node": {"BoolExpr": {"boolop": kind as i32, "args": args, "xpr": null}}})
}

fn number(v: &str) -> Option<Value> {
    let val = match v.parse::<i32>() {
        Ok(n) => json!({"Ival": {"ival": n}}),
        Err(_) => {
            let digits = v.strip_prefix('-').unwrap_or(v);
            let plain = digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') && digits.starts_with(|c: char| c.is_ascii_digit());
            plain.then(|| json!({"Fval": {"fval": v}}))?
        }
    };
    Some(json!({"node": {"AConst": {"isnull": false, "val": val}}}))
}

fn simple_cast(v: &Value, types: &Types) -> Option<Value> {
    let (arg, to) = cast(v)?;
    if let Some(s) = node(arg, "AConst").and_then(|c| c["val"]["Sval"]["sval"].as_str()) {
        return match to.as_str() {
            t if TEXT.contains(&t) => Some(arg.clone()),
            // `-1` comes back as `'-1'::integer`.
            "int4" | "numeric" => number(s),
            // `b'101'` comes back as `'101'::"bit"`.
            "bit" if s.bytes().all(|b| matches!(b, b'0' | b'1')) => Some(json!({"node": {"AConst": {"isnull": false, "val": {"Bsval": {"bsval": format!("b{s}")}}}}})),
            _ => None,
        };
    }
    let texts = node(arg, "AArrayExpr").and_then(|a| a["elements"].as_array()).is_some_and(|e| e.iter().all(|x| node(x, "AConst").is_some_and(|c| !c["val"]["Sval"].is_null())));
    let varchar = matches!(column_type(arg, types), Some("varchar"));
    ((to == "text" && varchar) || (to == "text[]" && texts)).then(|| arg.clone())
}

/// Whether the value is a `numeric`, as far as it can be told: an integer constant beside it becomes one.
fn is_numeric(v: &Value, types: &Types) -> bool {
    if let Some(e) = node(v, "AExpr") {
        let arithmetic = e["name"].as_array().and_then(|n| n.last()).and_then(|n| n["node"]["String"]["sval"].as_str()).is_some_and(|o| matches!(o, "+" | "-" | "*" | "/" | "%"));
        return arithmetic && (is_numeric(&e["lexpr"], types) || is_numeric(&e["rexpr"], types));
    }
    column_type(v, types) == Some("numeric") || cast(v).is_some_and(|(_, t)| t == "numeric") || node(v, "AConst").is_some_and(|c| !c["val"]["Fval"].is_null())
}

/// Functions that take a `text` only: a shorter character type is cast to it without saying.
const OF_TEXT: [&str; 10] = ["upper", "lower", "btrim", "ltrim", "rtrim", "substring", "replace", "left", "right", "md5"];

fn text_function(v: &Value) -> bool {
    node(v, "FuncCall").and_then(|f| f["funcname"].as_array()?.last()?["node"]["String"]["sval"].as_str()).is_some_and(|n| OF_TEXT.contains(&n))
}

/// `c::text` is `c` where nothing but a `text` fits.
fn uncast_column(v: &mut Value, types: &Types) {
    if let Some((arg, t)) = cast(v)
        && t == "text"
        && column_type(arg, types) == Some("bpchar")
    {
        *v = arg.clone();
    }
}

/// `(a, b) = (1, 2)` comes back as `a = 1 AND b = 2`.
fn by_columns(op: &str, l: &Value, r: &Value, types: &Types) -> Option<Value> {
    let row = |v: &Value| node(v, "RowExpr").and_then(|r| r["args"].as_array().cloned());
    let (l, r) = (row(l)?, row(r)?);
    let kind = match op {
        "=" => BoolExprType::AndExpr,
        "<>" => BoolExprType::OrExpr,
        _ => return None,
    };
    let one = |(l, r): (&Value, &Value)| {
        let mut v = operation(op, l, r);
        simple_operation(&mut v["node"]["AExpr"], types).unwrap_or(v)
    };
    let args: Vec<Value> = l.iter().zip(&r).map(one).collect();
    (l.len() == r.len()).then(|| json!({"node": {"BoolExpr": {"boolop": kind as i32, "args": args, "xpr": null}}}))
}

fn simple_operation(e: &mut Value, types: &Types) -> Option<Value> {
    let kind = AExprKind::try_from(e["kind"].as_i64()? as i32).ok()?;
    let op = e["name"].as_array()?.last()?["node"]["String"]["sval"].as_str()?.to_string();
    if kind == AExprKind::AexprOp
        && let Some(v) = by_columns(&op, &e["lexpr"], &e["rexpr"], types)
    {
        return Some(v);
    }
    let compares = matches!(op.as_str(), "=" | "<>" | "<" | ">" | "<=" | ">=");
    if compares || matches!(op.as_str(), "+" | "-" | "*" | "/" | "%") {
        if compares || is_numeric(&e["rexpr"], types) {
            uncast(&mut e["lexpr"], "numeric");
        }
        if compares || is_numeric(&e["lexpr"], types) {
            uncast(&mut e["rexpr"], "numeric");
        }
    }
    if compares && text_function(&e["rexpr"]) {
        uncast_column(&mut e["lexpr"], types);
    }
    if compares && text_function(&e["lexpr"]) {
        uncast_column(&mut e["rexpr"], types);
    }
    // A constant takes the type of the column it is compared with.
    if let Some(t) = column_type(&e["lexpr"], types) {
        let r = &mut e["rexpr"]["node"];
        if let Some(l) = r.get("List").and_then(|l| l.get("items")).or(r.get("AArrayExpr").and_then(|a| a.get("elements"))).and_then(Value::as_array) {
            let mut l = l.clone();
            l.iter_mut().for_each(|x| uncast(x, t));
            *r = json!({"List": {"items": l}});
        } else {
            uncast(&mut e["rexpr"], t);
        }
    } else if let Some(t) = column_type(&e["rexpr"], types) {
        uncast(&mut e["lexpr"], t);
    }
    let (l, r) = (&e["lexpr"], &e["rexpr"]);
    let items = |v: &Value| v["node"]["List"]["items"].as_array().or(v["node"]["AArrayExpr"]["elements"].as_array()).cloned();
    match kind {
        AExprKind::AexprLike | AExprKind::AexprIlike | AExprKind::AexprSimilar => Some(operation(&op, l, r)),
        AExprKind::AexprIn | AExprKind::AexprOpAny | AExprKind::AexprOpAll => {
            let list = items(r)?;
            let any = kind == AExprKind::AexprOpAny || (kind == AExprKind::AexprIn && op == "=");
            Some(match list.as_slice() {
                [one] => operation(&op, l, one),
                _ => json!({"node": {"any": any, "op": op, "lexpr": l, "list": list}}),
            })
        }
        AExprKind::AexprBetween | AExprKind::AexprNotBetween => {
            let list = items(r)?;
            let [low, high] = list.as_slice() else { return None };
            Some(if kind == AExprKind::AexprBetween {
                both(BoolExprType::AndExpr, [operation(">=", l, low), operation("<=", l, high)])
            } else {
                both(BoolExprType::OrExpr, [operation("<", l, low), operation(">", l, high)])
            })
        }
        AExprKind::AexprBetweenSym | AExprKind::AexprNotBetweenSym => {
            let list = items(r)?;
            let [one, two] = list.as_slice() else { return None };
            let inside = |low, high| both(BoolExprType::AndExpr, [operation(">=", l, low), operation("<=", l, high)]);
            let outside = |low, high| both(BoolExprType::OrExpr, [operation("<", l, low), operation(">", l, high)]);
            Some(if kind == AExprKind::AexprBetweenSym {
                both(BoolExprType::OrExpr, [inside(one, two), inside(two, one)])
            } else {
                both(BoolExprType::AndExpr, [outside(one, two), outside(two, one)])
            })
        }
        AExprKind::AexprOp => Some(operation(&op, l, r)),
        _ => None,
    }
}

/// From the leaves up: positions go away, and what PostgreSQL rewrites takes one form.
pub(super) fn simplify(v: &mut Value, types: &Types) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| simplify(x, types)),
        Value::Object(m) => {
            m.retain(|k, _| !matches!(k.as_str(), "location" | "arg_location" | "stmt_location" | "stmt_len" | "list_start" | "list_end" | "rexpr_list_start" | "rexpr_list_end"));
            m.values_mut().for_each(|x| simplify(x, types));
            if let Some(s) = simple_cast(v, types) {
                *v = s;
            } else if let Some(s) = v.get_mut("node").and_then(|n| n.get_mut("AExpr")).and_then(|e| simple_operation(e, types)) {
                *v = s;
            }
            if text_function(v) {
                v["node"]["FuncCall"]["args"].as_array_mut().into_iter().flatten().for_each(|a| uncast_column(a, types));
            }
            of_sequence(v);
            unqualify(v);
            flatten(v);
        }
        _ => {}
    }
}

/// `nextval('public.s'::regclass)` is `nextval('s')`.
fn of_sequence(v: &mut Value) {
    let name = node(v, "FuncCall").and_then(|f| f["funcname"].as_array()?.last()?["node"]["String"]["sval"].as_str());
    if name.is_some_and(|n| matches!(n, "nextval" | "currval" | "setval"))
        && let Some(s) = v["node"]["FuncCall"]["args"].get_mut(0)
    {
        uncast(s, "regclass");
        let text = &mut s["node"]["AConst"]["val"]["Sval"]["sval"];
        if let Some(bare) = text.as_str().and_then(|t| t.strip_prefix("public.")).map(String::from) {
            *text = bare.into();
        }
    }
}

/// `public.f(x)` is `f(x)`: a name without a schema is of `public`, or of PostgreSQL. An operator class is found by its name.
fn unqualify(v: &mut Value) {
    if let Some(names) = v.get_mut("funcname").and_then(Value::as_array_mut)
        && names.len() == 2
        && names[0]["node"]["String"]["sval"].as_str().is_some_and(|s| matches!(s, "public" | "pg_catalog"))
    {
        names.remove(0);
    }
    if let Some(names) = v.get_mut("opclass").and_then(Value::as_array_mut)
        && names.len() == 2
    {
        names.remove(0);
    }
}

/// In the expressions of a table `t.a` can only be its column `a`.
fn own_columns(v: &mut Value) {
    if let Some(fields) = v.get_mut("ColumnRef").and_then(|c| c["fields"].as_array_mut()) {
        fields.drain(..fields.len().saturating_sub(1));
        return;
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(own_columns),
        Value::Object(m) => m.values_mut().for_each(own_columns),
        _ => {}
    }
}

/// `(a AND b) AND c` is `a AND b AND c`.
fn flatten(v: &mut Value) {
    let Some(b) = v.get_mut("node").and_then(|n| n.get_mut("BoolExpr")) else { return };
    let op = b["boolop"].clone();
    if op == BoolExprType::NotExpr as i32 {
        return;
    }
    let Some(args) = b["args"].as_array_mut() else { return };
    *args = std::mem::take(args).into_iter().flat_map(|a| match node(&a, "BoolExpr") {
        Some(inner) if inner["boolop"] == op => inner["args"].as_array().cloned().unwrap_or_default(),
        _ => vec![a],
    }).collect();
}

/// The order of the fields depends on how `serde_json` is built: here it is always the same.
pub(super) fn text(mut v: Value) -> String {
    v.sort_all_objects();
    v.to_string()
}

fn key(sql: &str, types: &Types) -> Option<String> {
    let mut v = serde_json::to_value(pg_query::parse(sql, 0).ok()?.protobuf.stmts).ok()?;
    own_columns(&mut v);
    simplify(&mut v, types);
    Some(text(v))
}

/// `fillfactor = 50` comes back as `fillfactor='50'`.
fn index_key(definition: &str, types: &Types) -> Option<String> {
    let mut stmts = pg_query::parse(definition, 0).ok()?.protobuf.stmts;
    let NodeEnum::IndexStmt(i) = stmts.first_mut()?.stmt.as_mut()?.node.as_mut()? else { return None };
    let options = super::text_table::options(&std::mem::take(&mut i.options))?;
    let mut v = serde_json::to_value(stmts).ok()?;
    own_columns(&mut v);
    simplify(&mut v, types);
    Some(format!("{} {options}", text(v)))
}

/// `text[][]` and `text[3]` are `text[]`: PostgreSQL does not keep the dimensions.
fn one_dimension(t: &str) -> String {
    match t.split_once('[') {
        Some((base, rest)) if !t.contains('"') && rest.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'[' | b']')) => format!("{base}[]"),
        _ => t.to_string(),
    }
}

/// The table with the texts of its parts as they are compared.
pub(crate) fn table(t: &Table) -> Table {
    let mut out = t.clone();
    for c in &mut out.columns {
        c.default = super::same::default_text(c);
        c.data_type = one_dimension(&c.data_type);
    }
    if out.columns.iter().any(|c| c.default.is_some() || c.generated.is_some()) {
        let types = types(t);
        for e in out.columns.iter_mut().flat_map(|c| c.default.iter_mut().chain(c.generated.iter_mut().map(|g| &mut g.expr))) {
            if let Some(k) = key(&format!("SELECT {e}"), &types) {
                *e = k;
            }
        }
    }
    let checks = t.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Check { .. }));
    if !checks && t.indexes.is_empty() {
        return out;
    }
    let types = types(t);
    for c in &mut out.constraints {
        if let ConstraintKind::Check { expr } = &mut c.kind
            && let Some(k) = key(&format!("SELECT {expr}"), &types)
        {
            *expr = k;
        }
    }
    for i in &mut out.indexes {
        i.definition = index_key(&i.definition, &types).unwrap_or_else(|| std::mem::take(&mut i.definition));
    }
    out
}

/// The key of a function or a domain; `None` for anything else.
pub(crate) fn object(sql: &str) -> Option<String> {
    let parsed = pg_query::parse(sql, 0).ok()?;
    let [stmt] = parsed.protobuf.stmts.as_slice() else { return None };
    let stmt = stmt.stmt.as_ref()?;
    let mut v = serde_json::to_value(stmt).ok()?;
    match stmt.node.as_ref()? {
        NodeEnum::CreateFunctionStmt(_) => {
            let f = &mut v["node"]["CreateFunctionStmt"];
            // `CREATE OR REPLACE` creates the same object as `CREATE` (the database prints the former).
            f["replace"] = false.into();
            if let Some(options) = f["options"].as_array_mut() {
                options.sort_by_key(|o| o["node"]["DefElem"]["defname"].as_str().unwrap_or_default().to_string());
            }
            for p in f["parameters"].as_array_mut().into_iter().flatten() {
                let p = &mut p["node"]["FunctionParameter"];
                if p["mode"] == FunctionParameterMode::FuncParamDefault as i32 {
                    p["mode"] = (FunctionParameterMode::FuncParamIn as i32).into();
                }
                if let Some(t) = type_key(&p["arg_type"]) {
                    uncast(&mut p["defexpr"], &t);
                }
            }
        }
        NodeEnum::CreateExtensionStmt(_) => v["node"]["CreateExtensionStmt"]["if_not_exists"] = false.into(),
        NodeEnum::CreateDomainStmt(_) => {
            let d = &mut v["node"]["CreateDomainStmt"];
            let name = d["domainname"].as_array()?.last()?["node"]["String"]["sval"].as_str()?.to_string();
            // The names PostgreSQL gives to the checks that have none, and its order.
            let constraints = d["constraints"].as_array_mut();
            let is_check = |c: &Value| c["node"]["Constraint"]["contype"] == pg_query::protobuf::ConstrType::ConstrCheck as i32;
            let named = |c: &Value| c["node"]["Constraint"]["conname"].as_str().unwrap_or_default().to_string();
            if let Some(constraints) = constraints {
                let mut names = super::read::Names::default();
                constraints.iter().map(named).filter(|n| !n.is_empty()).for_each(|n| {
                    names.pick(&n, ("", "", ""));
                });
                for c in constraints.iter_mut().filter(|c| is_check(c) && named(c).is_empty()) {
                    c["node"]["Constraint"]["conname"] = names.pick("", (&name, "", "check")).into();
                }
                constraints.sort_by_key(|c| (named(c), c["node"]["Constraint"]["contype"].as_i64()));
            }
        }
        _ => return None,
    }
    simplify(&mut v, &vec![]);
    Some(text(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(expr: &str) -> String {
        let cols = [("a", "int4"), ("n", "numeric"), ("s", "text"), ("v", "varchar"), ("d", "date"), ("c", "bpchar")];
        key(&format!("SELECT {expr}"), &cols.map(|(c, t)| (c.to_string(), t.to_string())).to_vec()).unwrap()
    }

    #[test]
    fn what_postgres_writes_again_is_the_same() {
        for (project, db) in [
            ("a IN (1, 2)", "a = ANY (ARRAY[1, 2])"),
            ("a NOT IN (1, 2)", "a <> ALL (ARRAY[1, 2])"),
            ("a IN (1)", "a = 1"),
            ("s LIKE 'x%'", "s ~~ 'x%'::text"),
            ("s NOT ILIKE 'x%'", "s !~~* 'x%'::text"),
            ("a BETWEEN 1 AND 3 AND s <> ''", "((a >= 1) AND (a <= 3)) AND (s <> ''::text)"),
            ("a NOT BETWEEN 1 AND 3", "(a < 1) OR (a > 3)"),
            ("a > -1", "a > '-1'::integer"),
            ("n >= 0", "n >= (0)::numeric"),
            ("n > -1.5", "n > '-1.5'::numeric"),
            ("d > '2020-01-01'", "d > '2020-01-01'::date"),
            ("v = 'q'", "(v)::text = 'q'::text"),
            ("n * (1 + n / 100) > 5", "(n * ((1)::numeric + (n / (100)::numeric))) > (5)::numeric"),
            ("extract(year FROM d) > 2000", "EXTRACT(year FROM d) > (2000)::numeric"),
            ("c = upper(c)", "(c)::text = upper((c)::text)"),
            ("t.a > 0 AND public.f(a) > 1", "(a > 0) AND (f(a) > 1)"),
            ("(a, n) = (1, 2)", "(a = 1) AND (n = (2)::numeric)"),
            ("(a, n) <> (1, 2)", "(a <> 1) OR (n <> (2)::numeric)"),
            ("v SIMILAR TO 'a%'", "(v)::text ~ similar_to_escape('a%'::text)"),
            ("a BETWEEN SYMMETRIC 1 AND 2", "((a >= 1) AND (a <= 2)) OR ((a >= 2) AND (a <= 1))"),
            ("a NOT BETWEEN SYMMETRIC 1 AND 2", "((a < 1) OR (a > 2)) AND ((a < 2) OR (a > 1))"),
            ("nextval('public.s') > 0", "nextval('s'::regclass) > 0"),
            ("b'101' = b'1'", "'101'::\"bit\" = '1'::\"bit\""),
            ("v IN ('a', 'b')", "(v)::text = ANY ((ARRAY['a'::character varying, 'b'::character varying])::text[])"),
        ] {
            assert_eq!(check(project), check(db), "{project}");
        }
        assert_eq!(["text[][]", "integer[3]", "text[]", "text"].map(one_dimension), ["text[]", "integer[]", "text[]", "text"]);
    }

    #[test]
    fn what_changes_the_meaning_counts() {
        for (a, b) in [
            ("a IN (1, 2)", "a IN (1, 3)"),
            ("a IN (1, 2)", "a NOT IN (1, 2)"),
            ("a = ANY (ARRAY[1, 2])", "a = ALL (ARRAY[1, 2])"),
            ("a < ANY (ARRAY[1, 2])", "a = ANY (ARRAY[1, 2])"),
            ("s LIKE 'x'", "s ILIKE 'x'"),
            ("s LIKE 'x'", "s = 'x'"),
            ("a BETWEEN 1 AND 3", "a NOT BETWEEN 1 AND 3"),
            ("a > 1 AND (a > 2 OR a > 3)", "(a > 1 AND a > 2) OR a > 3"),
            // Compared as text, or as a number.
            ("a::text = '1'", "a = '1'"),
            ("a > 1", "a::numeric > 1"),
            ("s = 'abc'::varchar(2)", "s = 'abc'"),
            // Not the same number, and not the same length.
            ("a / 2 > 1", "a / 2::numeric > 1"),
            ("length(c) = 2", "length(c::text) = 2"),
            ("c = 'x'", "c::text = 'x'"),
            ("other.f(a) > 1", "f(a) > 1"),
            ("(a, n) = (1, 2)", "(a = 1) OR (n = 2)"),
            ("nextval('other.s') > 0", "nextval('s'::regclass) > 0"),
        ] {
            assert_ne!(check(a), check(b), "{a}");
        }
        assert_ne!(object("CREATE DOMAIN d AS text CHECK (VALUE <> '')"), object("CREATE DOMAIN d AS text CONSTRAINT other CHECK (VALUE <> '')"));
        assert_ne!(object("CREATE DOMAIN d AS int CHECK (VALUE > 0) CHECK (VALUE < 9)"), object("CREATE DOMAIN d AS int CHECK (VALUE > 0) CHECK (VALUE < 8)"));
        assert_ne!(object("CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql STRICT AS 'SELECT 1'"), object("CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql STABLE AS 'SELECT 1'"));
        assert_ne!(object("CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql AS 'SELECT 1'"), object("CREATE FUNCTION f(OUT a int) RETURNS int LANGUAGE sql AS 'SELECT 1'"));
    }
}
