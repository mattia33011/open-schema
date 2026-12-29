//! Diagram YAML (SPEC §2.4). Read with serde; written by hand in a fixed flow style so files are
//! stable and diff-friendly.

use serde::{Deserialize, Deserializer, Serialize};

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    #[default]
    Columns,
    Keys,
    Names,
}

/// `#rrggbb`, lowercase. Accepts `rrggbb` and bare numbers (YAML reads `123456` as an integer).
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Color(pub String);

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = match serde_norway::Value::deserialize(d)? {
            serde_norway::Value::String(s) => s,
            serde_norway::Value::Number(n) => format!("{n:0>6}"),
            other => return Err(serde::de::Error::custom(crate::tr!("colore non valido: {other:?}", "invalid color: {other:?}"))),
        };
        let hex = raw.trim_start_matches('#').to_ascii_lowercase();
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            Ok(Color(format!("#{hex}")))
        } else {
            Err(serde::de::Error::custom(crate::tr!("colore non valido: {raw}", "invalid color: {raw}")))
        }
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entity {
    #[serde(rename = "ref")]
    pub table: String,
    pub x: i32,
    pub y: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
    /// Mark of a change made outside the UI (SPEC §7.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<crate::review::AiMark>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default)]
    pub tables: Vec<String>,
    /// Mark of a change made outside the UI (SPEC §7.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<crate::review::AiMark>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    pub x: i32,
    pub y: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<String>,
    /// Mark of a change made outside the UI (SPEC §7.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<crate::review::AiMark>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagram {
    #[serde(rename = "diagram")]
    pub name: String,
    #[serde(default)]
    pub show: Show,
    #[serde(default)]
    pub entities: Vec<Entity>,
    #[serde(default)]
    pub areas: Vec<Area>,
    #[serde(default)]
    pub notes: Vec<Note>,
    /// Mark of a change made outside the UI (SPEC §7.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<crate::review::AiMark>,
    /// Keys this version does not know, kept as written (from newer versions or hand edits).
    #[serde(flatten)]
    #[cfg_attr(feature = "ts", ts(skip))]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub other: std::collections::BTreeMap<String, serde_norway::Value>,
}

impl Diagram {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), show: Show::Columns, entities: vec![], areas: vec![], notes: vec![], ai: None, other: Default::default() }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let d: Self = serde_norway::from_str(super::without_mark(text)).map_err(|e| e.to_string())?;
        // Unknown keys are written back as read: a value the writer cannot express makes the file
        // invalid (left untouched) instead of failing at save time.
        serde_norway::to_string(&d.other).map_err(|e| crate::tr!("chiavi sconosciute non riscrivibili: {e}", "unknown keys that cannot be written back: {e}"))?;
        Ok(d)
    }

    /// Stable order: entities by ref, areas by name, notes by (y, x).
    pub fn sort(&mut self) {
        self.entities.sort_by(|a, b| a.table.cmp(&b.table));
        self.areas.sort_by(|a, b| a.name.cmp(&b.name));
        for a in &mut self.areas {
            a.tables.sort();
        }
        self.notes.sort_by(|a, b| (a.y, a.x, &a.text).cmp(&(b.y, b.x, &b.text)));
    }

    pub fn to_yaml(&self) -> String {
        let mut d = self.clone();
        d.sort();
        let show = match d.show {
            Show::Columns => "columns",
            Show::Keys => "keys",
            Show::Names => "names",
        };
        let mut out = format!("diagram: {}\nshow: {show}\n", s(&d.name));
        if let Some(m) = &d.ai {
            out.push_str(&format!("ai: {}\n", mark(m)));
        }
        let section = |out: &mut String, name: &str, items: Vec<String>| {
            if items.is_empty() {
                out.push_str(&format!("{name}: []\n"));
            } else {
                out.push_str(&format!("{name}:\n"));
                for i in items {
                    out.push_str(&format!("  - {{ {i} }}\n"));
                }
            }
        };
        section(
            &mut out,
            "entities",
            d.entities
                .iter()
                .map(|e| {
                    let mut f = vec![format!("ref: {}", s(&e.table)), format!("x: {}", e.x), format!("y: {}", e.y)];
                    if let Some(c) = &e.color {
                        f.push(format!("color: {}", q(&c.0)));
                    }
                    if let Some(cols) = &e.columns {
                        f.push(format!("columns: [{}]", cols.iter().map(|c| s(c)).collect::<Vec<_>>().join(", ")));
                    }
                    f.extend(e.ai.as_ref().map(|m| format!("ai: {}", mark(m))));
                    f.join(", ")
                })
                .collect(),
        );
        section(
            &mut out,
            "areas",
            d.areas
                .iter()
                .map(|a| {
                    let mut f = vec![format!("name: {}", s(&a.name))];
                    if let Some(c) = &a.color {
                        f.push(format!("color: {}", q(&c.0)));
                    }
                    f.push(format!("tables: [{}]", a.tables.iter().map(|t| s(t)).collect::<Vec<_>>().join(", ")));
                    f.extend(a.ai.as_ref().map(|m| format!("ai: {}", mark(m))));
                    f.join(", ")
                })
                .collect(),
        );
        section(
            &mut out,
            "notes",
            d.notes
                .iter()
                .map(|n| {
                    let mut f = vec![format!("text: {}", s(&n.text)), format!("x: {}", n.x), format!("y: {}", n.y)];
                    if let Some(c) = &n.color {
                        f.push(format!("color: {}", q(&c.0)));
                    }
                    if let Some(a) = &n.attach {
                        f.push(format!("attach: {}", s(a)));
                    }
                    f.extend(n.ai.as_ref().map(|m| format!("ai: {}", mark(m))));
                    f.join(", ")
                })
                .collect(),
        );
        if !d.other.is_empty() {
            out.push_str(&serde_norway::to_string(&d.other).expect("YAML values serialize"));
        }
        out
    }
}

