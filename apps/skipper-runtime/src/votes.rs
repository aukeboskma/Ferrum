//! Which server of a pair is active, decided by three votes instead of the database.
//!
//! With `votes` in `[redundancy]` the lease is in etcd, on three machines. A server that
//! reaches two of them can be active, so the databases may be away: reading goes on.
//!
//! [`Keeper`] renews the lease in its own task, so that a database that does not answer
//! cannot hold it up. The main loop asks it for the result with [`Keeper::renewed`] and
//! stops the drivers in time. If it does not, the process ends before the other server
//! can take over: two servers must never operate one PLC.
//!
//! The lease table in the configuration database still shows who is active, for the screens
//! and for `skipper-node`. A server whose settings do not have the votes yet also respects it.

use crate::config::{Redundancy, VotesTls};
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::future::{select_ok, FutureExt};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, ServerName};
use serde_json::{json, Value};
use skipper_config::{ConfigStore, LeaseOutcome};
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_rustls::TlsConnector;
use tracing::{debug, error, warn};

/// The main loop is stuck when it has not asked for this long: let the other server do it.
const STUCK: Duration = Duration::from_secs(30);

/// Who has the lease, or why that is not known.
pub type Renewed = Result<LeaseOutcome, String>;

/// See [`Keeper::renewed`].
pub struct Look {
    /// The lease counts from here, when this server has it.
    pub since: Instant,
    pub outcome: Renewed,
    /// How long the votes took; `None` when there is no new answer since the last look.
    pub took: Option<Duration>,
}

/// Client for the JSON interface of etcd.
struct Etcd {
    servers: Servers,
    timeout: Duration,
}

/// Where the votes are, and how to talk to them.
#[derive(Clone)]
pub struct Servers {
    /// `address:port`
    addresses: Vec<String>,
    /// Encrypted, with a certificate on both sides.
    tls: Option<TlsConnector>,
}

impl Servers {
    pub fn new(r: &Redundancy) -> Result<Servers> {
        let tls = r.votes_tls.as_ref().map(connector).transpose();
        Ok(Servers {
            addresses: r.votes.clone(),
            tls: tls.context("[redundancy] votes_tls")?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.addresses.is_empty()
    }
}

fn connector(files: &VotesTls) -> Result<TlsConnector> {
    let (ca, cert, key) = (&files.ca, &files.cert, &files.key);
    let mut roots = rustls::RootCertStore::empty();
    for c in certificates(ca)? {
        roots.add(c)?;
    }
    let key = PrivateKeyDer::from_pem_file(key).with_context(|| key.display().to_string())?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_client_auth_cert(certificates(cert)?, key)?;
    Ok(Arc::new(config).into())
}

fn certificates(file: &Path) -> Result<Vec<CertificateDer<'static>>> {
    let all = CertificateDer::pem_file_iter(file).and_then(|l| l.collect::<Result<Vec<_>, _>>());
    let all = all.with_context(|| file.display().to_string())?;
    if all.is_empty() {
        bail!("{}: no certificate in this file", file.display());
    }
    Ok(all)
}

impl Etcd {
    /// Ask all servers at the same time; the first good answer counts. One that is off costs
    /// no time that way. Every request here may be handled more than once.
    async fn call(&self, path: &str, body: Value) -> Result<Value> {
        let body = body.to_string();
        let tls = self.servers.tls.as_ref();
        let tries = self.servers.addresses.iter().map(|s| {
            let body = &body;
            async move { post(s, tls, path, body).await.with_context(|| s.clone()) }.boxed()
        });
        let first = tokio::time::timeout(self.timeout, select_ok(tries)).await;
        match first {
            Ok(r) => r.map(|(v, _)| v),
            Err(_) => bail!("no answer in time"),
        }
    }

    async fn holder(&self, key: &str) -> Result<Option<String>> {
        let v = self
            .call("kv/range", json!({ "key": STANDARD.encode(key) }))
            .await?;
        v["kvs"][0]["value"]
            .as_str()
            .map(|s| Ok(String::from_utf8(STANDARD.decode(s)?)?))
            .transpose()
    }

