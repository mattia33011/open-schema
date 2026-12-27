//! Connecting to a Postgres datasource (SPEC §5.1): SSL modes as in libpq, optional SSH tunnel,
//! password from [`Secrets`]. Every error leaving this module is redacted.
//!
//! Two connections: a [`Reader`], whose session PostgreSQL itself keeps read-only, for everything up
//! to the plan; a [`Writer`], opened from it only when Apply runs.

use open_schema_core::datasource::{Datasource, SslMode};
use open_schema_db::secret::{redact, Password, Secrets};
use open_schema_db::tunnel::{Endpoint, Tunnel};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_postgres::tls::TlsConnect;
use tokio_postgres::{AsyncMessage, Client, Config, IsolationLevel, NoTls, SimpleQueryMessage, Transaction};

const TIMEOUT: Duration = Duration::from_secs(15);

/// An open connection, with its tunnel: what the two public types share.
pub(crate) struct Link {
    client: Client,
    notices: mpsc::UnboundedReceiver<String>,
    password: Option<Password>,
    task: tokio::task::JoinHandle<()>,
    _tunnel: Option<Tunnel>,
}

/// The connection that reads: compare, impact checks, rows, statistics.
pub struct Reader {
    link: Link,
    /// The datasource as it was when this connection opened: Apply writes there.
    ds: Datasource,
    /// `server_version`, e.g. `18.1`.
    pub version: String,
    /// `current_database()`: what a protected environment's confirmation must match.
    pub database: String,
    /// Read-only already before this session was made so (`default_transaction_read_only` or a standby).
    server_read_only: bool,
}

/// The connection that writes: open only while Apply runs.
pub struct Writer {
    pub(crate) link: Link,
    pub(crate) database: String,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Text of a driver error: the server's message (with detail and hint) when there is one.
pub fn error_text(e: &tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(d) => {
            let mut s = d.message().to_string();
            for extra in [d.detail(), d.hint()].into_iter().flatten() {
                s.push_str(" — ");
                s.push_str(extra);
            }
            s
        }
        None => e.to_string(),
    }
}

impl Reader {
    /// A `READ ONLY`, `REPEATABLE READ` transaction: introspection, compare and impact checks.
    /// To be rolled back, never committed: a committed `set_config` could undo the read-only session.
    pub async fn read_only(&mut self) -> Result<Transaction<'_>, String> {
        self.link.read_only().await
    }

    pub(crate) fn link(&mut self) -> &mut Link {
        &mut self.link
    }

    pub(crate) fn redact(&self, msg: &str) -> String {
        self.link.redact(msg)
    }

    /// Opens the connection that writes, to the same database with the same password: a datasource
    /// edited since then does not change where Apply goes.
    pub(crate) async fn writer(&self) -> Result<Writer, String> {
        let link = open(&self.ds, self.link.password.as_ref().map(|p| Password::new(p.expose()))).await?;
        let row = link.client.query_one("SELECT current_database()", &[]).await.map_err(|e| link.err(&e))?;
        Ok(Writer { database: row.get(0), link })
    }
}

impl Link {
    /// Redacts a message that may echo the password.
    fn redact(&self, msg: &str) -> String {
        redact(msg, self.password.as_ref())
    }

    pub(crate) fn err(&self, e: &tokio_postgres::Error) -> String {
        self.redact(&error_text(e))
    }

    /// Notices (`RAISE NOTICE`, warnings) received since the last call.
    pub(crate) fn notices(&mut self) -> Vec<String> {
        let mut out = vec![];
        while let Ok(n) = self.notices.try_recv() {
            out.push(self.redact(&n));
        }
        out
    }

    /// Runs one statement as it is, without parameters.
    pub(crate) async fn simple_query(&self, sql: &str) -> Result<Vec<SimpleQueryMessage>, tokio_postgres::Error> {
        self.client.simple_query(sql).await
    }

    pub(crate) async fn read_only(&mut self) -> Result<Transaction<'_>, String> {
        let pw = self.password.as_ref().map(|p| Password::new(p.expose()));
        self.client
            .build_transaction()
            .read_only(true)
            .isolation_level(IsolationLevel::RepeatableRead)
            .start()
            .await
            .map_err(|e| redact(&error_text(&e), pw.as_ref()))
    }
}

