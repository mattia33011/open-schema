//! Personal datasources (`datasources.yaml` in the OS config folder) and their link to the Project's
//! environments (SPEC §5.1). No network here: connecting is for the drivers.
//! Passwords are never stored in these files (keyring, `~/.pgpass` or `OPEN_SCHEMA_PASSWORD_<ID>`).

use crate::dialect::{Dialect, Source};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Not;

fn default_port() -> u16 {
    5432
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

/// `ssh -L` through the system `ssh` (user keys, agent and `~/.ssh/config`); the host key must be known.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshTunnel {
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Datasource {
    /// Used in file paths (`.open-schema/baseline/<id>/`): `[a-z0-9][a-z0-9_-]{0,62}`.
    pub id: String,
    /// Display name; empty = the id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub dialect: Dialect,
    /// The file, absolute or from `~/`, for the databases that are one: then host, port and the other
    /// fields of a server have their defaults, and are not written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub ssl: SslMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssl_root_cert: Option<String>,
    /// The password is saved in the OS keyring (set by the app). Never consulted otherwise.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub keyring: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshTunnel>,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub ai_access: bool,
    /// Logical role in the Schema SQL → real role in this database.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub role_map: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub ignore_owner: bool,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub ignore_grants: bool,
    /// Globs on `schema.name`, or on the name alone where there are no schemas; empty = everything. `exclude` wins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Runtime only, never saved: the schemas this compare is limited to (the user picks them in Sync); empty = all.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub scope: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Datasources {
    #[serde(default)]
    pub datasources: Vec<Datasource>,
}

pub mod pgpass;
pub mod targets;

pub use targets::{add_ignore, edit_environments, load_ignore, protected, remove_ignore, rename_ignore, EnvEdit, Targets};

use crate::model::QName;
use std::path::{Path, PathBuf};

/// Datasource ids name folders (`.open-schema/baseline/<id>/`): no separators, dots or uppercase.
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty() && b.len() <= 63 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn plain(what: &str, id: &str, v: &str, option_like: bool) -> Result<(), String> {
    if v.trim().is_empty() {
        return Err(crate::tr!("Datasource {id}: {what} mancante", "Datasource {id}: {what} is missing"));
    }
    if v.chars().any(char::is_control) || (option_like && (v.starts_with('-') || v.chars().any(char::is_whitespace))) {
        return Err(crate::tr!("Datasource {id}: {what} non valido: {v:?}", "Datasource {id}: invalid {what}: {v:?}"));
    }
    Ok(())
}

/// What only a server has: connection and roles.
const SERVER_FIELDS: [&str; 11] = ["host", "port", "database", "user", "ssl", "ssl_root_cert", "keyring", "ssh", "role_map", "ignore_owner", "ignore_grants"];

fn not_of(id: &str, dialect: Dialect, field: &str) -> String {
    crate::tr!("Datasource {id}: {field} non è un campo dei database {}", "Datasource {id}: {field} is not a field of {} databases", dialect.label())
}

impl Datasource {
    /// Display name: `name`, or the id.
    pub fn label(&self) -> &str {
        if self.name.is_empty() { &self.id } else { &self.name }
    }

    pub fn validate(&self) -> Result<(), String> {
        let id = &self.id;
        if !valid_id(id) {
            return Err(crate::tr!("Id di datasource non valido: {id:?} (minuscole, cifre, - e _, al massimo 63)", "Invalid datasource id: {id:?} (lowercase letters, digits, - and _, 63 at most)"));
        }
        match self.dialect.capabilities().map(|c| c.source) {
            Ok(Source::Server) if self.path.is_some() => return Err(not_of(id, self.dialect, "path")),
            Ok(Source::Server) => {}
            Ok(Source::File) => return self.validate_file(),
            Err(_) => return Err(crate::tr!("Datasource {id}: dialetto {} non ancora supportato (per ora solo postgres)", "Datasource {id}: dialect {} not supported yet (only postgres for now)", self.dialect)),
        }
        // Host and user reach `ssh` as arguments: nothing that looks like an option.
        plain("host", id, &self.host, true)?;
        plain(crate::lang::pick("utente", "user"), id, &self.user, true)?;
        plain("database", id, &self.database, false)?;
        if self.port == 0 {
            return Err(crate::tr!("Datasource {id}: porta 0 non valida", "Datasource {id}: port 0 is not valid"));
        }
        if let Some(t) = &self.ssh {
            plain(crate::lang::pick("host SSH", "SSH host"), id, &t.host, true)?;
            if let Some(u) = &t.user {
                plain(crate::lang::pick("utente SSH", "SSH user"), id, u, true)?;
            }
            if t.port == Some(0) {
                return Err(crate::tr!("Datasource {id}: porta SSH 0 non valida", "Datasource {id}: SSH port 0 is not valid"));
            }
        }
        for (k, v) in &self.role_map {
            plain(crate::lang::pick("ruolo in role_map", "role in role_map"), id, k, false)?;
            plain(crate::lang::pick("ruolo in role_map", "role in role_map"), id, v, false)?;
        }
        Ok(())
    }

    fn validate_file(&self) -> Result<(), String> {
        let id = &self.id;
        let blank: Self = serde_norway::from_str("id: x").expect("only the id has no default");
        let (mine, blank) = (as_value(self), as_value(&blank));
        if let Some(field) = SERVER_FIELDS.iter().find(|f| mine.get(**f) != blank.get(**f)) {
            return Err(not_of(id, self.dialect, field));
        }
        let path = self.path.as_deref().unwrap_or_default();
        plain("path", id, path, false)?;
        if !path.starts_with("~/") && !Path::new(path).is_absolute() {
            return Err(crate::tr!("Datasource {id}: path deve essere assoluto o iniziare con ~/: {path:?}", "Datasource {id}: path must be absolute or start with ~/: {path:?}"));
        }
        Ok(())
    }

    /// The file of the database, with `~/` replaced by the user's folder.
    pub fn file(&self) -> Result<PathBuf, String> {
        self.validate()?;
        let path = self.path.as_deref().ok_or_else(|| not_of(&self.id, self.dialect, "path"))?;
        match path.strip_prefix("~/") {
            Some(rest) => std::env::home_dir().map(|h| h.join(rest)).ok_or_else(|| crate::lang::pick("La cartella dell'utente non è nota", "The user's folder is not known").into()),
            None => Ok(path.into()),
        }
    }
}

/// Makes the empty file of a new database, only where there is nothing. Only the app does it, when the
/// user asks: connecting never makes a file.
pub fn create_file(path: &Path) -> Result<(), String> {
    let shown = path.display();
    std::fs::OpenOptions::new().write(true).create_new(true).open(path).map(drop).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => crate::tr!("Il file {shown} esiste già: non è stato toccato", "The file {shown} already exists: it was not touched"),
        _ => format!("{shown}: {e}"),
    })
}

