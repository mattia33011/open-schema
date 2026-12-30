//! `open-schema.yaml` (SPEC §2.5).

use crate::dialect::Dialect;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub name: String,
    /// The native dialect. A Project without the key has the default one.
    #[serde(default)]
    pub dialect: Dialect,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<Environment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manage_grants: bool,
    /// Sections this version does not interpret (`lint`, `flyway`, `types`, …), kept as written.
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_norway::Value>,
}

impl Config {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), dialect: Dialect::default(), environments: vec![], ignore: vec![], manage_grants: false, other: BTreeMap::new() }
    }

    /// Project environments, or the default `dev`, `test`, `prod` (only `prod` protected).
    pub fn environments(&self) -> Vec<Environment> {
        if !self.environments.is_empty() {
            return self.environments.clone();
        }
        let env = |name: &str, color: &str, protected| Environment { name: name.into(), color: Some(color.into()), protected };
        vec![env("dev", "#4fc48d", false), env("test", "#8b9bff", false), env("prod", "#f2656f", true)]
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = serde_norway::from_str(super::without_mark(text)).map_err(|e| e.to_string())?;
        // The old list was never used: ignored, and gone the next time the file is rewritten.
        config.other.remove("dialects");
        Ok(config)
    }

    /// `text` with the environments of this configuration: the rest of the file, comments included,
    /// stays as it is. When that cannot be done, the whole configuration written again.
    pub(super) fn environments_in(&self, text: &str) -> String {
        #[derive(Serialize)]
        struct Part<'a> {
            environments: &'a [Environment],
        }
        let block = serde_norway::to_string(&Part { environments: &self.environments }).expect("environments are always serializable");
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let (before, after) = match lines.iter().position(|l| l.starts_with("environments:")) {
            Some(i) => {
                let rest = &lines[i + 1..];
                let mut n = rest.iter().take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t', '-', '#'])).count();
                // Comments and empty lines at the end belong to what follows.
                while n > 0 && (rest[n - 1].trim().is_empty() || rest[n - 1].starts_with('#')) {
                    n -= 1;
                }
                (lines[..i].concat(), rest[n..].concat())
            }
            None => (text.to_string(), String::new()),
        };
        let end = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
        let new = format!("{before}{end}{block}{after}");
        if Self::parse(&new).is_ok_and(|c| c == *self) { new } else { self.to_yaml() }
    }

    pub fn to_yaml(&self) -> String {
        serde_norway::to_string(self).expect("config is always serializable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_config_gets_defaults() {
        let c = Config::parse("name: shop\n").unwrap();
        assert_eq!(c.dialect, Dialect::Postgres);
        let envs = c.environments();
        assert_eq!(envs.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["dev", "test", "prod"]);
        assert!(envs[2].protected && !envs[0].protected);
    }

    #[test]
    fn unknown_sections_survive_a_rewrite() {
        let src = "name: shop\nlint:\n  no-comment: off\nenvironments:\n- {name: produzione, protected: true}\n";
        let c = Config::parse(src).unwrap();
        let again = Config::parse(&c.to_yaml()).unwrap();
        assert_eq!(again, c);
        assert!(again.other.contains_key("lint"));
        assert_eq!(again.environments()[0].name, "produzione");
    }

    #[test]
    fn the_old_list_is_ignored_and_dropped_on_rewrite() {
        for old in ["name: shop\ndialects: [postgres]\n", "name: shop\ndialects: [mysql]\n"] {
            let c = Config::parse(old).unwrap();
            assert_eq!(c, Config::new("shop"));
            assert_eq!(c.to_yaml(), "name: shop\ndialect: postgres\n");
        }
    }

    #[test]
    fn types_are_kept_as_written() {
        let c = Config::parse("name: shop\ntypes:\n  money: {mysql: decimal}\n  odd: 1\n").unwrap();
        assert_eq!(Config::parse(&c.to_yaml()).unwrap().other["types"], c.other["types"]);
        assert!(c.other.contains_key("types"));
    }

    #[test]
    fn only_the_environments_change_in_the_file() {
        let env = |name: &str| Environment { name: name.into(), color: None, protected: false };
        let change = |text: &str| {
            let c = Config { environments: vec![env("dev"), env("demo")], ..Config::parse(text).unwrap() };
            let new = c.environments_in(text);
            assert_eq!(Config::parse(&new).unwrap(), c, "{new}");
            new
        };
        let ours = "environments:\n- name: dev\n- name: demo\n";
        let (top, end) = ("# ours\nname: shop # the shop\n", "\n# Rules\nlint: {no-comment: off}\n");
        for block in ["environments:\n- {name: a}\n", "environments:\n  # first\n  - name: a\n\n  - name: b\n    protected: true\n", "environments: [{name: a}]\n"] {
            assert_eq!(change(&format!("{top}{block}{end}")), format!("{top}{ours}{end}"));
        }
        assert_eq!(change("name: shop"), format!("name: shop\n{ours}"));
        // A file that cannot be changed in place is written again.
        assert_eq!(change("{name: shop}"), format!("name: shop\ndialect: postgres\n{ours}"));
    }

    #[test]
    fn missing_name_is_an_error() {
        assert!(Config::parse("dialects: [postgres]\n").is_err());
    }
}