/// The TLS settings for an SSL mode, as libpq does them: `prefer`/`require` encrypt without
/// verifying (unless a root certificate is given, then `require` verifies the CA), `verify-ca`
/// checks the chain, `verify-full` the chain and the host name.
pub fn tls_connector(ds: &Datasource) -> Result<Option<native_tls::TlsConnector>, String> {
    if ds.ssl == SslMode::Disable {
        return Ok(None);
    }
    let mut b = native_tls::TlsConnector::builder();
    let verify_ca = matches!(ds.ssl, SslMode::VerifyCa | SslMode::VerifyFull) || (ds.ssl == SslMode::Require && ds.ssl_root_cert.is_some());
    if !verify_ca {
        b.danger_accept_invalid_certs(true);
    }
    if ds.ssl != SslMode::VerifyFull {
        b.danger_accept_invalid_hostnames(true);
    }
    if let Some(path) = &ds.ssl_root_cert {
        let pem = std::fs::read(path).map_err(|e| open_schema_core::tr!("Certificato CA {path}: {e}", "CA certificate {path}: {e}"))?;
        let cert = native_tls::Certificate::from_pem(&pem).map_err(|e| open_schema_core::tr!("Certificato CA {path}: {e}", "CA certificate {path}: {e}"))?;
        b.add_root_certificate(cert);
    }
    b.build().map(Some).map_err(|e| format!("TLS: {e}"))
}

/// A warning when a protected environment is reached without verified encryption.
pub fn ssl_warning(ds: &Datasource, protected: bool) -> Option<String> {
    (protected && matches!(ds.ssl, SslMode::Disable | SslMode::Prefer))
        .then(|| open_schema_core::tr!("Ambiente protetto con SSL «{}»: la connessione può non essere cifrata. Usa almeno «require».", "Protected environment with SSL “{}”: the connection may not be encrypted. Use at least “require”.", ssl_name(ds.ssl)))
}

pub fn ssl_name(m: SslMode) -> &'static str {
    match m {
        SslMode::Disable => "disable",
        SslMode::Prefer => "prefer",
        SslMode::Require => "require",
        SslMode::VerifyCa => "verify-ca",
        SslMode::VerifyFull => "verify-full",
    }
}

async fn handshake<S>(cfg: &Config, stream: S, tls: Option<native_tls::TlsConnector>, host: &str) -> Result<Result<Started, tokio_postgres::Error>, tokio::time::error::Elapsed>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    match tls {
        None => tokio::time::timeout(TIMEOUT, start(cfg, stream, NoTls)).await,
        Some(c) => tokio::time::timeout(TIMEOUT, start(cfg, stream, postgres_native_tls::TlsConnector::new(c, host))).await,
    }
}

type Started = (Client, mpsc::UnboundedReceiver<String>, tokio::task::JoinHandle<()>);

