//! SSH tunnel with the system `ssh` (SPEC §5.1): the user's keys, agent and `~/.ssh/config`.
//! Host keys must already be known (`StrictHostKeyChecking=yes`), no password prompt (`BatchMode`).
//! Arguments are passed without a shell; hosts and users starting with `-` are rejected by the
//! datasource validation and `--` ends ssh's options anyway.

use open_schema_core::datasource::Datasource;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

const READY: Duration = Duration::from_secs(15);

/// Where the local end of the tunnel listens.
pub enum Endpoint {
    /// A socket in a folder only this user can enter: no other local process can reach it or
    /// take it first, as could happen with a free TCP port picked before `ssh` binds it.
    #[cfg(unix)]
    Socket(std::path::PathBuf),
    /// shortcut: Windows keeps a loopback port (released before ssh binds it); upgrade if Windows
    /// becomes a target and its OpenSSH supports stream-local forwards.
    #[cfg(not(unix))]
    Port(u16),
}

/// A running `ssh -L`; killed when dropped (with the socket folder).
pub struct Tunnel {
    child: Child,
    pub endpoint: Endpoint,
    #[cfg(unix)]
    _dir: tempfile::TempDir,
}

/// The `ssh` arguments for a forward from `local` (`127.0.0.1:<port>` or a socket path) to the
/// datasource host.
pub fn ssh_args(ds: &Datasource, local: &str) -> Result<Vec<String>, String> {
    let t = ds.ssh.as_ref().ok_or(open_schema_core::lang::pick("Nessun tunnel SSH configurato", "No SSH tunnel configured"))?;
    for v in [Some(&t.host), t.user.as_ref(), Some(&ds.host)].into_iter().flatten() {
        if v.is_empty() || v.starts_with('-') || v.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(open_schema_core::tr!("Valore non valido per il tunnel SSH: {v:?}", "Invalid value for the SSH tunnel: {v:?}"));
        }
    }
    // An IPv6 host must be bracketed in the -L spec.
    let host = if ds.host.contains(':') { format!("[{}]", ds.host) } else { ds.host.clone() };
    let mut a: Vec<String> = ["-N", "-o", "ExitOnForwardFailure=yes", "-o", "StrictHostKeyChecking=yes", "-o", "BatchMode=yes", "-o", "StreamLocalBindMask=0177", "-L"].map(String::from).into();
    a.push(format!("{local}:{host}:{}", ds.port));
    if let Some(p) = t.port {
        a.extend(["-p".to_string(), p.to_string()]);
    }
    if let Some(u) = &t.user {
        a.extend(["-l".to_string(), u.clone()]);
    }
    a.extend(["--".to_string(), t.host.clone()]);
    Ok(a)
}

impl Tunnel {
    pub async fn open(ds: &Datasource) -> Result<Self, String> {
        #[cfg(unix)]
        let (dir, local) = {
            // Socket paths are limited to ~100 bytes: a long TMPDIR falls back to /tmp.
            let base = std::env::temp_dir();
            // `:` would end the path inside the -L spec.
            let odd = base.to_str().is_none_or(|b| b.len() > 60 || b.contains(':') || b.chars().any(char::is_whitespace));
            let base = if odd { std::path::PathBuf::from("/tmp") } else { base };
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::Builder::new().prefix("open-schema-").permissions(std::fs::Permissions::from_mode(0o700)).tempdir_in(base).map_err(|e| open_schema_core::tr!("Cartella per il tunnel: {e}", "Folder for the tunnel: {e}"))?;
            let path = dir.path().join("pg.sock");
            (dir, path)
        };
        #[cfg(unix)]
        let spec = local.to_str().ok_or(open_schema_core::lang::pick("Cartella temporanea con un nome non valido", "Temporary folder with an invalid name"))?.to_string();
        #[cfg(not(unix))]
        let local = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| open_schema_core::tr!("Porta locale per il tunnel: {e}", "Local port for the tunnel: {e}"))?.port();
        #[cfg(not(unix))]
        let spec = format!("127.0.0.1:{local}");
        let mut cmd = Command::new("ssh");
        for v in crate::secret::secret_vars() {
            cmd.env_remove(v);
        }
        let mut child = cmd
            .args(ssh_args(ds, &spec)?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| open_schema_core::tr!("Impossibile avviare ssh: {e}", "Cannot start ssh: {e}"))?;
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                let mut err = String::new();
                if let Some(mut s) = child.stderr.take() {
                    let _ = s.read_to_string(&mut err).await;
                }
                return Err(open_schema_core::tr!("Tunnel SSH non riuscito ({status}): {}", "SSH tunnel failed ({status}): {}", err.trim()));
            }
            #[cfg(unix)]
            if tokio::net::UnixStream::connect(&local).await.is_ok() {
                return Ok(Self { child, endpoint: Endpoint::Socket(local), _dir: dir });
            }
            #[cfg(not(unix))]
            if tokio::net::TcpStream::connect(("127.0.0.1", local)).await.is_ok() {
                return Ok(Self { child, endpoint: Endpoint::Port(local) });
            }
            if start.elapsed() > READY {
                let _ = child.start_kill();
                return Err(open_schema_core::lang::pick("Tunnel SSH: nessuna risposta entro 15 s", "SSH tunnel: no answer within 15 s").into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_schema_core::datasource::SshTunnel;

    fn ds(host: &str, ssh: SshTunnel) -> Datasource {
        let mut d = crate::secret::tests::sample("x");
        d.host = host.into();
        d.ssh = Some(ssh);
        d
    }

    #[test]
    fn arguments_verify_host_and_end_options() {
        let a = ssh_args(&ds("db.internal", SshTunnel { host: "bastion".into(), user: Some("me".into()), port: Some(2222) }), "/tmp/d/pg.sock").unwrap();
        assert_eq!(
            a.join(" "),
            "-N -o ExitOnForwardFailure=yes -o StrictHostKeyChecking=yes -o BatchMode=yes -o StreamLocalBindMask=0177 -L /tmp/d/pg.sock:db.internal:5432 -p 2222 -l me -- bastion"
        );
        let a = ssh_args(&ds("::1", SshTunnel { host: "b".into(), user: None, port: None }), "127.0.0.1:1").unwrap();
        assert!(a.contains(&"127.0.0.1:1:[::1]:5432".to_string()));
    }

    #[test]
    fn option_injection_is_rejected() {
        for (host, sshhost, user) in [("db", "-oProxyCommand=x", None), ("db", "b", Some("-l")), ("-x", "b", None), ("db", "b c", None), ("db", "", None)] {
            let d = ds(host, SshTunnel { host: sshhost.into(), user: user.map(String::from), port: None });
            assert!(ssh_args(&d, "x").is_err(), "{host} {sshhost} {user:?}");
        }
        let mut d = ds("db", SshTunnel { host: "b".into(), user: None, port: None });
        d.ssh = None;
        assert!(ssh_args(&d, "x").is_err());
    }
}
