//! Expressions that PostgreSQL writes again in its own words: `a IN (1, 2)` comes back as
//! `a = ANY (ARRAY[1, 2])`, `'x'` as `'x'::text`. Both give the same key here. A key is only compared:
//! what is shown and what is applied keep their text.

use super::pg::{literal, quote_ident, quote_qname};
use super::calls;
use super::constants::canonical;
use super::language::Domains;
use super::same::type_of;
use crate::model::*;
use pg_query::protobuf::{AExprKind, AlterTableType, BoolExprType, FunctionParameterMode, ObjectType, ParseResult};
use pg_query::{Node, NodeEnum};
use serde_json::{json, Value};

/// The columns an expression may name, with the key of their type.
pub(super) type Types = Vec<(String, String)>;

/// `None` when it is not a domain.
fn base_of<'a>(data_type: &str, domains: &'a Domains) -> Option<&'a str> {
    domains.get(data_type.strip_prefix("public.").unwrap_or(data_type)).map(String::as_str)
}

pub(crate) fn domains(s: &Schema) -> Domains {
    let types = s.opaque.iter().filter(|o| o.kind == "type");
    let direct: Domains = types.filter_map(|o| Some((o.name.as_ref()?, super::facts::facts(&o.sql).domain_base.clone()?))).map(|(q, base)| {
        (if q.schema == "public" { quote_ident(&q.name) } else { quote_qname(q) }, base)
    }).collect();
    let last = |base: &String| {
        let mut base = base.as_str();
        // No longer than there are domains, should they go round.
        for _ in 0..direct.len() {
            base = base_of(base, &direct).unwrap_or(base);
        }
        base.to_string()
    };
    let mut out: Domains = direct.iter().map(|(name, base)| (name.clone(), last(base))).collect();
    (out.functions, out.columns) = (calls::functions(s), calls::columns(s));
    out
}

const TEXT: [&str; 3] = ["text", "varchar", "bpchar"];

/// `None` for a type with a length: a cast to it changes the value.
pub(super) fn type_key(t: &Value) -> Option<String> {
    let name = t["names"].as_array()?.last()?["node"]["String"]["sval"].as_str()?;
    let list = |k: &str| t[k].as_array().is_some_and(|a| !a.is_empty());
    (!list("typmods")).then(|| format!("{name}{}", if list("array_bounds") { "[]" } else { "" }))
}

/// The key of a type, whatever its length; the one it is made of for a domain.
fn column_key(data_type: &str, domains: &Domains) -> Option<String> {
    let mut v = serde_json::to_value(type_of(base_of(data_type, domains).unwrap_or(data_type))?).ok()?;
    v["typmods"] = Value::Null;
    type_key(&v)
}

