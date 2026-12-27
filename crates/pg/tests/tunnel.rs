//! The SSH tunnel listens on a socket in a folder only this user can enter (no free-port race).
//! A fake `ssh` (first on the PATH) records its arguments and forwards the socket to a throwaway
//! Postgres. Needs Docker and python3; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip.
#![cfg(unix)]

mod common;

use common::{Pg, Setup};
use open_schema_core::datasource::{Datasources, SshTunnel};
use open_schema_core::plan::PlanOptions;
use open_schema_core::project::Project;
use open_schema_pg::connect::connect;
use open_schema_pg::driver::Postgres;
use open_schema_db::flow::{build_plan, by_env, run_apply, run_compare};
use open_schema_db::secret::{Keyring, Secrets};
use std::os::unix::fs::PermissionsExt;

const FAKE_SSH: &str = r#"#!/usr/bin/env python3
import os, socket, sys, threading
args = sys.argv[1:]
spec = args[args.index('-L') + 1]
path, port = spec.split(':')[0], int(spec.rsplit(':', 1)[1])
log = os.environ['FAKE_SSH_LOG']
with open(log, 'w') as f:
    f.write(' '.join(args) + '\n' + oct(os.stat(os.path.dirname(path)).st_mode & 0o777) + '\n')
srv = socket.socket(socket.AF_UNIX)
srv.bind(path)
srv.listen()
def pipe(a, b):
    try:
        while (d := a.recv(65536)):
            b.sendall(d)
    except OSError:
        pass
    finally:
        b.close()
while True:
    c, _ = srv.accept()
    u = socket.create_connection(('127.0.0.1', port))
    threading.Thread(target=pipe, args=(c, u), daemon=True).start()
    threading.Thread(target=pipe, args=(u, c), daemon=True).start()
"#;

struct NoKeyring;
impl Keyring for NoKeyring {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn tunnel_uses_a_private_socket_and_cleans_up() {
    let Some(pg) = Pg::start(None) else { return };
    let bin = tempfile::tempdir().unwrap();
    let ssh = bin.path().join("ssh");
    std::fs::write(&ssh, FAKE_SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let log = bin.path().join("log");
    // SAFETY: single test in this binary; nothing else reads the environment meanwhile.
    unsafe {
        std::env::set_var("PATH", format!("{}:{}", bin.path().display(), std::env::var("PATH").unwrap()));
        std::env::set_var("FAKE_SSH_LOG", &log);
    }
    let mut ds = pg.datasource("t", "postgres");
    ds.ssh = Some(SshTunnel { host: "bastion".into(), user: None, port: None });
    let env = |_: &str| None;
    let secrets = Secrets { keyring: &NoKeyring, pgpass: None, env: &env };
    let mut conn = connect(&ds, &secrets).await.unwrap();
    let tx = conn.read_only().await.unwrap();
    assert_eq!(tx.query_one("SELECT 1", &[]).await.unwrap().get::<_, i32>(0), 1);
    tx.rollback().await.unwrap();
    let text = std::fs::read_to_string(&log).unwrap();
    let mut lines = text.lines();
    let args = lines.next().unwrap();
    assert_eq!(lines.next(), Some("0o700"), "socket folder must be private");
    let spec = args.split(' ').skip_while(|a| *a != "-L").nth(1).unwrap();
    let path = std::path::PathBuf::from(spec.split(':').next().unwrap());
    assert!(path.ends_with("pg.sock") && spec.ends_with(&format!(":127.0.0.1:{}", pg.port)), "{args}");
    assert!(args.contains("StrictHostKeyChecking=yes") && args.ends_with("-- bastion"), "{args}");
    assert!(!args.contains("127.0.0.1:0") && !spec.starts_with("127.0.0.1"), "no TCP port on this side: {args}");
    drop(conn);
    assert!(!path.parent().unwrap().exists(), "socket folder left behind");

    // A whole Apply: the connection that writes has a tunnel of its own, gone at the end.
    let socket = || std::path::PathBuf::from(std::fs::read_to_string(&log).unwrap().split(' ').skip_while(|a| *a != "-L").nth(1).unwrap().split(':').next().unwrap());
    let s = Setup::new(&pg, &["dev"], |d| d.ssh = ds.ssh.clone());
    let project = Project::open(s.root()).unwrap();
    let target = by_env(&project, &Datasources::load(&s.datasources()).unwrap(), "dev").unwrap();
    let (mut conn, c) = run_compare(&Postgres, &project, target, &secrets).await.unwrap();
    let reading = socket();
    let ids: Vec<String> = c.cmp.changes.iter().map(|x| x.id.clone()).collect();
    let o = PlanOptions::default();
    let p = build_plan(&mut conn, &project, &c, &ids, &o).await.unwrap();
    assert_eq!(socket(), reading);
    let out = run_apply(&conn, &project, &c, &p, &o, None).await.unwrap();
    assert!(out.ok && out.warning.is_none(), "{out:?}");
    let writing = socket();
    assert!(writing != reading && !writing.parent().unwrap().exists() && reading.exists());
    assert_ne!(pg.value("dev", "SELECT count(*) FROM pg_tables WHERE schemaname = 'store'"), "0");
}
