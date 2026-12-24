//! What a server of a node tells the screen servers, and what they ask of it.
//!
//! A screen server ([`crate::link::screen`]) opens `GET /api/link/ws` on every server of every
//! node and keeps it open, on the standby servers too: whichever becomes active starts to
//! send. The server puts its address, certificate and a secret in the configuration
//! database ([`skipper_config::nodes::Server`]), so there is nothing to set up. The secret
//! is new after every start and only for this route.
//!
//! Every message is JSON ([`FromServer`], [`Request`]). An active server sends all values
//! and alarms once, then the changes. Rights, confirmation and the audit trail of a command
//! are up to the screen server, where the user is logged in; this server carries it out.

pub mod screen;

use crate::alarms::Change;
use crate::api::{ApiState, Live};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use skipper_alarms::{AlarmState, Key, Shelf, Transition};
use skipper_config::nodes::Server;
use skipper_config::ConfigStore;
use skipper_core::{Sample, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tracing::warn;

/// Raise this when an older screen server or server would misread the messages.
pub const PROTOCOL: u32 = 1;
pub const ROUTE: &str = "/api/link/ws";
pub const TOKEN_HEADER: &str = "x-skipper-link";
/// Without a message for this long the connection is dead.
pub const SILENCE: Duration = Duration::from_secs(3);
const STATE_EVERY: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(50);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const REGISTER_EVERY: Duration = Duration::from_secs(10);
/// Values in one message.
const CHUNK: usize = 5000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum FromServer {
    /// First message.
    Hello {
        protocol: u32,
        version: String,
        simulation: bool,
    },
    /// Every second, and at once when the server becomes active or standby.
    State(NodeState),
    Values {
        v: Vec<Wire>,
    },
    /// The values between these two are all of them: this server has no others.
    Begin,
    Complete,
    Alarms {
        /// These are all alarms of the node.
        full: bool,
        items: Vec<AlarmItem>,
        transitions: Vec<Transition>,
    },
    Done {
        id: u64,
        result: Result<Done, Refusal>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeState {
    /// Only an active server sends values and alarms and takes commands.
    pub active: bool,
    pub drivers: Vec<serde_json::Value>,
    pub scripts: BTreeMap<String, crate::scripts::ScriptStatus>,
    /// From a script server: nodes it waits for, because they still run scripts themselves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits_for: Vec<String>,
}

/// A value on the way. JSON has no NaN or infinity: those go as text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub tag: Arc<str>,
    sample: Sample,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    real: Option<String>,
}

impl Wire {
    pub fn new(tag: Arc<str>, mut sample: Sample) -> Wire {
        let mut real = None;
        if let Some(Value::Real(x)) = sample.value {
            if !x.is_finite() {
                real = Some(x.to_string());
                sample.value = None;
            }
        }
        Wire { tag, sample, real }
    }

    pub fn open(self) -> (Arc<str>, Sample) {
        let mut sample = self.sample;
        if let Some(x) = self.real.and_then(|r| r.parse().ok()) {
            sample.value = Some(Value::Real(x));
        }
        (self.tag, sample)
    }
}

/// One alarm as it is now. Without a state and a shelf it is normal.
#[derive(Debug, Serialize, Deserialize)]
pub struct AlarmItem {
    pub key: Key,
    pub state: Option<AlarmState>,
    pub shelf: Option<Shelf>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub what: Command,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Write {
        tag: String,
        text: String,
        by: String,
    },
    Alarms(Change),
    Procedure(crate::procedures::Call),
    /// Empty the memory of a script that runs on this server.
    ForgetScript {
        script: String,
    },
    /// Send everything again. Has no answer.
    Resend,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Done {
    Written { old: Option<Wire> },
    Ran(crate::procedures::Answer),
    Alarms(Vec<Transition>),
    ScriptForgotten,
}

/// Why a command was not carried out, with its HTTP status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refusal {
    pub status: u16,
    pub error: String,
}

impl Refusal {
    pub fn unavailable(error: impl Into<String>) -> Refusal {
        Refusal {
            status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
            error: error.into(),
        }
    }
}

/// A secret for the link, new after every start.
pub fn new_token() -> String {
    use argon2::password_hash::rand_core::{OsRng, RngCore};
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// Keep the way to this server in the configuration database up to date. `store` must not
/// be the connection of the lease: this may wait for the database.
pub fn spawn_register(
    store: Arc<ConfigStore>,
    node: String,
    name: String,
    token: String,
    api: &crate::config::ApiConfig,
) {
    let (bind, url) = (api.bind.clone(), api.url.clone());
    let certificate = api.certificate();
    let scheme = if api.tls { "https" } else { "http" };
    tokio::spawn(async move {
        let mut failed = false;
        let mut tick = tokio::time::interval(REGISTER_EVERY);
        loop {
            tick.tick().await;
            let r = async {
                let url = match &url {
                    Some(u) => u.trim_end_matches('/').to_string(),
                    None => format!(
                        "{scheme}://{}",
                        reachable(&bind, store.own_address().await?)
                    ),
                };
                // Read again every time: the certificate may have been renewed.
                let cert = certificate.as_ref().map(std::fs::read_to_string);
                let server = Server {
                    node: node.clone(),
                    name: name.clone(),
                    url,
                    cert: cert.transpose()?,
                    token: token.clone(),
                };
                store.register_server(&server).await?;
                anyhow::Ok(())
            }
            .await;
            match r {
                Ok(()) => failed = false,
                Err(e) if !failed => {
                    failed = true;
                    warn!(error = %e, "screen servers cannot find this server; will keep trying");
                }
                Err(_) => {}
            }
        }
    });
}

/// The address others can use: `0.0.0.0` in `bind` becomes the address of this server as the
/// database sees it.
fn reachable(bind: &str, own: Option<std::net::IpAddr>) -> String {
    match bind.parse::<std::net::SocketAddr>() {
        Ok(mut a) => {
            if a.ip().is_unspecified() {
                a.set_ip(own.unwrap_or([127, 0, 0, 1].into()));
            }
            a.to_string()
        }
        Err(_) => bind.to_string(),
    }
}

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new().route(ROUTE, get(ws))
}

async fn ws(State(st): State<St>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let given = headers.get(TOKEN_HEADER).map(|v| v.as_bytes());
    // Compare digests, so the time it takes says nothing about the secret.
    let same = |t: &str| given.is_some_and(|g| Sha256::digest(g) == Sha256::digest(t));
    if !st.link_token.as_deref().is_some_and(same) {
        return (
            StatusCode::UNAUTHORIZED,
            "not a screen server of this plant",
        )
            .into_response();
    }
    upgrade.on_upgrade(move |socket| async move {
        // An error is a connection that ended: the screen server connects again.
        let _ = serve(st.live.clone(), socket).await;
    })
}

struct Gone;

async fn send(ws: &mut WebSocket, m: &FromServer) -> Result<(), Gone> {
    let text = serde_json::to_string(m).map_err(|e| {
        warn!(error = %e, "message to a screen server");
        Gone
    })?;
    match tokio::time::timeout(SEND_TIMEOUT, ws.send(Message::Text(text.into()))).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(Gone),
    }
}

async fn send_values(
    ws: &mut WebSocket,
    values: impl IntoIterator<Item = (Arc<str>, Sample)>,
) -> Result<(), Gone> {
    let mut left = values.into_iter().map(|(t, s)| Wire::new(t, s)).peekable();
    while left.peek().is_some() {
        let v = left.by_ref().take(CHUNK).collect();
        send(ws, &FromServer::Values { v }).await?;
    }
    Ok(())
}

fn state(live: &Live) -> NodeState {
    let own = live.screen.get().is_none();
    NodeState {
        active: live.role.read().is_ok_and(|r| *r != "standby"),
        // A script server has these from the nodes.
        drivers: if own {
            live.driver_status()
        } else {
            Vec::new()
        },
        scripts: live.scripts.read().map(|s| s.clone()).unwrap_or_default(),
        waits_for: live
            .screen
            .get()
            .and_then(|s| s.runs_scripts.get())
            .map(|s| s.waits_for())
            .unwrap_or_default(),
    }
}

fn item(e: &skipper_alarms::AlarmEngine, key: Key) -> AlarmItem {
    AlarmItem {
        state: e.state(&key).cloned(),
        shelf: e.shelf(&key).cloned(),
        key,
    }
}

fn all_alarms(live: &Live) -> Vec<AlarmItem> {
    let Ok(e) = live.alarms.lock() else {
        return Vec::new();
    };
    let keys: HashSet<Key> = e
        .states()
        .map(|s| (s.tag.clone(), s.alarm.clone()))
        .chain(e.shelves().map(|s| (s.tag.clone(), s.alarm.clone())))
        .collect();
    keys.into_iter().map(|k| item(&e, k)).collect()
}

/// Whatever makes the screen server need everything again.
#[derive(PartialEq)]
struct Phase {
    active: bool,
    deployment: Option<i64>,
}

async fn serve(live: Arc<Live>, mut ws: WebSocket) -> Result<(), Gone> {
    let mut values = live.tx.subscribe();
    let mut alarms = live.alarm_tx.subscribe();
    let hello = FromServer::Hello {
        protocol: PROTOCOL,
        version: env!("CARGO_PKG_VERSION").into(),
        simulation: live.simulation,
    };
    send(&mut ws, &hello).await?;
    let (done_tx, mut done) = mpsc::channel::<FromServer>(64);
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut phase = None;
    let mut epoch = None;
    let mut told: Option<tokio::time::Instant> = None;
    let mut pending: HashMap<Arc<str>, Sample> = HashMap::new();
    let mut transitions: Vec<Transition> = Vec::new();
    let (mut all_values, mut all) = (false, false);
    loop {
        tokio::select! {
            r = values.recv() => match r {
                Ok(b) => pending.extend(b.iter().map(|u| (u.tag.clone(), u.sample.clone()))),
                Err(broadcast::error::RecvError::Lagged(_)) => all_values = true,
                Err(_) => return Err(Gone),
            },
            r = alarms.recv() => match r {
                Ok(b) => transitions.extend(b.iter().cloned()),
                Err(broadcast::error::RecvError::Lagged(_)) => all = true,
                Err(_) => return Err(Gone),
            },
            Some(m) = done.recv() => send(&mut ws, &m).await?,
            m = ws.recv() => match m {
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<Request>(&t) {
                    Ok(Request { what: Command::Resend, .. }) => (all_values, all) = (true, true),
                    Ok(r) => command(&live, r, &done_tx),
                    Err(e) => warn!(error = %e, "command of a screen server not understood"),
                },
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Gone),
                Some(Ok(_)) => {}
            },
            _ = tick.tick() => {
                let now = Phase {
                    active: live.role.read().is_ok_and(|r| *r != "standby"),
                    deployment: live.deployment.read().ok().and_then(|d| *d),
                };
                let changed = phase.as_ref() != Some(&now);
                if changed || told.is_none_or(|t| t.elapsed() >= STATE_EVERY) {
                    told = Some(tokio::time::Instant::now());
                    let mut s = state(&live);
                    s.active = now.active;
                    send(&mut ws, &FromServer::State(s)).await?;
                }
                all_values |= changed;
                all |= changed;
                let active = now.active;
                phase = Some(now);
                // A script server has no values and alarms of its own.
                if !active || live.screen.get().is_some() {
                    pending.clear();
                    transitions.clear();
                    continue;
                }
                let e = live.alarms.lock().map(|e| e.epoch()).ok();
                all |= std::mem::replace(&mut epoch, e) != e;
                if std::mem::take(&mut all_values) {
                    pending.clear();
                    send(&mut ws, &FromServer::Begin).await?;
                    let v = live.values.read().map(|v| v.clone()).unwrap_or_default();
                    send_values(&mut ws, v).await?;
                    send(&mut ws, &FromServer::Complete).await?;
                } else {
                    send_values(&mut ws, pending.drain()).await?;
                }
                if all || !transitions.is_empty() {
                    let full = std::mem::take(&mut all);
                    let items = if full {
                        all_alarms(&live)
                    } else {
                        let keys: HashSet<Key> = transitions
                            .iter()
                            .map(|t| (t.tag.clone(), t.alarm.clone()))
                            .collect();
                        live.alarms
                            .lock()
                            .map(|e| keys.into_iter().map(|k| item(&e, k)).collect())
                            .unwrap_or_default()
                    };
                    let transitions = std::mem::take(&mut transitions);
                    send(&mut ws, &FromServer::Alarms { full, items, transitions }).await?;
                }
            }
        }
    }
}

