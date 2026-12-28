//! The key of a table kept as text. What the model has is compared as for the other tables, so the names
//! PostgreSQL gives and the words it uses do not count; the rest is added to the key as it is.

use super::alike::{self, simplify, text, types};
use super::language::Domains;
use super::read::{only_column, table_from, Item, Names, Stmt};
use super::same::{normalize_stmt, sequence, type_of};
use super::{pg, write};
use crate::model::*;
use pg_query::protobuf::{AlterTableType, ConstrType, Constraint as Constr, CreateSeqStmt, CreateStmt, DefElem, DefElemAction, RangeVar};
use pg_query::{DeparseOptions, Node, NodeEnum};
use serde_json::Value;

fn constr(n: &mut Node) -> Option<&mut Constr> {
    match &mut n.node {
        Some(NodeEnum::Constraint(c)) => Some(c),
        _ => None,
    }
}

fn is(c: &Constr, kinds: &[ConstrType]) -> bool {
    kinds.iter().any(|k| *k as i32 == c.contype)
}

/// `UNIQUE DEFERRABLE` after a column: the flags that follow a constraint are its own.
fn join_flags(constraints: &mut Vec<Node>) -> Option<()> {
    use ConstrType::*;
    let mut out: Vec<Node> = vec![];
    for mut n in std::mem::take(constraints) {
        let flag = constr(&mut n)?.contype;
        if !is(constr(&mut n)?, &[ConstrAttrDeferrable, ConstrAttrNotDeferrable, ConstrAttrDeferred, ConstrAttrImmediate, ConstrAttrEnforced, ConstrAttrNotEnforced]) {
            out.push(n);
            continue;
        }
        let c = constr(out.last_mut()?)?;
        match ConstrType::try_from(flag).ok()? {
            ConstrAttrDeferrable => c.deferrable = true,
            // `INITIALLY DEFERRED` is deferrable too.
            ConstrAttrDeferred => (c.deferrable, c.initdeferred) = (true, true),
            ConstrAttrNotEnforced => (c.is_enforced, c.skip_validation) = (false, true),
            _ => {}
        }
    }
    *constraints = out;
    Some(())
}

/// The value of an option: `50`, `'50'` and `auto` alike.
fn option_value(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => ["sval", "ival", "fval", "boolval"].iter().find_map(|k| m.get(*k)).map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_lowercase)).or_else(|| m.values().find_map(option_value)),
        Value::Array(a) => a.iter().find_map(option_value),
        _ => None,
    }
}

pub(super) fn options(nodes: &[Node]) -> Option<String> {
    let one = |n: &Node| match &n.node {
        Some(NodeEnum::DefElem(d)) => {
            let value = d.arg.as_ref().map_or(Some("true".into()), |a| option_value(&serde_json::to_value(a).ok()?))?;
            Some(format!("{}.{}={value}", d.defnamespace, d.defname))
        }
        _ => None,
    };
    let mut v = nodes.iter().map(one).collect::<Option<Vec<_>>>()?;
    v.sort();
    Some(v.join(", "))
}

fn json(v: impl serde::Serialize, types: &alike::Types) -> Option<String> {
    let mut v = serde_json::to_value(v).ok()?;
    simplify(&mut v, types);
    Some(text(v))
}

/// The sequence of an identity column, with every option written out.
fn identity_sequence(options: &[Node], data_type: &str) -> Option<String> {
    let as_type = DefElem { defname: "as".into(), arg: Some(Box::new(Node { node: Some(NodeEnum::TypeName(type_of(data_type)?)) })), defaction: DefElemAction::DefelemUnspec as i32, ..Default::default() };
    let named = |n: &&Node| !matches!(&n.node, Some(NodeEnum::DefElem(d)) if matches!(d.defname.as_str(), "sequence_name" | "as"));
    let create = CreateSeqStmt {
        sequence: Some(RangeVar { relname: "s".into(), inh: true, relpersistence: "p".into(), ..Default::default() }),
        options: options.iter().filter(named).cloned().chain([Node { node: Some(NodeEnum::DefElem(Box::new(as_type))) }]).collect(),
        ..Default::default()
    };
    let sql = NodeEnum::CreateSeqStmt(create).deparse(DeparseOptions::default()).ok()?;
    let mut s = sequence(&[&Opaque { kind: "sequence".into(), name: None, sql, annotations: vec![], source: None }], None)?;
    s.bounded = (false, false);
    Some(format!("{s:?}"))
}

