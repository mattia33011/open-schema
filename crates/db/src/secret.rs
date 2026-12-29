//! Passwords (SPEC §5.1): OS keyring → `~/.pgpass` → `OPEN_SCHEMA_PASSWORD_<ID>`. A password never
//! reaches a file we write, the UI, MCP, logs or error messages: it lives in [`Password`], whose
//! `Debug` is redacted and which has no `Display`, and every error that could echo it goes through
//! [`redact`].

use open_schema_core::datasource::{password_env_var, pgpass, Datasource};
use std::fmt;
use std::path::{Path, PathBuf};

const SERVICE: &str = "open-schema";

pub struct Password(String);

impl Password {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(***)")
    }
}

/// Environment variables that may hold a password: never passed to child processes (ssh, git).
pub fn secret_vars() -> Vec<String> {
    std::env::vars_os().filter_map(|(k, _)| k.into_string().ok()).filter(|k| k == "PGPASSWORD" || k.starts_with("OPEN_SCHEMA_PASSWORD_")).collect()
}

/// Replaces every occurrence of the password in a message (server errors, ssh output…).
pub fn redact(msg: &str, pw: Option<&Password>) -> String {
    match pw.map(Password::expose).filter(|p| !p.is_empty()) {
        Some(p) => msg.replace(p, "***"),
        None => msg.to_string(),
    }
}

/// Where passwords are kept. Errors are fixed texts: keyring errors can carry the secret's bytes
/// (`BadEncoding`), so they are never formatted.
pub trait Keyring: Send + Sync {
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn set(&self, id: &str, password: &str) -> Result<(), String>;
    fn delete(&self, id: &str) -> Result<(), String>;
}

fn no_keyring() -> String {
    open_schema_core::lang::pick(
        "Portachiavi del sistema non disponibile: usa ~/.pgpass o la variabile OPEN_SCHEMA_PASSWORD_<ID>",
        "System keychain not available: use ~/.pgpass or the variable OPEN_SCHEMA_PASSWORD_<ID>",
    )
    .into()
}

/// The OS keyring (Keychain, Credential Manager, Secret Service), service `open-schema`, user = datasource id.
pub struct OsKeyring;

impl Keyring for OsKeyring {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        let e = keyring::Entry::new(SERVICE, id).map_err(|_| no_keyring())?;
        match e.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(no_keyring()),
        }
    }

    fn set(&self, id: &str, password: &str) -> Result<(), String> {
        let e = keyring::Entry::new(SERVICE, id).map_err(|_| no_keyring())?;
        e.set_password(password).map_err(|_| no_keyring())
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        let e = keyring::Entry::new(SERVICE, id).map_err(|_| no_keyring())?;
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(no_keyring()),
        }
    }
}

/// Everything password lookup reads, injectable so tests never touch the user's real files.
pub struct Secrets<'a> {
    pub keyring: &'a dyn Keyring,
    /// The pgpass file to read (`PGPASSFILE` or the platform default); `None` = none.
    pub pgpass: Option<PathBuf>,
    pub env: &'a (dyn Fn(&str) -> Option<String> + Sync),
}

/// libpq's location: `PGPASSFILE`, else `~/.pgpass` (`%APPDATA%\postgresql\pgpass.conf` on Windows).
pub fn pgpass_path(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(p) = env("PGPASSFILE").filter(|p| !p.is_empty()) {
        return Some(p.into());
    }
    if cfg!(windows) {
        env("APPDATA").map(|a| Path::new(&a).join("postgresql").join("pgpass.conf"))
    } else {
        env("HOME").map(|h| Path::new(&h).join(".pgpass"))
    }
}

/// Like libpq, a pgpass file readable by group or others is ignored on Unix.
fn private_enough(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o077 == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        true
    }
}

impl Secrets<'_> {
    /// The password for a datasource, or `None` (the server may not need one: trust, peer, cert).
    /// The keyring is asked only when the datasource says its password is there; an unavailable
    /// keyring falls through to the other sources.
    pub fn password(&self, ds: &Datasource) -> Option<Password> {
        if ds.path.is_some() {
            return None; // A file has no password: a line of pgpass with only `*` must not give it one.
        }
        if ds.keyring && let Ok(Some(p)) = self.keyring.get(&ds.id) {
            return Some(Password(p));
        }
        let path = self.pgpass.as_deref().filter(|p| private_enough(p));
        if let Some(p) = path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| pgpass::lookup(&t, &ds.host, ds.port, &ds.database, &ds.user)) {
            return Some(Password(p));
        }
        (self.env)(&password_env_var(&ds.id)).filter(|p| !p.is_empty()).map(Password)
    }
}