pub(super) fn types(t: &Table, domains: &Domains) -> Types {
    t.columns.iter().filter_map(|c| Some((c.name.clone(), column_key(&c.data_type, domains)?))).collect()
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

/// The constant without the cast to `to`, the type it has there anyway, and in one form.
fn uncast(v: &mut Value, to: &str) {
    if let Some((arg, t)) = cast(v)
        && t == to
        && node(arg, "AConst").is_some()
    {
        *v = arg.clone();
    }
    let Some(val) = node(v, "AConst").map(|c| &c["val"]) else { return };
    let (string, decimal) = (val["Sval"]["sval"].as_str(), val["Fval"]["fval"].as_str());
    let one = match to {
        "int2" | "int4" | "int8" | "numeric" => string.or(decimal).and_then(number),
        "float4" | "float8" if decimal.is_some() => decimal.and_then(number),
        _ => string.and_then(|s| canonical(s, to)).map(|s| json!({"node": {"AConst": {"isnull": false, "val": {"Sval": {"sval": s}}}}})),
    };
    if let Some(one) = one {
        *v = one;
    }
}

fn operation(op: &str, l: &Value, r: &Value) -> Value {
    json!({"node": {"AExpr": {"kind": AExprKind::AexprOp as i32, "name": [{"node": {"String": {"sval": op}}}], "lexpr": l, "rexpr": r}}})
}

fn both(kind: BoolExprType, args: [Value; 2]) -> Value {
    json!({"node": {"BoolExpr": {"boolop": kind as i32, "args": args, "xpr": null}}})
}

fn number(v: &str) -> Option<Value> {
    let v = &super::constants::number(v)?;
    let val = match v.parse::<i32>() {
        Ok(n) => json!({"Ival": {"ival": n}}),
        Err(_) => json!({"Fval": {"fval": v}}),
    };
    Some(json!({"node": {"AConst": {"isnull": false, "val": val}}}))
}

fn simple_cast(v: &Value, types: &Types) -> Option<Value> {
    let (arg, to) = cast(v)?;
    if let Some(s) = node(arg, "AConst").and_then(|c| c["val"]["Sval"]["sval"].as_str()) {
        return match to.as_str() {
            t if TEXT.contains(&t) => Some(arg.clone()),
            // `-1` comes back as `'-1'::integer`.
            "int4" | "int8" | "numeric" => number(s),
            // `b'101'` comes back as `'101'::"bit"`.
            "bit" if s.bytes().all(|b| matches!(b, b'0' | b'1')) => Some(json!({"node": {"AConst": {"isnull": false, "val": {"Bsval": {"bsval": format!("b{s}")}}}}})),
            t => canonical(s, t).map(|s| {
                let mut v = v.clone();
                v["node"]["TypeCast"]["arg"]["node"]["AConst"]["val"]["Sval"]["sval"] = s.into();
                v
            }),
        };
    }
    let texts = node(arg, "AArrayExpr").and_then(|a| a["elements"].as_array()).is_some_and(|e| e.iter().all(|x| node(x, "AConst").is_some_and(|c| !c["val"]["Sval"].is_null())));
    let from = column_type(arg, types);
    // A domain is cast to the type it is made of.
    ((to == "text" && from == Some("varchar")) || from == Some(to.as_str()) || (to == "text[]" && texts)).then(|| arg.clone())
}

/// Whether the value is a `numeric`, as far as it can be told: an integer constant beside it becomes one.
fn is_numeric(v: &Value, types: &Types) -> bool {
    if let Some(e) = node(v, "AExpr") {
        return operator(e).is_some_and(is_arithmetic) && (is_numeric(&e["lexpr"], types) || is_numeric(&e["rexpr"], types));
    }
    column_type(v, types) == Some("numeric") || cast(v).is_some_and(|(_, t)| t == "numeric") || node(v, "AConst").is_some_and(|c| !c["val"]["Fval"].is_null())
}

fn is_float(v: &Value, types: &Types) -> bool {
    if let Some(e) = node(v, "AExpr") {
        return operator(e).is_some_and(is_arithmetic) && (is_float(&e["lexpr"], types) || is_float(&e["rexpr"], types));
    }
    column_type(v, types) == Some("float8") || cast(v).is_some_and(|(_, t)| t == "float8") || function(v).is_some_and(|f| matches!(f, "random" | "date_part"))
}

/// An integer column becomes a `numeric` or a `float8` beside one; a constant that was cast does not say what is beside it.
fn uncast_integer(v: &mut Value, other: &Value, types: &Types) {
    let constant = cast(other).is_some_and(|(arg, _)| node(arg, "AConst").is_some());
    if let Some((arg, t)) = cast(v)
        && column_type(arg, types).is_some_and(|c| matches!(c, "int2" | "int4" | "int8"))
        && !constant
        && ((t == "numeric" && is_numeric(other, types)) || (t == "float8" && is_float(other, types)))
    {
        *v = arg.clone();
    }
}

fn operator(e: &Value) -> Option<&str> {
    e["name"].as_array()?.last()?["node"]["String"]["sval"].as_str()
}

fn is_arithmetic(op: &str) -> bool {
    matches!(op, "+" | "-" | "*" | "/" | "%")
}

fn function(v: &Value) -> Option<&str> {
    node(v, "FuncCall")?["funcname"].as_array()?.last()?["node"]["String"]["sval"].as_str()
}

/// Functions that take a `text` only: a shorter character type is cast to it without saying.
const OF_TEXT: [&str; 10] = ["upper", "lower", "btrim", "ltrim", "rtrim", "substring", "replace", "left", "right", "md5"];

fn text_function(v: &Value) -> bool {
    function(v).is_some_and(|n| OF_TEXT.contains(&n))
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
    let op = operator(e)?.to_string();
    if kind == AExprKind::AexprOp
        && let Some(v) = by_columns(&op, &e["lexpr"], &e["rexpr"], types)
    {
        return Some(v);
    }
    let compares = matches!(op.as_str(), "=" | "<>" | "<" | ">" | "<=" | ">=");
    if compares || is_arithmetic(&op) {
        let (l, r) = (e["lexpr"].clone(), e["rexpr"].clone());
        uncast_integer(&mut e["lexpr"], &r, types);
        uncast_integer(&mut e["rexpr"], &l, types);
        if is_float(&r, types) {
            uncast(&mut e["lexpr"], "float8");
        }
        if is_float(&l, types) {
            uncast(&mut e["rexpr"], "float8");
        }
        if compares || is_numeric(&e["rexpr"], types) {
            uncast(&mut e["lexpr"], "numeric");
        }
        if compares || is_numeric(&e["lexpr"], types) {
            uncast(&mut e["rexpr"], "numeric");
        }
    }
    // A path inside a `jsonb`, or a list of its keys.
    if matches!(op.as_str(), "#>" | "#>>" | "#-" | "?|" | "?&") {
        uncast(&mut e["rexpr"], "text[]");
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
            of_search(v);
            unqualify(v);
            flatten(v);
        }
        _ => {}
    }
}