/// Takes out of a constraint what the model does not have, and says it. The constraint has a name already.
fn constraint_extras(c: &mut Constr) -> Option<Option<String>> {
    use ConstrType::*;
    let plain = Constr { is_enforced: true, ..Default::default() };
    let mut out = vec![];
    if is(c, &[ConstrPrimary, ConstrUnique, ConstrExclusion]) {
        if c.without_overlaps {
            out.push("without overlaps".to_string());
        }
        if c.deferrable || c.initdeferred {
            out.push(format!("deferrable {}", c.initdeferred));
        }
        if !c.including.is_empty() {
            out.push(format!("include {:?}", pg::strings(&c.including)));
        }
        if !c.options.is_empty() {
            out.push(options(&c.options)?);
        }
        if !c.indexspace.is_empty() {
            out.push(format!("tablespace {}", c.indexspace));
        }
        (c.without_overlaps, c.deferrable, c.initdeferred, c.including, c.options, c.indexspace) = (false, false, false, vec![], vec![], String::new());
    } else if is(c, &[ConstrCheck]) {
        if c.is_no_inherit || c.skip_validation || !c.is_enforced {
            out.push(format!("no inherit {} not valid {} enforced {}", c.is_no_inherit, c.skip_validation, c.is_enforced));
        }
        (c.is_no_inherit, c.skip_validation, c.is_enforced) = (false, false, plain.is_enforced);
    } else if is(c, &[ConstrForeign]) {
        if !c.fk_del_set_cols.is_empty() || c.fk_with_period || c.pk_with_period || c.fk_matchtype == "p" || !c.is_enforced {
            out.push(format!("set {:?} period {} {} match {} enforced {}", pg::strings(&c.fk_del_set_cols), c.fk_with_period, c.pk_with_period, c.fk_matchtype, c.is_enforced));
        }
        if c.fk_matchtype == "p" {
            c.fk_matchtype = "s".into();
        }
        (c.fk_del_set_cols, c.fk_with_period, c.pk_with_period, c.is_enforced) = (vec![], false, false, plain.is_enforced);
    }
    Some((!out.is_empty()).then(|| format!("{}: {}", c.conname, out.join(", "))))
}

/// The name PostgreSQL gives to a constraint without one.
fn name(c: &mut Constr, table: &str, column: Option<&str>, names: &mut Names) {
    use ConstrType::*;
    let columns = |v: &[Node]| if v.is_empty() { column.unwrap_or_default().to_string() } else { pg::strings(v).join("_") };
    let included = pg::strings(&c.including);
    let with_included = |s: String| std::iter::once(s).chain(included.iter().cloned()).collect::<Vec<_>>().join("_");
    let (middle, label) = match ConstrType::try_from(c.contype) {
        Ok(ConstrPrimary) => (String::new(), "pkey"),
        Ok(ConstrUnique) => (with_included(columns(&c.keys)), "key"),
        Ok(ConstrForeign) => (columns(&c.fk_attrs), "fkey"),
        Ok(ConstrCheck) => (c.raw_expr.as_deref().and_then(only_column).unwrap_or_default(), "check"),
        Ok(ConstrExclusion) => {
            // Each exclusion is a list: the element, and its operator.
            let element = |n: &Node| match &n.node {
                Some(NodeEnum::List(l)) => match l.items.first().and_then(|e| e.node.as_ref()) {
                    Some(NodeEnum::IndexElem(e)) if !e.name.is_empty() => Some(e.name.clone()),
                    _ => Some("expr".to_string()),
                },
                _ => None,
            };
            (with_included(c.exclusions.iter().filter_map(element).collect::<Vec<_>>().join("_")), "excl")
        }
        _ => return,
    };
    c.conname = names.pick(&c.conname, (table, &middle, label));
}

