//! The connections of a screen server to the servers of the nodes.

use super::{Call, Screen, ServerId};
use crate::api::Live;
use crate::link::{Done, FromServer, Refusal, Request, PROTOCOL, SILENCE, TOKEN_HEADER};
use anyhow::{bail, Context, Result};
use axum::http::Uri;
use futures_util::{SinkExt, StreamExt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use skipper_config::nodes::Server;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};

const CONNECT_WAIT: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(1);
/// A list with tens of thousands of alarms is one message.
const MAX_MESSAGE: usize = 256 * 1024 * 1024;

struct Connection {
    /// Used for the next attempt: after a restart a server has another secret.
    target: Arc<RwLock<Server>>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
pub struct Connections(BTreeMap<ServerId, Connection>);

impl Connections {
    /// Keep a connection to each of these servers, and to no others.
    pub fn follow(&mut self, servers: Vec<Server>, live: &Arc<Live>, screen: &Arc<Screen>) {
        let mut old = std::mem::take(&mut self.0);
        for s in servers {
            let id = (s.node.clone(), s.name.clone());
            let c = match old.remove(&id) {
                Some(c) => {
                    if let Ok(mut t) = c.target.write() {
                        *t = s;
                    }
                    c
                }
                None => {
                    let target = Arc::new(RwLock::new(s));
                    let task = keep(id.clone(), target.clone(), live.clone(), screen.clone());
                    Connection {
                        target,
                        task: tokio::spawn(task),
                    }
                }
            };
            self.0.insert(id, c);
        }
        for (id, c) in old {
            c.task.abort();
            screen.disconnected(live, &id, String::new());
            if let Ok(mut s) = screen.servers.write() {
                s.remove(&id);
            }
        }
    }
}

async fn keep(id: ServerId, target: Arc<RwLock<Server>>, live: Arc<Live>, screen: Arc<Screen>) {
    let mut last = String::new();
    loop {
        let Ok(server) = target.read().map(|t| t.clone()) else {
            return;
        };
        let e = match tokio::time::timeout(CONNECT_WAIT, connect(&server)).await {
            Ok(Ok(ws)) => {
                info!(node = %id.0, server = %id.1, url = %server.url, "connected to server");
                last.clear();
                match receive(&id, ws, &live, &screen).await {
                    Ok(()) => "the server closed the connection".to_string(),
                    Err(e) => format!("{e:#}"),
                }
            }
            Ok(Err(e)) => format!("{e:#}"),
            Err(_) => "no answer".to_string(),
        };
        if e != last {
            warn!(node = %id.0, server = %id.1, url = %server.url, error = %e, "no connection to server; will keep trying");
            last.clone_from(&e);
        }
        screen.disconnected(&live, &id, e);
        tokio::time::sleep(RETRY).await;
    }
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}
type Socket = tokio_tungstenite::WebSocketStream<Box<dyn Stream>>;

async fn connect(s: &Server) -> Result<Socket> {
    let url: Uri = s.url.parse().context("address of the server")?;
    let host = url.host().context("address of the server has no host")?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let tls = url.scheme_str() == Some("https");
    let port = url.port_u16().unwrap_or(if tls { 443 } else { 80 });
    let tcp = TcpStream::connect((bare, port)).await?;
    tcp.set_nodelay(true)?;
    let stream: Box<dyn Stream> = if tls {
        let pem = s
            .cert
            .as_deref()
            .context("the certificate of the server is unknown")?;
        let der = crate::tls::first_pem_block(pem).context("certificate of the server")?;
        let name = ServerName::try_from(bare.to_string())?;
        Box::new(pinned(der)?.connect(name, tcp).await?)
    } else {
        Box::new(tcp)
    };
    let scheme = if tls { "wss" } else { "ws" };
    let mut req = format!("{scheme}://{host}:{port}/api/link/ws").into_client_request()?;
    req.headers_mut().insert(TOKEN_HEADER, s.token.parse()?);
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let (ws, _) = tokio_tungstenite::client_async_with_config(req, stream, Some(limits)).await?;
    Ok(ws)
}

fn pinned(der: Vec<u8>) -> Result<tokio_rustls::TlsConnector> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned {
            der: der.into(),
            provider,
        }))
        .with_no_client_auth();
    Ok(Arc::new(config).into())
}

/// Accepts exactly the certificate that the server itself put in the configuration
/// database. Stricter than a CA, and it works for self-signed certificates.
#[derive(Debug)]
struct Pinned {
    der: CertificateDer<'static>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if *end_entity == self.der {
            return Ok(ServerCertVerified::assertion());
        }
        Err(CertificateError::ApplicationVerificationFailure.into())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        rustls::crypto::verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Take over what the server sends until the connection ends.
async fn receive(id: &ServerId, mut ws: Socket, live: &Live, screen: &Screen) -> Result<()> {
    let from = Arc::new(id.clone());
    let (calls, mut called) = mpsc::channel::<Call>(256);
    // Dropping these tells the callers that there will be no answer.
    let mut waiting: HashMap<u64, oneshot::Sender<Result<Done, Refusal>>> = HashMap::new();
    let mut next = 0;
    // The tags of a complete list, while it comes in.
    let mut seen: Option<HashSet<Arc<str>>> = None;
    let mut calls = Some(calls);
    loop {
        let m = tokio::select! {
            Some((what, answer)) = called.recv() => {
                next += 1;
                waiting.retain(|_, w| !w.is_closed());
                waiting.insert(next, answer);
                let text = serde_json::to_string(&Request { id: next, what })?;
                ws.send(Message::text(text)).await?;
                continue;
            }
            m = tokio::time::timeout(SILENCE, ws.next()) => m.context("the server is silent")?,
        };
        let text = match m {
            None | Some(Ok(Message::Close(_))) => return Ok(()),
            Some(Ok(Message::Text(t))) => t,
            Some(Ok(_)) => continue,
            Some(Err(e)) => return Err(e.into()),
        };
        match serde_json::from_str::<FromServer>(&text).context("message not understood")? {
            FromServer::Hello {
                protocol,
                version,
                simulation,
            } => {
                if protocol != PROTOCOL {
                    bail!("the server has version {version}, which this screen server does not understand: update both");
                }
                if simulation != live.simulation {
                    bail!("one of the two is a simulation and the other is not");
                }
                if let Some(c) = calls.take() {
                    screen.connected(id, c);
                }
            }
            _ if calls.is_some() => bail!("the server did not introduce itself"),
            FromServer::State(s) => screen.state(live, id, s),
            FromServer::Values { v } => {
                if let Some(s) = &mut seen {
                    s.extend(v.iter().map(|w| w.tag.clone()));
                }
                screen.values(live, &from, v);
            }
            FromServer::Begin => seen = Some(HashSet::new()),
            FromServer::Complete => screen.values_gone(live, id, seen.take().as_ref()),
            FromServer::Alarms {
                full,
                items,
                transitions,
            } => screen.alarms(live, &id.0, full, items, transitions),
            FromServer::Done { id, result } => {
                if let Some(w) = waiting.remove(&id) {
                    let _ = w.send(result);
                }
            }
        }
    }
}