/// A datasource for tests, also of other crates: not part of normal builds.
#[cfg(any(test, feature = "test-support"))]
pub fn sample(id: &str) -> Datasource {
    Datasource {
        id: id.into(),
        name: String::new(),
        dialect: Default::default(),
        path: None,
        host: "db.example".into(),
        port: 5432,
        database: "shop".into(),
        user: "app".into(),
        ssl: Default::default(),
        ssl_root_cert: None,
        keyring: false,
        ssh: None,
        read_only: false,
        ai_access: false,
        role_map: std::collections::BTreeMap::new(),
        ignore_owner: false,
        ignore_grants: false,
        include: vec![],
        exclude: vec![],
        scope: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct FakeKeyring(pub Mutex<BTreeMap<String, String>>, pub bool);

    impl Keyring for FakeKeyring {
        fn get(&self, id: &str) -> Result<Option<String>, String> {
            if self.1 {
                return Err(no_keyring());
            }
            Ok(self.0.lock().unwrap().get(id).cloned())
        }
        fn set(&self, id: &str, p: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(id.into(), p.into());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(id);
            Ok(())
        }
    }

    fn ds(keyring: bool) -> Datasource {
        let mut d = sample("shop-dev");
        d.keyring = keyring;
        d
    }

    fn pgpass_file(dir: &Path, text: &str, mode: u32) -> PathBuf {
        let p = dir.join("pgpass");
        std::fs::write(&p, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let _ = mode;
        p
    }

    #[test]
    fn keyring_then_pgpass_then_env() {
        let dir = tempfile::tempdir().unwrap();
        let kr = FakeKeyring::default();
        kr.set("shop-dev", "from-keyring").unwrap();
        let file = pgpass_file(dir.path(), "db.example:5432:shop:app:from-pgpass\n", 0o600);
        let env = |k: &str| (k == "OPEN_SCHEMA_PASSWORD_SHOP_DEV").then(|| "from-env".to_string());
        let s = Secrets { keyring: &kr, pgpass: Some(file.clone()), env: &env };
        assert_eq!(s.password(&ds(true)).unwrap().expose(), "from-keyring");
        // Not flagged: the keyring is never asked.
        assert_eq!(s.password(&ds(false)).unwrap().expose(), "from-pgpass");
        let s = Secrets { keyring: &kr, pgpass: None, env: &env };
        assert_eq!(s.password(&ds(false)).unwrap().expose(), "from-env");
        let none = |_: &str| None;
        let s = Secrets { keyring: &kr, pgpass: None, env: &none };
        assert!(s.password(&ds(false)).is_none());
        // A file has no password, whatever the sources say.
        let file = pgpass_file(dir.path(), "*:*:*:*:any\n", 0o600);
        let s = Secrets { keyring: &kr, pgpass: Some(file), env: &env };
        assert!(s.password(&ds(false)).is_some());
        assert!(s.password(&Datasource { path: Some("/a.db".into()), ..ds(true) }).is_none());
    }

    #[test]
    fn unavailable_keyring_falls_through() {
        let dir = tempfile::tempdir().unwrap();
        let kr = FakeKeyring(Mutex::default(), true);
        let file = pgpass_file(dir.path(), "*:*:*:*:pw\n", 0o600);
        let none = |_: &str| None;
        let s = Secrets { keyring: &kr, pgpass: Some(file), env: &none };
        assert_eq!(s.password(&ds(true)).unwrap().expose(), "pw");
    }

    #[cfg(unix)]
    #[test]
    fn world_readable_pgpass_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let file = pgpass_file(dir.path(), "*:*:*:*:pw\n", 0o644);
        let none = |_: &str| None;
        let s = Secrets { keyring: &FakeKeyring::default(), pgpass: Some(file), env: &none };
        assert!(s.password(&ds(false)).is_none());
    }

    #[test]
    fn pgpass_location() {
        let env = |k: &str| match k {
            "HOME" => Some("/home/u".to_string()),
            "APPDATA" => Some("C:/Users/u/AppData".to_string()),
            _ => None,
        };
        let want = if cfg!(windows) { Path::new("C:/Users/u/AppData").join("postgresql").join("pgpass.conf") } else { PathBuf::from("/home/u/.pgpass") };
        assert_eq!(pgpass_path(&env), Some(want));
        let env = |k: &str| (k == "PGPASSFILE").then(|| "/tmp/x".to_string());
        assert_eq!(pgpass_path(&env), Some(PathBuf::from("/tmp/x")));
        assert_eq!(pgpass_path(&|_| None), None);
    }

    #[test]
    fn password_never_printed() {
        let p = Password::new("s3cr3t");
        assert_eq!(format!("{p:?}"), "Password(***)");
        assert_eq!(redact("auth failed for s3cr3t and s3cr3t", Some(&p)), "auth failed for *** and ***");
        assert_eq!(redact("x", Some(&Password::new(""))), "x");
        assert_eq!(redact("x", None), "x");
    }
}