/// The name of an object in a constant: `'public.s'::regclass` is `'s'`.
fn uncast_name(v: &mut Value, to: &str) {
    uncast(v, to);
    let text = &mut v["node"]["AConst"]["val"]["Sval"]["sval"];
    if let Some(bare) = text.as_str().and_then(|t| t.strip_prefix("public.").or(t.strip_prefix("pg_catalog."))).map(String::from) {
        *text = bare.into();
    }
}

/// `nextval('public.s'::regclass)` is `nextval('s')`.
fn of_sequence(v: &mut Value) {
    if function(v).is_some_and(|n| matches!(n, "nextval" | "currval" | "setval"))
        && let Some(s) = v["node"]["FuncCall"]["args"].get_mut(0)
    {
        uncast_name(s, "regclass");
    }
}

/// `to_tsvector('english', a)` comes back as `to_tsvector('english'::regconfig, a)`.
fn of_search(v: &mut Value) {
    let (at, to) = match function(v) {
        Some("to_tsvector" | "to_tsquery" | "plainto_tsquery" | "phraseto_tsquery" | "websearch_to_tsquery" | "ts_headline") => (0, "regconfig"),
        Some("setweight") => (1, "char"),
        _ => return,
    };
    // With one argument it is the text.
    if let Some(args) = v["node"]["FuncCall"]["args"].as_array_mut().filter(|a| a.len() > 1) {
        if to == "char" { uncast(&mut args[at], to) } else { uncast_name(&mut args[at], to) }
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
    // The name of a type.
    if let Some(names) = v.get_mut("names").and_then(Value::as_array_mut)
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

/// A view with its constants in one form, where they say their type: `interval '1 week'` is `'7 days'`, and
/// `1e3` is `'1000'::numeric`. `None` when there is nothing to change.
pub(super) fn with_constants(sql: &str, parsed: &ParseResult) -> Option<String> {
    /// Where a constant is, its text and the new one.
    fn visit(v: &Value, out: &mut Vec<(usize, String, String)>) {
        let at = |c: &Value| c["location"].as_u64().map(|l| l as usize);
        match v {
            Value::Array(a) => a.iter().for_each(|x| visit(x, out)),
            Value::Object(m) => {
                m.values().for_each(|x| visit(x, out));
                if let Some((arg, t)) = cast(v)
                    && let Some(c) = node(arg, "AConst")
                    && let Some(old) = c["val"]["Sval"]["sval"].as_str()
                    && let Some(new) = canonical(old, &t)
                {
                    out.extend(at(c).map(|l| (l, literal(old), literal(&new))));
                } else if let Some(c) = node(v, "AConst")
                    && let Some(old) = c["val"]["Fval"]["fval"].as_str().filter(|f| f.contains(['e', 'E']) || f.starts_with('.') || f.ends_with('.'))
                    && let Some(new) = super::constants::number(old)
                {
                    let new = if new.contains('.') { new } else { format!("'{new}'::numeric") };
                    out.extend(at(c).map(|l| (l, old.to_string(), new)));
                }
            }
            _ => {}
        }
    }
    let [stmt] = parsed.stmts.as_slice() else { return None };
    if !matches!(stmt.stmt.as_ref()?.node.as_ref()?, NodeEnum::ViewStmt(_) | NodeEnum::CreateTableAsStmt(_)) {
        return None;
    }
    let mut found = vec![];
    visit(&serde_json::to_value(parsed).ok()?, &mut found);
    found.sort();
    let mut out = sql.to_string();
    for (at, old, new) in found.into_iter().rev() {
        // One written in another way (`E'…'`, `$$…$$`) stays.
        if out.get(at..).is_some_and(|s| s.starts_with(&old)) {
            out.replace_range(at..at + old.len(), &new);
        }
    }
    (out != sql).then_some(out)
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

fn key(sql: &str, types: &Types, calls: &dyn Fn(&mut Value)) -> Option<String> {
    let mut v = serde_json::to_value(pg_query::parse(sql, 0).ok()?.protobuf.stmts).ok()?;
    own_columns(&mut v);
    simplify(&mut v, types);
    calls(&mut v);
    Some(text(v))
}

/// `fillfactor = 50` comes back as `fillfactor='50'`.
fn index_key(definition: &str, types: &Types, calls: &dyn Fn(&mut Value)) -> Option<String> {
    let mut stmts = pg_query::parse(definition, 0).ok()?.protobuf.stmts;
    let NodeEnum::IndexStmt(i) = stmts.first_mut()?.stmt.as_mut()?.node.as_mut()? else { return None };
    let options = super::text_table::options(&std::mem::take(&mut i.options))?;
    let mut v = serde_json::to_value(stmts).ok()?;
    own_columns(&mut v);
    simplify(&mut v, types);
    calls(&mut v);
    Some(format!("{} {options}", text(v)))
}

/// `text[][]` and `text[3]` are `text[]`: PostgreSQL does not keep the dimensions.
fn one_dimension(t: &str) -> String {
    match t.split_once('[') {
        Some((base, rest)) if !t.contains('"') && rest.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'[' | b']')) => format!("{base}[]"),
        _ => t.to_string(),
    }
}

/// `'t'` for a `boolean` comes back as `true`.
fn boolean(default: &str) -> Option<&'static str> {
    match default.to_lowercase().trim_matches('\'') {
        "t" | "true" | "y" | "yes" | "on" | "1" => Some("true"),
        "f" | "false" | "n" | "no" | "off" | "0" => Some("false"),
        _ => None,
    }
}