fn as_value(x: &impl Serialize) -> serde_norway::Value {
    serde_norway::to_value(x).expect("datasources are always serializable")
}

impl Datasources {
    pub fn parse(text: &str) -> Result<Self, String> {
        let d: Self = if text.trim().is_empty() { Self::default() } else { serde_norway::from_str(text).map_err(|e| e.to_string())? };
        d.validate()?;
        // A field written with its default value is refused too.
        let written: serde_norway::Value = serde_norway::from_str(text).map_err(|e| e.to_string())?;
        for (i, ds) in d.datasources.iter().enumerate().filter(|(_, ds)| ds.path.is_some()) {
            let entry = &written["datasources"][i];
            if let Some(field) = SERVER_FIELDS.iter().find(|f| entry.get(**f).is_some()) {
                return Err(not_of(&ds.id, ds.dialect, field));
            }
        }
        Ok(d)
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for d in &self.datasources {
            d.validate()?;
            if !seen.insert(password_env_var(&d.id)) {
                return Err(crate::tr!("Datasource {} definito più volte (o con la stessa variabile {})", "Datasource {} defined more than once (or with the same variable {})", d.id, password_env_var(&d.id)));
            }
        }
        Ok(())
    }

    pub fn to_yaml(&self) -> String {
        let mut all = as_value(self);
        for (i, _) in self.datasources.iter().enumerate().filter(|(_, ds)| ds.path.is_some()) {
            if let Some(entry) = all["datasources"][i].as_mapping_mut() {
                entry.retain(|k, _| !SERVER_FIELDS.iter().any(|f| k == f));
            }
        }
        serde_norway::to_string(&all).expect("datasources are always serializable")
    }