/// What the model does not have, taken out of the table.
fn table_extras(c: &mut CreateStmt) -> Option<(Vec<String>, Vec<Constr>)> {
    let none = vec![];
    let rel = c.relation.as_mut()?;
    let table = rel.relname.clone();
    let mut out = vec![format!("persistence {} {}", rel.relpersistence, c.oncommit)];
    rel.relpersistence = "p".into();
    let parents = std::mem::take(&mut c.inh_relations);
    out.extend(parents.iter().filter_map(|p| if let Some(NodeEnum::RangeVar(r)) = &p.node { Some(format!("parent {}", pg::qname(r))) } else { None }));
    if let Some(b) = c.partbound.take() {
        out.push(json(b, &none)?);
    }
    if let Some(p) = c.partspec.take() {
        out.push(json(p, &none)?);
    }
    if let Some(t) = c.of_typename.take() {
        out.push(format!("of {}", pg::deparse_type(&t).ok()?));
    }
    if !c.options.is_empty() {
        out.push(options(&std::mem::take(&mut c.options))?);
    }
    out.extend([("tablespace", std::mem::take(&mut c.tablespacename)), ("access method", std::mem::take(&mut c.access_method))].into_iter().filter(|(_, v)| !v.is_empty() && v != "heap").map(|(k, v)| format!("{k} {v}")));

    let (mut names, mut exclusions, mut not_null) = (Names::default(), vec![], vec![]);
    let mut elements = vec![];
    for mut n in std::mem::take(&mut c.table_elts) {
        match n.node.as_mut()? {
            NodeEnum::ColumnDef(d) => {
                join_flags(&mut d.constraints)?;
                // A column of the type of the table, or of its parent: only its options are there.
                if d.type_name.is_none() {
                    d.type_name = type_of("text");
                    out.push(format!("{} without a type", d.colname));
                }
                let data_type = pg::deparse_type(d.type_name.as_ref()?).ok()?;
                let storage = std::mem::take(&mut d.storage_name).to_lowercase();
                // The default of these types.
                let usual = storage == "extended" && matches!(data_type.split('(').next()?, "text" | "varchar" | "char" | "bytea" | "json" | "jsonb");
                if !storage.is_empty() && storage != "default" && !usual {
                    out.push(format!("{} storage {storage}", d.colname));
                }
                let compression = std::mem::take(&mut d.compression);
                if !compression.is_empty() && compression != "default" {
                    out.push(format!("{} compression {compression}", d.colname));
                }
                let mut kept = vec![];
                for mut k in std::mem::take(&mut d.constraints) {
                    let c = constr(&mut k)?;
                    if is(c, &[ConstrType::ConstrIdentity]) {
                        out.push(format!("{} {}", d.colname, identity_sequence(&std::mem::take(&mut c.options), &data_type)?));
                    }
                    name(c, &table, Some(&d.colname), &mut names);
                    out.extend(constraint_extras(c)?);
                    kept.push(k);
                }
                d.constraints = kept;
                elements.push(n);
            }
            NodeEnum::Constraint(c) => {
                name(c, &table, None, &mut names);
                out.extend(constraint_extras(c)?);
                if is(c, &[ConstrType::ConstrExclusion]) {
                    exclusions.push(*c.clone());
                } else if is(c, &[ConstrType::ConstrNotnull]) && !c.is_no_inherit {
                    not_null.extend(pg::strings(&c.keys));
                } else {
                    elements.push(n);
                }
            }
            _ => return None,
        }
    }
    for n in &mut elements {
        if let Some(NodeEnum::ColumnDef(d)) = &mut n.node {
            d.is_not_null |= not_null.contains(&d.colname);
        }
    }
    c.table_elts = elements;
    Some((out, exclusions))
}