fn mark(m: &crate::review::AiMark) -> String {
    format!("{{ from: {}, at: {} }}", q(&m.from), q(&m.at))
}

/// Double-quoted YAML scalar (JSON escaping is valid YAML).
fn q(v: &str) -> String {
    serde_json_like_escape(v)
}

/// Plain scalar when unambiguous inside a flow mapping, quoted otherwise.
fn s(v: &str) -> String {
    let plain = !v.is_empty()
        && v.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | ' '))
        && !v.starts_with([' ', '-'])
        && !v.ends_with(' ')
        && v.parse::<f64>().is_err()
        && !matches!(v.to_ascii_lowercase().as_str(), "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "~" | "y" | "n");
    if plain { v.to_string() } else { q(v) }
}

fn serde_json_like_escape(v: &str) -> String {
    let mut out = String::from("\"");
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            // Line breaks to YAML (read back as a space) or not allowed in it as they are.
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}') => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"diagram: Vendite
show: columns
entities:
  - { ref: public.address, x: 3040, y: 57, color: "#beb7a4" }
  - { ref: store.product, x: 120, y: 400, columns: [product_id, name] }
areas:
  - { name: Anagrafiche, color: "#4fc48d", tables: [public.address] }
notes:
  - { text: Da rivedere, x: 494, y: 152 }
  - { text: "Chiave: naturale?", x: 3100, y: 20, attach: public.address }
"##;

    #[test]
    fn reads_and_rewrites_stably() {
        let d = Diagram::parse(SAMPLE).unwrap();
        assert_eq!(d.entities[0].color, Some(Color("#beb7a4".into())));
        let out = d.to_yaml();
        assert_eq!(Diagram::parse(&out).unwrap().to_yaml(), out);
        // notes are sorted by (y, x)
        assert!(out.find("Chiave").unwrap() < out.find("Da rivedere").unwrap());
        assert!(out.contains("color: \"#beb7a4\""));
    }

    #[test]
    fn colors_accept_bare_hex_and_numbers() {
        let d = Diagram::parse("diagram: x\nentities:\n  - { ref: a.b, x: 0, y: 0, color: 123456 }\n  - { ref: a.c, x: 0, y: 0, color: BEB7A4 }\n").unwrap();
        assert_eq!(d.entities[0].color, Some(Color("#123456".into())));
        assert_eq!(d.entities[1].color, Some(Color("#beb7a4".into())));
        assert!(Diagram::parse("diagram: x\nentities:\n  - { ref: a.b, x: 0, y: 0, color: nope }\n").is_err());
    }

    #[test]
    fn awkward_strings_are_quoted() {
        let mut d = Diagram::new("yes");
        d.notes.push(Note { ai: None, text: "a: b, {c} # d\n\"e\"".into(), x: 1, y: 2, color: None, attach: None });
        d.entities.push(Entity { ai: None, table: "public.007".into(), x: -5, y: 3, color: None, columns: Some(vec!["true".into(), "Ünïcode ok".into()]) });
        let back = Diagram::parse(&d.to_yaml()).unwrap();
        assert_eq!(back, d);
    }
}