    pub fn get(&self, id: &str) -> Option<&Datasource> {
        self.datasources.iter().find(|d| d.id == id)
    }

    /// A missing file is an empty list.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Self::parse(&t).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// Atomic write, readable only by the user on Unix (it names hosts and users).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        write_private(path, &self.to_yaml())
    }
}

pub(crate) fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(err)?;
    }
    let tmp = path.with_extension("yaml.open-schema-tmp");
    std::fs::write(&tmp, text).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(err)?;
    }
    std::fs::rename(&tmp, path).map_err(err)
}

/// The OS config folder for open-schema: `$XDG_CONFIG_HOME` or `~/.config` (Linux), `~/Library/
/// Application Support` (macOS), `%APPDATA%` (Windows).
pub fn config_dir(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |k: &str| env(k).filter(|v| !v.is_empty());
    let base = if cfg!(windows) {
        set("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        set("HOME").map(|h| Path::new(&h).join("Library").join("Application Support"))
    } else {
        set("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| set("HOME").map(|h| Path::new(&h).join(".config")))
    };
    base.map(|b| b.join("open-schema"))
}

pub fn datasources_path(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    config_dir(env).map(|d| d.join("datasources.yaml"))
}

/// `OPEN_SCHEMA_PASSWORD_<ID>`: uppercase, `-` → `_`.
pub fn password_env_var(id: &str) -> String {
    format!("OPEN_SCHEMA_PASSWORD_{}", id.to_ascii_uppercase().replace('-', "_"))
}

/// `*` matches any run of characters (dots included), `?` one character.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    // Iterative matcher with backtracking to the last `*`.
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < t.len() {
        if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if let Some(s) = star {
            // (`s * 1` would be equivalent: the `*` arm sets the same state on the next turn.)
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// Whether `schema` is among the schemas picked for this compare (all when none was picked).
pub fn in_scope(ds: &Datasource, schema: &str) -> bool {
    ds.scope.is_empty() || ds.scope.iter().any(|s| s == schema)
}

/// Filters of the datasource on `schema.name`, or on the name alone where there are no schemas: empty `include` = everything, `exclude` wins.
pub fn included(ds: &Datasource, name: &QName) -> bool {
    let schemas = ds.dialect.capabilities().map_or(true, |c| c.schemas);
    let n = if schemas { name.to_string() } else { name.name.clone() };
    in_scope(ds, &name.schema) && (ds.include.is_empty() || ds.include.iter().any(|g| glob_match(g, &n))) && !ds.exclude.iter().any(|g| glob_match(g, &n))
}

/// Logical role (Schema SQL) → role in this database.
pub fn role_to_db(ds: &Datasource, logical: &str) -> String {
    ds.role_map.get(logical).cloned().unwrap_or_else(|| logical.to_string())
}

/// Role in this database → logical role (the first logical name mapped to it).
pub fn role_from_db(ds: &Datasource, real: &str) -> String {
    ds.role_map.iter().find(|(_, v)| *v == real).map(|(k, _)| k.clone()).unwrap_or_else(|| real.to_string())
}

/// Whether Applica may run (SPEC §5.1): never on `read_only`; on a protected environment only when
/// `confirm` is the real database name; for a file, its name with the extension.
pub fn check_apply(ds: &Datasource, protected: bool, real_db: &str, confirm: Option<&str>) -> Result<(), String> {
    if ds.read_only {
        return Err(crate::tr!("Il datasource {} è in sola lettura (read_only): Applica non è permesso", "The datasource {} is read-only (read_only): Apply is not allowed", ds.label()));
    }
    if protected && confirm != Some(real_db) {
        if let Ok(path) = ds.file() {
            let path = path.display();
            return Err(crate::tr!("Ambiente protetto: per confermare scrivi il nome del file ({real_db}). Il file è {path}", "Protected environment: to confirm, type the file name ({real_db}). The file is {path}"));
        }
        return Err(crate::tr!("Ambiente protetto: per confermare scrivi il nome del database ({real_db})", "Protected environment: to confirm, type the database name ({real_db})"));
    }
    Ok(())
}