/// Carry a command out beside the stream: a PLC may take its time.
fn command(live: &Arc<Live>, r: Request, done: &mpsc::Sender<FromServer>) {
    let (live, done) = (live.clone(), done.clone());
    tokio::spawn(async move {
        let result = match r.what {
            // Never from two sides: until its next deployment this node runs them itself.
            Command::Write { by, .. } | Command::Procedure(crate::procedures::Call { by, .. })
                if by.starts_with("script:")
                    && live.scripts.read().is_ok_and(|s| !s.is_empty()) =>
            {
                Err(Refusal {
                    status: StatusCode::CONFLICT.as_u16(),
                    error: "this server still runs the scripts itself".into(),
                })
            }
            Command::ForgetScript { script } => match live.script_memory.forget(&script) {
                true => Ok(Done::ScriptForgotten),
                false => Err(Refusal::unavailable("this script does not run here")),
            },
            Command::Write { tag, text, by } => match live.write_text(&tag, &text, &by).await {
                Ok((old, _)) => Ok(Done::Written {
                    old: old.map(|v| Wire::new(tag.into(), Sample::good(v, chrono::Utc::now()))),
                }),
                Err(e) => Err(Refusal {
                    status: e.status().as_u16(),
                    error: e.to_string(),
                }),
            },
            Command::Procedure(mut call) => {
                let r = crate::procedures::run(&live, &mut call).await;
                r.map(Done::Ran).map_err(Refusal::from)
            }
            Command::Resend => return,
            Command::Alarms(c) => {
                if live.role.read().is_ok_and(|r| *r == "standby") {
                    Err(Refusal::unavailable(
                        crate::api::WriteError::Standby.to_string(),
                    ))
                } else {
                    Ok(Done::Alarms(crate::alarms::change(&live, &c)))
                }
            }
        };
        let _ = done.send(FromServer::Done { id: r.id, result }).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_the_way() {
        let t = chrono::Utc::now();
        let mut bad = Sample::good(Value::DInt(-5), t);
        bad.quality = skipper_core::Quality::Bad(skipper_core::BadReason::CommFailure);
        for s in [
            Sample::good(Value::Real(1.5), t),
            Sample::good(Value::Real(f32::INFINITY), t),
            Sample::good(Value::Real(f32::NEG_INFINITY), t),
            Sample::good(Value::String("B0001".into()), t),
            Sample::good(Value::Time(-3), t),
            Sample::good(Value::Bool(true), t),
            bad,
        ] {
            let text = serde_json::to_string(&Wire::new("TA1.Level".into(), s.clone()));
            let back: Wire = serde_json::from_str(&text.unwrap_or_default())
                .unwrap_or_else(|e| panic!("{s:?}: {e}"));
            assert_eq!(back.open(), ("TA1.Level".into(), s));
        }
        let nan = Wire::new("x".into(), Sample::good(Value::Real(f32::NAN), t));
        let text = serde_json::to_string(&nan).unwrap_or_default();
        let back = serde_json::from_str::<Wire>(&text).map(Wire::open);
        assert!(matches!(back, Ok((_, Sample { value: Some(Value::Real(x)), .. })) if x.is_nan()));
    }

    #[test]
    fn address_for_the_others() {
        let own = Some([192, 0, 2, 7].into());
        assert_eq!(reachable("0.0.0.0:8443", own), "192.0.2.7:8443");
        assert_eq!(reachable("192.0.2.9:8443", own), "192.0.2.9:8443");
        assert_eq!(reachable("0.0.0.0:80", None), "127.0.0.1:80");
        assert_eq!(
            reachable("[::]:8443", "2001:db8::1".parse().ok()),
            "[2001:db8::1]:8443"
        );
    }
}