    /// Take the key when nobody has it. The lease ends `ttl` after this call began, or later.
    async fn take(&self, key: &str, me: &str, ttl: Duration, lease: i64) -> Result<bool> {
        let seconds = ttl.as_secs_f64().ceil() as i64;
        let id = lease.to_string();
        let v = self
            .call("lease/grant", json!({ "TTL": seconds, "ID": id }))
            .await?;
        if number(&v["TTL"]) < seconds {
            bail!("the votes gave a shorter lease than asked");
        }
        let key = STANDARD.encode(key);
        let v = self
            .call(
                "kv/txn",
                json!({
                    "compare": [{ "key": key, "target": "CREATE", "createRevision": "0" }],
                    "success": [{ "requestPut": { "key": key, "value": STANDARD.encode(me), "lease": id } }],
                    "failure": [{ "requestRange": { "key": key } }],
                }),
            )
            .await?;
        // The request goes to several servers: the second one finds the key of the first.
        let now = &v["responses"][0]["response_range"]["kvs"][0]["lease"];
        Ok(v["succeeded"] == true || number(now) == lease)
    }

    /// `false`: the lease is over.
    async fn renew(&self, lease: i64) -> Result<bool> {
        let v = self
            .call("lease/keepalive", json!({ "ID": lease.to_string() }))
            .await?;
        Ok(number(&v["result"]["TTL"]) > 0)
    }

    async fn end(&self, lease: i64) -> Result<()> {
        self.call("lease/revoke", json!({ "ID": lease.to_string() }))
            .await?;
        Ok(())
    }
}

/// etcd writes 64-bit numbers as text, and leaves out a zero.
fn number(v: &Value) -> i64 {
    v.as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| v.as_i64())
        .unwrap_or(0)
}

async fn post(server: &str, tls: Option<&TlsConnector>, path: &str, body: &str) -> Result<Value> {
    let tcp = tokio::net::TcpStream::connect(server).await?;
    let Some(tls) = tls else {
        return exchange(tcp, server, path, body).await;
    };
    let host = server.rsplit_once(':').map_or(server, |(h, _)| h);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let name = ServerName::try_from(host.to_string())?;
    exchange(tls.connect(name, tcp).await?, server, path, body).await
}

async fn exchange<S>(mut s: S, server: &str, path: &str, body: &str) -> Result<Value>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // HTTP/1.0: one answer in one piece, and then the server closes the connection.
    let request = format!(
        "POST /v3/{path} HTTP/1.0\r\nHost: {server}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(request.as_bytes()).await?;
    let mut answer = Vec::new();
    s.take(1024 * 1024).read_to_end(&mut answer).await?;
    parse(&answer)
}

fn parse(answer: &[u8]) -> Result<Value> {
    let text = std::str::from_utf8(answer)?;
    let (head, body) = text.split_once("\r\n\r\n").context("incomplete answer")?;
    if head.split_whitespace().nth(1) != Some("200") {
        bail!("refused: {}", body.trim());
    }
    let v: Value = serde_json::from_str(body.trim())?;
    match v.get("error") {
        Some(e) => Err(anyhow!("refused: {e}")),
        None => Ok(v),
    }
}

struct State {
    renewed: Renewed,
    /// The lease lasts until `ttl` after this moment, at least.
    since: Instant,
    took: Option<Duration>,
    /// The main loop asked for the state.
    asked: Instant,
}

pub struct Keeper {
    state: Mutex<State>,
    /// Drivers run: they must be stopped before the lease is over.
    active: AtomicBool,
    stop: Notify,
    stopped: Notify,
    ttl: Duration,
}

/// The place of this server in its pair.
pub struct Pair {
    pub group: String,
    pub me: String,
    pub ttl: Duration,
}

