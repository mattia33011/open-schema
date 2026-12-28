//! `serial`: a short form that only the creation of a column understands. The database keeps an integer
//! column, a sequence it owns and a default that reads it.

use super::pg::{literal, quote_ident, quote_qname};
use super::read::object_name;
use super::same::{expression, sequence};
use crate::model::*;
use pg_query::NodeEnum;

const TYPES: [(&str, &[&str]); 3] = [("smallint", &["smallserial", "serial2"]), ("integer", &["serial", "serial4"]), ("bigint", &["bigserial", "serial8"])];

/// The integer type under a `serial` one.
pub(super) fn base(data_type: &str) -> Option<&'static str> {
    TYPES.iter().find(|(_, names)| names.contains(&data_type.to_lowercase().as_str())).map(|(b, _)| *b)
}

/// The sequence PostgreSQL creates for the column.
pub(super) fn sequence_name(table: &QName, column: &str) -> QName {
    QName::new(&table.schema, object_name(&table.name, column, "seq"))
}

pub(super) fn default_of(sequence: &QName) -> String {
    format!("nextval({}::regclass)", literal(&quote_qname(sequence)))
}

/// The column as the database keeps it.
pub(super) fn expanded(table: &QName, c: &Column) -> Option<Column> {
    let data_type = base(&c.data_type)?.to_string();
    Some(Column { data_type, not_null: true, default: Some(default_of(&sequence_name(table, &c.name))), ..c.clone() })
}

/// The sequence a default reads.
fn read_by(default: &str) -> Option<QName> {
    let NodeEnum::FuncCall(f) = expression(default)? else { return None };
    let (true, [arg]) = (super::pg::strings(&f.funcname).last().is_some_and(|n| n == "nextval"), f.args.as_slice()) else { return None };
    let value = match arg.node.as_ref()? {
        NodeEnum::TypeCast(t) => t.arg.as_ref()?.node.as_ref()?,
        n => n,
    };
    let NodeEnum::AConst(c) = value else { return None };
    let Some(pg_query::protobuf::a_const::Val::Sval(name)) = &c.val else { return None };
    let NodeEnum::AlterSeqStmt(s) = pg_query::parse(&format!("ALTER SEQUENCE {} CACHE 1", name.sval), 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node? else { return None };
    s.sequence.as_ref().map(super::pg::qname)
}

/// The column of the database written as `serial`, with its sequence. `owner` gives the column that owns a sequence.
pub(super) fn shortened(table: &QName, c: &Column, owner: &dyn Fn(&QName) -> Option<String>) -> Option<(Column, QName)> {
    let (_, names) = TYPES.iter().find(|(b, _)| *b == c.data_type)?;
    let q = read_by(c.default.as_deref().filter(|d| c.not_null && d.contains("nextval"))?)?;
    let own = format!("{}.{}", quote_qname(table), quote_ident(&c.name));
    (owner(&q)? == own).then(|| (Column { data_type: names[0].into(), default: None, ..c.clone() }, q))
}

/// Whether a sequence is as `serial` makes it.
pub(super) fn is_usual(o: &Opaque, column_type: &str) -> bool {
    let read = |sql: String| {
        let mut s = sequence(&[&Opaque { sql, ..o.clone() }], None)?;
        (s.owned_by, s.states_owner, s.bounded) = (None, false, (false, false));
        Some(format!("{s:?}"))
    };
    let usual = base(column_type).and_then(|b| read(format!("CREATE SEQUENCE s AS {b}")));
    usual.is_some() && read(o.sql.clone()) == usual
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_names_its_sequence() {
        for (d, want) in [
            ("nextval('s.a_id_seq'::regclass)", Some(QName::new("s", "a_id_seq"))),
            ("nextval('\"S x\".\"A\"'::regclass)", Some(QName::new("S x", "A"))),
            ("nextval('a')", Some(QName::new("public", "a"))),
            ("nextval('a'::regclass) + 1", None),
            ("currval('a')", None),
            ("nextval('a b c')", None),
            ("1", None),
        ] {
            assert_eq!(read_by(d), want, "{d}");
        }
        assert_eq!(["serial", "SERIAL8", "smallserial", "integer"].map(base), [Some("integer"), Some("bigint"), Some("smallint"), None]);
    }
}