/// The table with the texts of its parts as they are compared.
pub(crate) fn table(t: &Table, domains: &Domains) -> Table {
    let mut out = t.clone();
    let calls = |v: &mut Value| calls::arguments(v, t, domains);
    for c in &mut out.columns {
        let named = std::mem::take(&mut c.data_type);
        // The default has the type a domain is made of.
        c.data_type = base_of(&named, domains).unwrap_or(&named).to_string();
        c.default = super::same::default_text(c);
        if c.data_type == "boolean"
            && let Some(b) = c.default.as_deref().filter(|d| d.starts_with('\'')).and_then(boolean)
        {
            c.default = Some(b.into());
        }
        c.data_type = one_dimension(named.strip_prefix("public.").unwrap_or(&named));
    }
    if out.columns.iter().any(|c| c.default.is_some() || c.generated.is_some()) {
        let types = types(t, domains);
        for e in out.columns.iter_mut().flat_map(|c| c.default.iter_mut().chain(c.generated.iter_mut().map(|g| &mut g.expr))) {
            if let Some(k) = key(&format!("SELECT {e}"), &types, &calls) {
                *e = k;
            }
        }
    }
    let checks = t.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Check { .. }));
    if !checks && t.indexes.is_empty() {
        return out;
    }
    let types = types(t, domains);
    for c in &mut out.constraints {
        if let ConstraintKind::Check { expr } = &mut c.kind
            && let Some(k) = key(&format!("SELECT {expr}"), &types, &calls)
        {
            *expr = k;
        }
    }
    for i in &mut out.indexes {
        i.definition = index_key(&i.definition, &types, &calls).unwrap_or_else(|| std::mem::take(&mut i.definition));
    }
    out
}

