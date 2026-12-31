//! What the compare works on: one item per table part (column, constraint, foreign key, index,
//! comment and owner, grants) or per object kept as text (SPEC §5.2, granularity).

use crate::model::QName;
use serde::{Deserialize, Serialize};

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Part {
    /// The whole table, when it exists on one side only.
    Table,
    Column { name: String },
    Constraint { name: String },
    ForeignKey { name: String },
    Index { name: String },
    /// Table comment, owner and native options.
    Props,
    Grants,
    /// What belongs to a table and is kept as text, one by one: a `policy`, a `rule`, `statistics`, or its
    /// `row-security`, which has no name. A view has rules too.
    TablePart { object: String, name: String },
    /// Statements kept as text, grouped by kind (`view`, `function`, `trigger`, `type`, …).
    Object { object: String },
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ItemKey {
    pub name: QName,
    pub part: Part,
}

impl ItemKey {
    pub fn new(name: QName, part: Part) -> Self {
        Self { name, part }
    }

    /// Stable id used by the UI and the CLI to select items, e.g. `column:store.order.status`.
    pub fn id(&self) -> String {
        let q = &self.name;
        match &self.part {
            Part::Table => format!("table:{q}"),
            Part::Column { name } => format!("column:{q}.{name}"),
            Part::Constraint { name } => format!("constraint:{q}:{name}"),
            Part::ForeignKey { name } => format!("fk:{q}:{name}"),
            Part::Index { name } => format!("index:{q}:{name}"),
            Part::Props => format!("props:{q}"),
            Part::Grants => format!("grants:{q}"),
            Part::TablePart { object, name } if name.is_empty() => format!("{object}:{q}"),
            Part::TablePart { object, name } => format!("{object}:{q}:{name}"),
            // A table kept as text (partitioned, inherited…) must not share the id of the modeled table of the same name.
            Part::Object { object } if object == "table" => format!("table-text:{}", object_name(q)),
            Part::Object { object } => format!("{object}:{}", object_name(q)),
        }
    }

    /// What `ignore` patterns are matched against (besides the object name), e.g. `store.order.status`.
    pub fn path(&self) -> String {
        let q = &self.name;
        match &self.part {
            Part::Column { name } => format!("{q}.{name}"),
            Part::Constraint { name } | Part::ForeignKey { name } | Part::Index { name } => format!("{q}:{name}"),
            Part::TablePart { object, name } => format!("{q}:{}", if name.is_empty() { object } else { name }),
            Part::Object { .. } => object_name(q),
            Part::Table | Part::Props | Part::Grants => q.to_string(),
        }
    }
}

/// Extensions are named `("", name)` and schemas `(name, name)`: show them by their plain name.
pub fn object_name(q: &QName) -> String {
    if q.schema.is_empty() || q.schema == q.name { q.name.clone() } else { q.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_paths() {
        let q = QName::new("store", "order");
        let k = |p| ItemKey::new(q.clone(), p);
        assert_eq!(k(Part::Table).id(), "table:store.order");
        assert_eq!(k(Part::Object { object: "table".into() }).id(), "table-text:store.order");
        assert_eq!(k(Part::Object { object: "view".into() }).id(), "view:store.order");
        assert_eq!(k(Part::Column { name: "status".into() }).id(), "column:store.order.status");
        assert_eq!(k(Part::Column { name: "status".into() }).path(), "store.order.status");
        assert_eq!(k(Part::Constraint { name: "order_pkey".into() }).id(), "constraint:store.order:order_pkey");
        assert_eq!(k(Part::ForeignKey { name: "f".into() }).id(), "fk:store.order:f");
        assert_eq!(k(Part::Index { name: "i".into() }).path(), "store.order:i");
        assert_eq!(k(Part::Props).id(), "props:store.order");
        assert_eq!(k(Part::Grants).path(), "store.order");
        assert_eq!(k(Part::Object { object: "view".into() }).id(), "view:store.order");
        assert_eq!(ItemKey::new(QName::new("", "pg_trgm"), Part::Object { object: "extension".into() }).id(), "extension:pg_trgm");
        assert_eq!(ItemKey::new(QName::new("store", "store"), Part::Object { object: "schema".into() }).path(), "store");
    }
}