impl Keeper {
    pub fn spawn(servers: Servers, pair: Pair, store: Arc<ConfigStore>) -> Arc<Keeper> {
        let now = Instant::now();
        let keeper = Arc::new(Keeper {
            state: Mutex::new(State {
                renewed: Err("the votes have not answered yet".into()),
                since: now,
                took: None,
                asked: now,
            }),
            active: AtomicBool::new(false),
            stop: Notify::new(),
            stopped: Notify::new(),
            ttl: pair.ttl,
        });
        let etcd = Etcd {
            servers,
            timeout: pair.ttl / 6,
        };
        tokio::spawn(keeper.clone().run(etcd, pair, store));
        // On a thread: also when all tasks are held up.
        let watch = Arc::downgrade(&keeper);
        std::thread::spawn(move || {
            while let Some(k) = watch.upgrade() {
                if k.overdue() {
                    error!("the lease is over and the drivers still run: stopping the process");
                    std::process::exit(1);
                }
                drop(k);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        keeper
    }

    /// The last result, for the main loop.
    pub fn renewed(&self) -> Look {
        let mut s = self.lock();
        s.asked = Instant::now();
        let outcome = match &s.renewed {
            Ok(o) if o.held && s.since.elapsed() >= self.ttl * 2 / 5 => {
                Err("the votes do not answer in time".to_string())
            }
            r => r.clone(),
        };
        Look {
            since: s.since,
            outcome,
            took: s.took.take(),
        }
    }

    /// Say whether drivers run, before starting them and after stopping them.
    pub fn set_active(&self, on: bool) {
        self.active.store(on, SeqCst);
    }

    /// Give up the lease; the other server can take over at once.
    pub async fn release(&self) {
        self.set_active(false);
        self.stop.notify_one();
        let _ = tokio::time::timeout(self.ttl, self.stopped.notified()).await;
    }

    fn overdue(&self) -> bool {
        // Before the end, for the time it takes to end the process.
        let limit = self.ttl * 19 / 20;
        self.active.load(SeqCst) && self.lock().since.elapsed() >= limit
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The answer to what was asked at `sent`.
    fn put(&self, renewed: Renewed, sent: Instant) {
        let mut s = self.lock();
        if matches!(&renewed, Ok(o) if o.held) {
            s.since = sent;
        }
        s.renewed = renewed;
        s.took = Some(sent.elapsed());
    }

    async fn run(self: Arc<Self>, etcd: Etcd, pair: Pair, store: Arc<ConfigStore>) {
        let key = format!("/skipper/active/{}", pair.group);
        // Shorter than the real one, so that it never holds up the other server.
        let shown = Shown {
            store,
            group: pair.group.clone(),
            me: pair.me.clone(),
            ttl: pair.ttl * 4 / 5,
        };
        let mut lease: Option<i64> = None;
        // The other server when it was active, and when it was last seen.
        let mut other: Option<(String, Instant)> = None;
        let mut writing: Option<tokio::task::JoinHandle<()>> = None;
        let mut tick = tokio::time::interval(pair.ttl / 5);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let stop = tokio::select! {
                _ = tick.tick() => false,
                _ = self.stop.notified() => true,
            };
            let stuck = self.lock().asked.elapsed() > STUCK;
            if stuck {
                // The watch ends the process if drivers still run.
                error!("the main loop does not run: giving up the lease");
                self.put(Err("the main loop does not run".into()), Instant::now());
            }
            if stuck || stop {
                if let Some(id) = lease {
                    // Clean up what is shown first: the other server looks at it too.
                    if let Some(w) = writing.take() {
                        let _ = tokio::time::timeout(etcd.timeout, w).await;
                    }
                    let _ = tokio::time::timeout(etcd.timeout, shown.remove()).await;
                    if let Err(e) = etcd.end(id).await {
                        debug!(error = %format!("{e:#}"), "could not end the lease");
                    }
                }
                self.stopped.notify_one();
                return;
            }
            let sent = Instant::now();
            if let Some(id) = lease {
                match etcd.renew(id).await {
                    Ok(true) => {
                        self.put(Ok(held_by(&pair.me)), sent);
                        if writing.as_ref().is_none_or(|w| w.is_finished()) {
                            let shown = shown.clone();
                            writing = Some(tokio::spawn(async move {
                                let _ = shown.write().await;
                            }));
                        }
                    }
                    Ok(false) => {
                        warn!("the lease is over");
                        lease = None;
                        self.put(Err("the lease is over".into()), sent);
                    }
                    Err(e) => self.put(Err(format!("the votes do not answer: {e:#}")), sent),
                }
                continue;
            }
            match self.acquire(&etcd, &key, &pair, &shown).await {
                Ok(Taken::Me(id, shown)) => {
                    lease = Some(id);
                    // Without the database: as far as this server could see.
                    let outcome = shown.unwrap_or_else(|| LeaseOutcome {
                        previous: other.as_ref().map(|(n, _)| n.clone()),
                        expired_ms: other
                            .as_ref()
                            .map(|(_, t)| t.elapsed().as_secs_f64() * 1000.0),
                        ..held_by(&pair.me)
                    });
                    self.put(Ok(outcome), sent);
                }
                Ok(Taken::Other(holder)) => {
                    if let Some(n) = &holder {
                        other = Some((n.clone(), sent));
                    }
                    let outcome = LeaseOutcome {
                        held: false,
                        previous: holder.clone(),
                        holder,
                        expired_ms: None,
                    };
                    self.put(Ok(outcome), sent);
                }
                Err(e) => self.put(Err(format!("the votes do not answer: {e:#}")), sent),
            }
        }
    }

    async fn acquire(&self, etcd: &Etcd, key: &str, pair: &Pair, shown: &Shown) -> Result<Taken> {
        if let Some(holder) = etcd.holder(key).await? {
            return Ok(Taken::Other(Some(holder)));
        }
        let id = new_id();
        if !etcd.take(key, &pair.me, pair.ttl, id).await? {
            let _ = etcd.end(id).await;
            return Ok(Taken::Other(None));
        }
        // A server that does not know the votes yet is still active. Without the database
        // nobody can be active that way.
        match tokio::time::timeout(etcd.timeout, shown.write()).await {
            Ok(Ok(o)) if !o.held => {
                let _ = etcd.end(id).await;
                Ok(Taken::Other(o.holder))
            }
            Ok(Ok(o)) => Ok(Taken::Me(id, Some(o))),
            _ => Ok(Taken::Me(id, None)),
        }
    }
}

enum Taken {
    /// This server, with its lease in etcd, and what the database said about the one before.
    Me(i64, Option<LeaseOutcome>),
    Other(Option<String>),
}

fn held_by(me: &str) -> LeaseOutcome {
    LeaseOutcome {
        held: true,
        holder: Some(me.to_string()),
        previous: Some(me.to_string()),
        expired_ms: None,
    }
}

/// The lease in the configuration database, for whoever wants to know who is active.
#[derive(Clone)]
struct Shown {
    store: Arc<ConfigStore>,
    group: String,
    me: String,
    ttl: Duration,
}

impl Shown {
    async fn write(&self) -> Result<LeaseOutcome, skipper_config::ConfigError> {
        self.store
            .lease_detail(&self.group, &self.me, self.ttl)
            .await
    }

    async fn remove(&self) -> Result<(), skipper_config::ConfigError> {
        self.store.release(&self.group, &self.me).await
    }
}

/// Random, positive and not zero.
fn new_id() -> i64 {
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    ((h.finish() >> 1) as i64).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_of_etcd() {
        let ok = b"HTTP/1.0 200 OK\r\nA: b\r\n\r\n{\"result\":{\"TTL\":\"3\"}}\n";
        assert_eq!(number(&parse(ok).expect("ok")["result"]["TTL"]), 3);
        assert_eq!(number(&json!({})["TTL"]), 0);
        for bad in [
            &b"HTTP/1.0 503 Unavailable\r\n\r\n{\"error\":\"no leader\"}"[..],
            b"HTTP/1.0 200 OK\r\n\r\n{\"error\":{\"message\":\"no leader\"}}",
            b"HTTP/1.0 200 OK\r\n",
            b"",
        ] {
            assert!(parse(bad).is_err());
        }
    }

    /// With SKIPPER_TEST_ETCD_TLS: the directory with ca.crt, node.crt and node.key.
    fn etcd(servers: String) -> Etcd {
        let tls = std::env::var("SKIPPER_TEST_ETCD_TLS").ok().map(|dir| {
            let dir = Path::new(&dir);
            connector(&VotesTls {
                ca: dir.join("ca.crt"),
                cert: dir.join("node.crt"),
                key: dir.join("node.key"),
            })
            .expect("certificates")
        });
        Etcd {
            servers: Servers {
                addresses: servers.split(',').map(String::from).collect(),
                tls,
            },
            timeout: Duration::from_millis(500),
        }
    }

    /// Needs SKIPPER_TEST_ETCD, e.g. `127.0.0.1:2379`; skipped otherwise.
    #[tokio::test]
    async fn one_holder_at_a_time() {
        let Ok(server) = std::env::var("SKIPPER_TEST_ETCD") else {
            return;
        };
        // Twice the same server, and one that never answers.
        let e = etcd(format!("192.0.2.1:2379,{server},{server}"));
        let key = format!("/test/{}", new_id());
        let ttl = Duration::from_secs(2);
        let (a, b) = (new_id(), new_id());
        assert_eq!(e.holder(&key).await.expect("free"), None);
        assert!(e.take(&key, "a", ttl, a).await.expect("a"));
        assert_eq!(e.holder(&key).await.expect("a").as_deref(), Some("a"));
        assert!(!e.take(&key, "b", ttl, b).await.expect("b waits"));
        e.end(b).await.expect("end b");
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(e.renew(a).await.expect("renew"));
        }
        assert_eq!(e.holder(&key).await.expect("a").as_deref(), Some("a"));
        e.end(a).await.expect("end a");
        assert_eq!(e.holder(&key).await.expect("free"), None);
        assert!(!e.renew(a).await.expect("over"));
        // Not renewed: free after the time, never before.
        let begin = Instant::now();
        let c = new_id();
        assert!(e.take(&key, "c", ttl, c).await.expect("c"));
        while e.holder(&key).await.expect("holder").is_some() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(begin.elapsed() >= ttl);
    }
}