async fn start<S, T>(cfg: &Config, stream: S, tls: T) -> Result<Started, tokio_postgres::Error>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    T: TlsConnect<S>,
    T::Stream: Send + 'static,
{
    let (client, mut conn) = cfg.connect_raw(stream, tls).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        while let Some(m) = std::future::poll_fn(|cx| conn.poll_message(cx)).await {
            match m {
                Ok(AsyncMessage::Notice(n)) => {
                    let _ = tx.send(format!("{}: {}", n.severity(), n.message()));
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });
    Ok((client, rx, task))
}

/// Connects for reading. The session is read-only for the server too, not only its transactions.
pub async fn connect(ds: &Datasource, secrets: &Secrets<'_>) -> Result<Reader, String> {
    let link = open(ds, secrets.password(ds)).await?;
    let row = link
        .client
        .query_one("SELECT current_setting('server_version'), current_database(), current_setting('default_transaction_read_only') = 'on' OR pg_is_in_recovery()", &[])
        .await
        .map_err(|e| link.err(&e))?;
    link.client.batch_execute("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY").await.map_err(|e| link.err(&e))?;
    Ok(Reader { ds: ds.clone(), version: row.get(0), database: row.get(1), server_read_only: row.get(2), link })
}

async fn open(ds: &Datasource, password: Option<Password>) -> Result<Link, String> {
    let red = |m: String| redact(&m, password.as_ref());
    let tls = tls_connector(ds)?;
    let tunnel = match &ds.ssh {
        Some(_) => Some(Tunnel::open(ds).await.map_err(red)?),
        None => None,
    };
    let mut cfg = Config::new();
    cfg.user(&ds.user).dbname(&ds.database).application_name("open-schema");
    if let Some(p) = &password {
        cfg.password(p.expose());
    }
    if tls.is_some() {
        cfg.ssl_mode(if ds.ssl == SslMode::Prefer { tokio_postgres::config::SslMode::Prefer } else { tokio_postgres::config::SslMode::Require });
    }
    let unreachable = |e: std::io::Error| red(format!("{}:{}: {e}", ds.host, ds.port));
    let late = || open_schema_core::tr!("{}:{}: nessuna risposta entro 15 s", "{}:{}: no answer within 15 s", ds.host, ds.port);
    // TLS checks the datasource's real host name, also through the tunnel.
    let started = match tunnel.as_ref().map(|t| &t.endpoint) {
        #[cfg(unix)]
        Some(Endpoint::Socket(path)) => {
            let stream = tokio::time::timeout(TIMEOUT, tokio::net::UnixStream::connect(path)).await.map_err(|_| late())?.map_err(unreachable)?;
            handshake(&cfg, stream, tls, &ds.host).await
        }
        #[cfg(not(unix))]
        Some(Endpoint::Port(port)) => {
            let stream = tokio::time::timeout(TIMEOUT, TcpStream::connect(("127.0.0.1", *port))).await.map_err(|_| late())?.map_err(unreachable)?;
            handshake(&cfg, stream, tls, &ds.host).await
        }
        None => {
            let stream = tokio::time::timeout(TIMEOUT, TcpStream::connect((ds.host.as_str(), ds.port))).await.map_err(|_| late())?.map_err(unreachable)?;
            handshake(&cfg, stream, tls, &ds.host).await
        }
    };
    let (client, notices, task) = started.map_err(|_| open_schema_core::lang::pick("Connessione: nessuna risposta entro 15 s", "Connection: no answer within 15 s").to_string())?.map_err(|e| {
        // The driver reports a missing password as a bare "invalid configuration".
        if password.is_none() && e.as_db_error().is_none() && e.to_string() == "invalid configuration" {
            return open_schema_core::lang::pick("Il server richiede una password: salvala nel portachiavi, in ~/.pgpass o in OPEN_SCHEMA_PASSWORD_<ID>", "The server asks for a password: save it in the keychain, in ~/.pgpass or in OPEN_SCHEMA_PASSWORD_<ID>").to_string();
        }
        red(error_text(&e))
    })?;
    Ok(Link { client, notices, password, task, _tunnel: tunnel })
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct TestReport {
    pub version: String,
    pub latency_ms: u32,
    pub database: String,
    pub user: String,
    pub superuser: bool,
    /// May create schemas in the database.
    pub can_create: bool,
    /// The server gives read-only sessions (`default_transaction_read_only` or a standby).
    pub read_only: bool,
    /// The connection is encrypted.
    pub ssl: bool,
}

/// "Test connessione": version, latency, what the user may do, and the server's error if any.
pub async fn test(ds: &Datasource, secrets: &Secrets<'_>) -> Result<TestReport, String> {
    let c = connect(ds, secrets).await?;
    let t = Instant::now();
    c.link.simple_query("SELECT 1").await.map_err(|e| c.link.err(&e))?;
    let latency_ms = t.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let row = c
        .link
        .client
        .query_one(
            "SELECT current_user::text, r.rolsuper, has_database_privilege(current_database(), 'CREATE'), \
             coalesce((SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()), false) \
             FROM pg_roles r WHERE r.rolname = current_user",
            &[],
        )
        .await
        .map_err(|e| c.link.err(&e))?;
    Ok(TestReport { version: c.version.clone(), latency_ms, database: c.database.clone(), user: row.get(0), superuser: row.get(1), can_create: row.get(2), read_only: c.server_read_only, ssl: row.get(3) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssl_modes_follow_libpq() {
        let mut d = open_schema_db::secret::sample("x");
        d.ssl = SslMode::Disable;
        assert!(tls_connector(&d).unwrap().is_none());
        for m in [SslMode::Prefer, SslMode::Require, SslMode::VerifyCa, SslMode::VerifyFull] {
            d.ssl = m;
            assert!(tls_connector(&d).unwrap().is_some());
        }
        d.ssl_root_cert = Some("/nonexistent/ca.pem".into());
        assert!(tls_connector(&d).unwrap_err().contains("ca.pem"));
    }

    #[test]
    fn protected_environments_warn_below_require() {
        let mut d = open_schema_db::secret::sample("x");
        for (m, warn) in [(SslMode::Disable, true), (SslMode::Prefer, true), (SslMode::Require, false), (SslMode::VerifyFull, false)] {
            d.ssl = m;
            assert_eq!(ssl_warning(&d, true).is_some(), warn, "{m:?}");
            assert!(ssl_warning(&d, false).is_none());
        }
    }
}