/// `numeric(5,2)` is `numeric` in the signature of a function: PostgreSQL does not keep the length.
fn without_length(t: &mut Value) {
    if t["typmods"].as_array().is_some_and(|m| !m.is_empty()) {
        t["typmods"] = json!([]);
    }
}

/// The type a function returns when only its `OUT` parameters say it.
fn returned(parameters: &[Value]) -> Option<Value> {
    let out = |p: &&Value| [FunctionParameterMode::FuncParamOut, FunctionParameterMode::FuncParamInout].iter().any(|m| p["node"]["FunctionParameter"]["mode"] == *m as i32);
    let types: Vec<&Value> = parameters.iter().filter(out).map(|p| &p["node"]["FunctionParameter"]["arg_type"]).collect();
    let mut t = (*types.first()?).clone();
    if types.len() > 1 {
        t["names"] = json!([{"node": {"String": {"sval": "record"}}}]);
        t["array_bounds"] = json!([]);
    }
    Some(t)
}

/// Whether the option of a function says what is true without it.
fn is_usual(option: &Value, compiled: bool) -> bool {
    let (name, arg) = (option["defname"].as_str().unwrap_or_default(), &option["arg"]["node"]);
    match name {
        "volatility" => arg["String"]["sval"] == "volatile",
        "parallel" => arg["String"]["sval"] == "unsafe",
        "strict" | "security" | "leakproof" => arg["Boolean"]["boolval"] == false,
        "cost" => arg["Integer"]["ival"] == 100 && !compiled,
        "rows" => arg["Integer"]["ival"] == 1000,
        _ => false,
    }
}

/// `SET work_mem = 1000` comes back as `SET work_mem TO '1000'`, and `timezone` as `"TimeZone"`.
fn setting(option: &mut Value) {
    let set = &mut option["arg"]["node"]["VariableSetStmt"];
    if let Some(name) = set["name"].as_str().map(str::to_lowercase) {
        set["name"] = name.into();
    }
    for v in set["args"].as_array_mut().into_iter().flatten() {
        let val = &mut v["node"]["AConst"]["val"];
        let number = val["Ival"]["ival"].as_i64().map(|n| n.to_string()).or(val["Fval"]["fval"].as_str().map(String::from));
        if let Some(n) = number {
            *val = json!({"Sval": {"sval": n}});
        }
    }
}

/// `public` is implied in the names of the relations.
fn in_public(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.contains_key("relname") && m.get("schemaname").is_some_and(|s| s == "") {
                m.insert("schemaname".into(), "public".into());
            }
            m.values_mut().for_each(in_public);
        }
        Value::Array(a) => a.iter_mut().for_each(in_public),
        _ => {}
    }
}