/// The columns of the primary key of a table kept as text.
pub(super) fn primary_key(stmts: &[&Opaque]) -> Vec<String> {
    let of = |c: &Constr, column: Option<&str>| is(c, &[ConstrType::ConstrPrimary]).then(|| column.map_or_else(|| pg::strings(&c.keys), |c| vec![c.to_string()]));
    let nodes = |v: &[Node], column: Option<&str>| v.iter().find_map(|n| if let Some(NodeEnum::Constraint(c)) = &n.node { of(c, column) } else { None });
    let one = |o: &&Opaque| match pg_query::parse(&o.sql, 0).ok()?.protobuf.stmts.first()?.stmt.as_ref()?.node.as_ref()? {
        NodeEnum::CreateStmt(c) => nodes(&c.table_elts, None).or_else(|| c.table_elts.iter().find_map(|n| if let Some(NodeEnum::ColumnDef(d)) = &n.node { nodes(&d.constraints, Some(&d.colname)) } else { None })),
        NodeEnum::AlterTableStmt(a) => a.cmds.iter().find_map(|n| if let Some(NodeEnum::AlterTableCmd(c)) = &n.node { nodes(std::slice::from_ref(c.def.as_deref()?), None) } else { None }),
        _ => None,
    };
    stmts.iter().find_map(one).unwrap_or_default()
}

/// `primary_key`: the columns a foreign key without columns refers to. `None` when the statements are not
/// those of one table, or have something that cannot be told apart.
pub(super) fn key(stmts: &[&Opaque], primary_key: &dyn Fn(&QName) -> Vec<String>, domains: &Domains) -> Option<String> {
    let (mut create, mut added, mut rest) = (None, vec![], vec![]);
    for o in stmts {
        let mut parsed = pg_query::parse(&o.sql, 0).ok()?.protobuf.stmts;
        let node = parsed.pop().filter(|_| parsed.is_empty())?.stmt?.node?;
        match node {
            NodeEnum::CreateStmt(_) if create.is_some() => return None,
            NodeEnum::CreateStmt(c) => create = Some(c),
            NodeEnum::AlterTableStmt(a) => match a.cmds.as_slice() {
                [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] if c.subtype == AlterTableType::AtAddConstraint as i32 && c.def.is_some() => added.push(*c.def.clone()?),
                _ => rest.push(*o),
            },
            _ => rest.push(*o),
        }
    }
    let mut create = create?;
    create.table_elts.extend(added);
    let (mut extras, exclusions) = table_extras(&mut create)?;
    let table = table_from(&create, &[]).ok()?.0;
    let q = table.name.clone();

    let mut statements = vec![Stmt { item: Item::Table(table), sql: String::new(), annotations: vec![], line: 1 }];
    for o in rest {
        statements.extend(super::parse_file(&o.sql).ok()?.0);
    }
    let (mut schema, _) = super::assemble(vec![(String::new(), statements)]);
    let mut t = schema.tables.remove(&q)?;
    let own: Vec<String> = t.constraints.iter().filter_map(|c| if let ConstraintKind::PrimaryKey { columns } = &c.kind { Some(columns.clone()) } else { None }).flatten().collect();
    for c in &mut t.columns {
        if let Some(x) = super::serial::expanded(&q, c) {
            *c = x;
        }
        c.not_null |= c.identity.is_some() || own.contains(&c.name);
    }
    for f in t.foreign_keys.iter_mut().filter(|f| f.ref_columns.is_empty()) {
        f.ref_columns = if f.ref_table == q { own.clone() } else { primary_key(&f.ref_table) };
    }
    let types = types(&t, domains);
    for e in exclusions {
        extras.push(json(e, &types)?);
    }
    extras.extend(schema.opaque.iter().map(|o| normalize_stmt(&o.sql)));

    let t = alike::table(&t, domains);
    let comment = |c: &Column| c.comment.as_ref().map(|x| format!(" -- {x:?}")).unwrap_or_default();
    let mut lines = vec![format!("{q} {:?} {:?}", t.owner, t.comment)];
    lines.extend(t.columns.iter().map(|c| write::column_line(c) + &comment(c)));
    let mut parts: Vec<String> = t.constraints.iter().map(write::constraint_line).chain(t.foreign_keys.iter().map(|f| write::fk_statement(&q, f))).chain(t.indexes.iter().map(|i| i.definition.clone())).chain(extras).collect();
    parts.sort();
    lines.extend(parts);
    Some(lines.join("\n"))
}
