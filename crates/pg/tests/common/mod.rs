//! Shared by the Docker tests (also included by the CLI tests): a throwaway Postgres 18 and a
//! Project plus config folder pointing at it. Set OPEN_SCHEMA_SKIP_DOCKER=1 to skip them.
#![allow(dead_code)]

use open_schema_core::datasource::{datasources_path, Datasource, Datasources, Targets};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Pg {
    pub id: String,
    pub port: u16,
    pub password: Option<String>,
}

impl Pg {
    /// `None` when Docker tests are skipped. With a password the server requires scram-sha-256.
    pub fn start(password: Option<&str>) -> Option<Self> {
        Self::start_version(18, password)
    }

    pub fn start_version(major: u32, password: Option<&str>) -> Option<Self> {
        // Empty counts as unset: CI passes an empty value on Linux.
        if std::env::var("OPEN_SCHEMA_SKIP_DOCKER").is_ok_and(|v| !v.is_empty()) {
            return None;
        }
        let (pw, method) = match password {
            Some(p) => (p, "scram-sha-256"),
            None => ("x", "trust"),
        };
        let out = Command::new("docker")
            .args(["run", "-d", "--rm", "-p", "127.0.0.1::5432", "-e", &format!("POSTGRES_PASSWORD={pw}"), "-e", &format!("POSTGRES_HOST_AUTH_METHOD={method}"), &format!("postgres:{major}-alpine")])
            .output()
            .expect("docker is required for this test (set OPEN_SCHEMA_SKIP_DOCKER=1 to skip)");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let id = String::from_utf8(out.stdout).unwrap().trim().to_string();
        let mapped = Command::new("docker").args(["port", &id, "5432/tcp"]).output().unwrap();
        let text = String::from_utf8(mapped.stdout).unwrap();
        let port = text.lines().next().and_then(|l| l.rsplit(':').next()).and_then(|p| p.trim().parse().ok()).expect("published port");
        let pg = Pg { id, port, password: password.map(String::from) };
        let start = Instant::now();
        // The image restarts the server once after init; wait until a real query works.
        while pg.psql("postgres", "SELECT 1").is_err() {
            assert!(start.elapsed() < Duration::from_secs(180), "postgres did not start");
            std::thread::sleep(Duration::from_millis(500));
        }
        Some(pg)
    }

    pub fn psql(&self, db: &str, script: &str) -> Result<String, String> {
        let mut cmd = Command::new("docker");
        cmd.args(["exec", "-i"]);
        if let Some(p) = &self.password {
            cmd.args(["-e", &format!("PGPASSWORD={p}")]);
        }
        let mut child = cmd
            .args([&self.id, "psql", "-U", "postgres", "-d", db, "-v", "ON_ERROR_STOP=1", "-q", "-X", "-At", "-h", "127.0.0.1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into()) } else { Err(String::from_utf8_lossy(&out.stderr).into()) }
    }

    /// One value: the first field of the first row.
    pub fn value(&self, db: &str, sql: &str) -> String {
        self.psql(db, sql).unwrap_or_else(|e| panic!("{sql}: {e}")).trim().to_string()
    }

    pub fn datasource(&self, id: &str, db: &str) -> Datasource {
        let mut ds: Datasource = serde_json::from_value(serde_json::json!({ "id": id, "host": "127.0.0.1", "port": self.port, "database": db, "user": "postgres", "ssl": "disable" })).unwrap();
        ds.keyring = false;
        ds
    }
}

impl Drop for Pg {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", "-v", &self.id]).output();
    }
}

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

/// A copy of `fixtures/shop` and a config folder with one datasource per environment (its id is the
/// environment name, its database `<environment>`), linked in `.open-schema/targets.yaml`.
pub struct Setup {
    pub project: tempfile::TempDir,
    pub config: tempfile::TempDir,
}

impl Setup {
    pub fn new(pg: &Pg, envs: &[&str], tweak: impl Fn(&mut Datasource)) -> Setup {
        let s = Setup { project: tempfile::tempdir().unwrap(), config: tempfile::tempdir().unwrap() };
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/shop"), s.project.path());
        let mut all = Datasources::default();
        let mut targets = Targets::default();
        for e in envs {
            pg.psql("postgres", &format!("CREATE DATABASE {e}")).unwrap();
            let mut ds = pg.datasource(e, e);
            tweak(&mut ds);
            all.datasources.push(ds);
            targets.set(e, Some(e));
        }
        all.save(&s.datasources()).unwrap();
        targets.save(s.project.path()).unwrap();
        s
    }

    pub fn root(&self) -> &Path {
        self.project.path()
    }

    /// Where the program looks for it on this system, with `config` as home folder.
    pub fn datasources(&self) -> PathBuf {
        datasources_path(&|_| Some(self.config.path().to_string_lossy().into())).unwrap()
    }
}