/// The key of a function, a domain or a rule; `None` for anything else.
pub(crate) fn object(sql: &str, domains: &Domains) -> Option<String> {
    let parsed = pg_query::parse(sql, 0).ok()?;
    let [stmt] = parsed.protobuf.stmts.as_slice() else { return None };
    let stmt = stmt.stmt.as_ref()?;
    let mut v = serde_json::to_value(stmt).ok()?;
    // The type of the `VALUE` of a domain.
    let mut value: Types = vec![];
    match stmt.node.as_ref()? {
        NodeEnum::CreateFunctionStmt(_) => {
            let f = &mut v["node"]["CreateFunctionStmt"];
            // `CREATE OR REPLACE` creates the same object as `CREATE` (the database prints the former).
            f["replace"] = false.into();
            calls::of_column(&mut f["return_type"], domains);
            f["parameters"].as_array_mut().into_iter().flatten().for_each(|p| calls::of_column(&mut p["node"]["FunctionParameter"]["arg_type"], domains));
            if f["return_type"].is_null() && f["is_procedure"] == false {
                f["return_type"] = f["parameters"].as_array().and_then(|p| returned(p)).unwrap_or_default();
            }
            without_length(&mut f["return_type"]);
            if let Some(options) = f["options"].as_array_mut() {
                let compiled = options.iter().any(|o| o["node"]["DefElem"]["arg"]["node"]["String"]["sval"].as_str().is_some_and(|l| matches!(l, "c" | "internal")));
                options.retain(|o| !is_usual(&o["node"]["DefElem"], compiled));
                options.iter_mut().map(|o| &mut o["node"]["DefElem"]).filter(|o| o["defname"] == "set").for_each(setting);
                options.sort_by_key(|o| o["node"]["DefElem"]["defname"].as_str().unwrap_or_default().to_string());
            }
            for p in f["parameters"].as_array_mut().into_iter().flatten() {
                let p = &mut p["node"]["FunctionParameter"];
                if p["mode"] == FunctionParameterMode::FuncParamDefault as i32 {
                    p["mode"] = (FunctionParameterMode::FuncParamIn as i32).into();
                }
                without_length(&mut p["arg_type"]);
                if let Some(t) = type_key(&p["arg_type"]) {
                    uncast(&mut p["defexpr"], &t);
                }
            }
        }
        NodeEnum::AlterDomainStmt(d) => {
            let names = super::pg::strings(&d.type_name);
            let name = names.last()?.clone();
            let q = if names.len() == 2 && names[0] != "public" { quote_qname(&QName::new(&names[0], &name)) } else { quote_ident(&name) };
            value.extend(column_key(&q, domains).map(|key| ("value".to_string(), key)));
            // `public` is implied.
            v["node"]["AlterDomainStmt"]["type_name"] = q.into();
            let check = &mut v["node"]["AlterDomainStmt"]["def"]["node"]["Constraint"];
            if check["conname"].as_str().is_some_and(str::is_empty) {
                check["conname"] = super::read::object_name(&name, "", "check").into();
            }
        }
        // The default of a column of a view: `ALTER TABLE` can say it too.
        NodeEnum::AlterTableStmt(a) if matches!(a.cmds.as_slice(), [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] if c.subtype == AlterTableType::AtColumnDefault as i32) => {
            let a = &mut v["node"]["AlterTableStmt"];
            a["objtype"] = (ObjectType::ObjectView as i32).into();
            a["relation"]["inh"] = true.into();
            if a["relation"]["schemaname"] == "" {
                a["relation"]["schemaname"] = "public".into();
            }
        }
        NodeEnum::CreateRangeStmt(_) => {
            if let Some(params) = v["node"]["CreateRangeStmt"]["params"].as_array_mut() {
                params.sort_by_key(|p| p["node"]["DefElem"]["defname"].as_str().unwrap_or_default().to_string());
            }
        }
        NodeEnum::RuleStmt(_) => {
            v["node"]["RuleStmt"]["replace"] = false.into();
            in_public(&mut v);
        }
        NodeEnum::CreateExtensionStmt(_) => v["node"]["CreateExtensionStmt"]["if_not_exists"] = false.into(),
        NodeEnum::CreateDomainStmt(_) => {
            let d = &mut v["node"]["CreateDomainStmt"];
            let mut base = d["type_name"].clone();
            base["typmods"] = Value::Null;
            // One made of another domain is cast to the type of that.
            let named = super::facts::facts(sql).domain_base.clone();
            if let Some(key) = named.and_then(|n| column_key(&n, domains)).or_else(|| type_key(&base)) {
                for c in d["constraints"].as_array_mut().into_iter().flatten().map(|c| &mut c["node"]["Constraint"]) {
                    if c["contype"] == pg_query::protobuf::ConstrType::ConstrDefault as i32 {
                        uncast(&mut c["raw_expr"], &key);
                    }
                }
                value.push(("value".to_string(), key));
            }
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
    simplify(&mut v, &value);
    Some(text(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(sql: &str) -> Option<String> {
        super::object(sql, &Domains::new())
    }

    fn check(expr: &str) -> String {
        let cols = [("a", "int4"), ("f", "float8"), ("t", "tsvector"), ("n", "numeric"), ("s", "text"), ("v", "varchar"), ("d", "date"), ("c", "bpchar")];
        key(&format!("SELECT {expr}"), &cols.map(|(c, t)| (c.to_string(), t.to_string())).to_vec(), &|_| ()).unwrap()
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
            ("a > 3000000000", "a > '3000000000'::bigint"),
            ("a = n", "(a)::numeric = n"),
            ("a / 2.0 > 1", "((a)::numeric / 2.0) > (1)::numeric"),
            ("a < f AND f * 2 > a", "((a)::double precision < f) AND ((f * (2)::double precision) > (a)::double precision)"),
            ("date_part('year', d) > 2000", "date_part('year'::text, d) > (2000)::double precision"),
            ("t @@ to_tsquery('public.en', s)", "t @@ to_tsquery('en'::regconfig, s)"),
            ("setweight(to_tsvector('english', s), 'A') = t", "setweight(to_tsvector('english'::regconfig, s), 'A'::\"char\") = t"),
            ("s #>> '{a,b}' = 'x'", "(s #>> '{a,b}'::text[]) = 'x'::text"),
            ("s = 'a'::public.e", "s = 'a'::e"),
            ("b'101' = b'1'", "'101'::\"bit\" = '1'::\"bit\""),
            ("v IN ('a', 'b')", "(v)::text = ANY ((ARRAY['a'::character varying, 'b'::character varying])::text[])"),
        ] {
            assert_eq!(check(project), check(db), "{project}");
        }
        assert_eq!(["text[][]", "integer[3]", "text[]", "text"].map(one_dimension), ["text[]", "integer[]", "text[]", "text"]);
    }

    #[test]
    fn the_words_of_a_signature_are_the_same() {
        for (project, db) in [
            ("f(OUT a int, OUT b text) LANGUAGE sql", "f(OUT a integer, OUT b text) RETURNS record LANGUAGE sql"),
            ("f(a int, INOUT b varchar(5)) LANGUAGE sql", "f(a integer, INOUT b character varying) RETURNS character varying LANGUAGE sql"),
            ("f(a numeric(5,2), b public.e) RETURNS varchar(3) LANGUAGE sql", "f(a numeric, b e) RETURNS character varying LANGUAGE sql"),
            ("f() RETURNS SETOF int LANGUAGE sql VOLATILE CALLED ON NULL INPUT SECURITY INVOKER NOT LEAKPROOF PARALLEL UNSAFE COST 100 ROWS 1000", "f() RETURNS SETOF integer LANGUAGE sql"),
            ("f() RETURNS int LANGUAGE sql SET statement_timeout = 5000 SET timezone = 'UTC' SET seq_page_cost = 1.5", "f() RETURNS integer LANGUAGE sql SET statement_timeout TO '5000' SET \"TimeZone\" TO 'UTC' SET seq_page_cost TO '1.5'"),
        ] {
            assert_eq!(object(&format!("CREATE FUNCTION {project} AS 'x'")), object(&format!("CREATE OR REPLACE FUNCTION {db} AS 'x'")), "{project}");
        }
        assert!(object("CREATE PROCEDURE p() LANGUAGE sql AS 'x'").is_some());
    }

    #[test]
    fn a_range_type_is_the_same_in_any_order() {
        let of = |sql: &str| object(&format!("CREATE TYPE public.r AS RANGE ({sql})")).unwrap();
        for (project, db) in [("subtype = int4", "SUBTYPE = integer"), ("subtype = float8", "SUBTYPE = double precision"), ("multirange_type_name = \"M\", subtype = numeric", "SUBTYPE = numeric, MULTIRANGE_TYPE_NAME = public.\"M\"")] {
            assert_eq!(of(project), of(db), "{project}");
        }
        assert_ne!(of("subtype = int4"), of("subtype = int8"));
        assert_ne!(of("subtype = int4"), of("subtype = int4, multirange_type_name = m"));
    }

    /// A domain is cast to the type it is made of, also through other domains.
    #[test]
    fn a_domain_reads_as_its_type() {
        let read = |sql: &str| crate::sql::assemble(vec![("t.sql".into(), crate::sql::parse_file(sql).unwrap().0)]).0;
        let types = "CREATE DOMAIN public.z AS int; CREATE DOMAIN other.a AS z; CREATE DOMAIN public.t AS varchar(9); CREATE DOMAIN public.d AS date; CREATE DOMAIN public.r AS r;";
        let domains = domains(&read(types));
        assert_eq!(domains.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>(), ["d date", "other.a integer", "r r", "t varchar(9)", "z integer"]);
        for (project, db) in [
            ("CREATE DOMAIN public.q AS other.a CHECK (VALUE < 9)", "CREATE DOMAIN public.q AS other.a CONSTRAINT q_check CHECK (((VALUE)::integer < 9))"),
            ("CREATE DOMAIN public.q AS t DEFAULT 'a' CHECK (lower(VALUE) = 'x')", "CREATE DOMAIN public.q AS public.t DEFAULT 'a'::character varying CONSTRAINT q_check CHECK ((lower((VALUE)::text) = 'x'::text))"),
        ] {
            assert_eq!(super::object(project, &domains), super::object(db, &domains), "{project}");
            assert_ne!(super::object(&project.replace("VALUE", "VALUE::numeric"), &domains), super::object(db, &domains), "{project}");
        }
        let key = |sql: &str| {
            let t = table(read(sql).tables.values().next().unwrap(), &domains);
            (t.columns, t.constraints, t.indexes)
        };
        assert_eq!(
            key("CREATE TABLE public.x (a z DEFAULT 5, b other.a, d d DEFAULT '2020-01-01', f bool DEFAULT 't', g bool DEFAULT 'no', CHECK (a + 1 > b)); CREATE INDEX i ON public.x (a) WHERE a > 3"),
            key("CREATE TABLE public.x (a public.z DEFAULT 5, b other.a, d public.d DEFAULT '2020-01-01'::date, f bool DEFAULT true, g bool DEFAULT false, CONSTRAINT x_check CHECK ((((a)::integer + 1) > (b)::integer))); CREATE INDEX i ON public.x (a) WHERE ((a)::integer > 3)")
        );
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
            // A whole number divided by another one, and by a decimal one.
            ("a / 2 > 1", "a::numeric / 2::numeric > 1"),
            ("a / 2 > 1", "a / 2::double precision > 1"),
            ("to_tsvector('english') = t", "to_tsvector('english'::regconfig) = t"),
            ("to_tsvector('english', s) = t", "to_tsvector('italian'::regconfig, s) = t"),
            ("s = 'a'::other.e", "s = 'a'::e"),
            ("(a, n) = (1, 2)", "(a = 1) OR (n = 2)"),
            ("nextval('other.s') > 0", "nextval('s'::regclass) > 0"),
        ] {
            assert_ne!(check(a), check(b), "{a}");
        }
        for (a, b) in [
            ("f(a int) RETURNS int LANGUAGE sql", "f(a int) RETURNS bigint LANGUAGE sql"),
            ("f(OUT a int, OUT b int) LANGUAGE sql", "f(OUT a int, OUT b int) RETURNS int LANGUAGE sql"),
            ("f() RETURNS int LANGUAGE sql STABLE", "f() RETURNS int LANGUAGE sql"),
            ("f() RETURNS int LANGUAGE sql SET work_mem = 1000", "f() RETURNS int LANGUAGE sql SET work_mem = 2000"),
            ("f() RETURNS int LANGUAGE c COST 100", "f() RETURNS int LANGUAGE c"),
        ] {
            assert_ne!(object(&format!("CREATE FUNCTION {a} AS 'x'")), object(&format!("CREATE FUNCTION {b} AS 'x'")), "{a}");
        }
        assert_ne!(object("CREATE DOMAIN d AS text CHECK (VALUE <> '')"), object("CREATE DOMAIN d AS text CONSTRAINT other CHECK (VALUE <> '')"));
        assert_ne!(object("CREATE DOMAIN d AS int CHECK (VALUE > 0) CHECK (VALUE < 9)"), object("CREATE DOMAIN d AS int CHECK (VALUE > 0) CHECK (VALUE < 8)"));
        assert_ne!(object("CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql STRICT AS 'SELECT 1'"), object("CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql STABLE AS 'SELECT 1'"));
        assert_ne!(object("CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql AS 'SELECT 1'"), object("CREATE FUNCTION f(OUT a int) RETURNS int LANGUAGE sql AS 'SELECT 1'"));
    }
}
