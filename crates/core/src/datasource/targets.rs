//! Local, per-user files under `.open-schema/` (ignored by Git): which datasource each Project
//! environment uses (`targets.yaml`) and the items ignored for one datasource (`ignore/<id>.yaml`).

use super::{valid_id, write_private};
use crate::project::{Config, Environment};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const TARGETS: &str = ".open-schema/targets.yaml";

/// Environment name → datasource id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Targets(pub BTreeMap<String, String>);

fn ensure_gitignore(root: &Path) -> Result<(), String> {
    let p = root.join(".open-schema/.gitignore");
    if !p.exists() {
        std::fs::create_dir_all(root.join(".open-schema")).map_err(|e| format!(".open-schema: {e}"))?;
        std::fs::write(&p, "*\n").map_err(|e| format!(".open-schema/.gitignore: {e}"))?;
    }
    Ok(())
}

impl Targets {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let map: BTreeMap<String, String> = serde_norway::from_str(text).map_err(|e| format!("{TARGETS}: {e}"))?;
        if let Some(id) = map.values().find(|id| !valid_id(id)) {
            return Err(crate::tr!("{TARGETS}: id di datasource non valido: {id:?}", "{TARGETS}: invalid datasource id: {id:?}"));
        }
        // One environment per datasource: otherwise which protection applies would be ambiguous.
        let mut seen = std::collections::BTreeSet::new();
        if let Some(id) = map.values().find(|id| !seen.insert(*id)) {
            return Err(crate::tr!("{TARGETS}: il datasource {id} è collegato a più ambienti", "{TARGETS}: the datasource {id} is connected to more than one environment"));
        }
        Ok(Self(map))
    }

    pub fn to_yaml(&self) -> String {
        serde_norway::to_string(&self.0).expect("targets are always serializable")
    }

    /// A missing file means no environment is linked.
    pub fn load(root: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(root.join(TARGETS)) {
            Ok(t) => Self::parse(&t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{TARGETS}: {e}")),
        }
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        ensure_gitignore(root)?;
        write_private(&root.join(TARGETS), &self.to_yaml())
    }

    /// The environment a datasource is linked to.
    pub fn env_of(&self, id: &str) -> Option<&str> {
        self.0.iter().find(|(_, v)| *v == id).map(|(k, _)| k.as_str())
    }

    /// Links (or unlinks) an environment; a datasource serves one environment at a time.
    pub fn set(&mut self, env: &str, id: Option<&str>) {
        match id {
            Some(id) => {
                self.0.retain(|_, v| v != id);
                self.0.insert(env.to_string(), id.to_string());
            }
            None => {
                self.0.remove(env);
            }
        }
    }
}

/// Whether Applica on this datasource needs the strong confirmation: its environment is protected,
/// or it is linked to no environment of the Project (SPEC §5.1).
pub fn protected(config: &Config, targets: &Targets, id: &str) -> bool {
    match targets.env_of(id) {
        Some(env) => config.environments().iter().find(|e| e.name == env).is_none_or(|e| e.protected),
        None => true,
    }
}

/// An environment as edited in the app, with the datasource linked on this machine.
#[derive(Clone, Debug, Deserialize)]
pub struct EnvEdit {
    pub name: String,
    pub color: Option<String>,
    pub protected: bool,
    pub datasource: Option<String>,
}

/// The environments of the Project and the links of this machine after an edit of the whole list.
/// Links of environments that the Project does not have stay, unless their datasource is given to one.
pub fn edit_environments(now: &[Environment], targets: &Targets, edits: Vec<EnvEdit>) -> Result<(Vec<Environment>, Targets), String> {
    if edits.is_empty() {
        return Err(crate::lang::pick("Il Progetto ha bisogno di almeno un ambiente", "The Project needs at least one environment").into());
    }
    let mut targets = targets.clone();
    now.iter().for_each(|e| targets.set(&e.name, None));
    let (mut envs, mut used): (Vec<Environment>, Vec<String>) = (vec![], vec![]);
    for e in edits {
        let name = e.name.trim().to_string();
        if name.is_empty() {
            return Err(crate::lang::pick("Ogni ambiente ha bisogno di un nome", "Every environment needs a name").into());
        }
        if envs.iter().any(|x| x.name == name) {
            return Err(crate::tr!("Ci sono due ambienti con il nome {name}", "Two environments are named {name}"));
        }
        if let Some(id) = &e.datasource {
            if !valid_id(id) {
                return Err(crate::tr!("Id di datasource non valido: {id:?}", "Invalid datasource id: {id:?}"));
            }
            if used.contains(id) {
                return Err(crate::tr!("Il datasource {id} è collegato a più ambienti", "The datasource {id} is connected to more than one environment"));
            }
            used.push(id.clone());
        }
        targets.set(&name, e.datasource.as_deref());
        envs.push(Environment { name, color: e.color, protected: e.protected });
    }
    Ok((envs, targets))
}

fn ignore_path(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err(crate::tr!("Id di datasource non valido: {id:?}", "Invalid datasource id: {id:?}"));
    }
    Ok(root.join(".open-schema/ignore").join(format!("{id}.yaml")))
}

/// Patterns ignored for one datasource only.
pub fn load_ignore(root: &Path, id: &str) -> Result<Vec<String>, String> {
    let p = ignore_path(root, id)?;
    match std::fs::read_to_string(&p) {
        Ok(t) => serde_norway::from_str(&t).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

pub fn add_ignore(root: &Path, id: &str, patterns: &[String]) -> Result<(), String> {
    let mut all = load_ignore(root, id)?;
    for p in patterns {
        if !all.contains(p) {
            all.push(p.clone());
        }
    }
    ensure_gitignore(root)?;
    write_private(&ignore_path(root, id)?, &serde_norway::to_string(&all).expect("strings serialize"))
}

/// Deletes the patterns ignored for a datasource, if any.
pub fn remove_ignore(root: &Path, id: &str) -> Result<(), String> {
    let p = ignore_path(root, id)?;
    match std::fs::remove_file(&p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", p.display())),
        _ => Ok(()),
    }
}

/// The ignored patterns follow a datasource whose id changes; those left behind under the new id are replaced.
pub fn rename_ignore(root: &Path, old: &str, new: &str) -> Result<(), String> {
    let (from, to) = (ignore_path(root, old)?, ignore_path(root, new)?);
    remove_ignore(root, new)?;
    match std::fs::rename(&from, &to) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", from.display())),
        _ => Ok(()),
    }
}
