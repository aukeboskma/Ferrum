//! From an address and settings to a session.
//!
//! The certificate of the server is the anchor: an engineer approves it once, by its
//! thumbprint, and from then on Skipper talks to that server only. Certificates of PLCs are
//! nearly always self-signed and often made for another address, so its names and dates say
//! little and are not checked.

use crate::identity::{thumbprint, Identity, APPLICATION_URI};
use opcua::client::{Client, ClientBuilder, IdentityToken, Session};
use opcua::crypto::{
    ApplicationCertificateKind, CertificateStore, CertificateStoreConfig,
    CertificateValidationContext, SecurityPolicy, X509,
};
use opcua::types::{
    AttributeId, DataValue, EndpointDescription, Error as UaError, MessageSecurityMode, NodeId,
    ReadValueId, StatusCode, TimestampsToReturn, UserTokenType, VariableId, Variant,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::task::JoinHandle;

const DEFAULT_PORT: u16 = 4840;
/// Nodes per request when the server names no limit.
const DEFAULT_BATCH: usize = 1000;
/// How often the session is checked when nothing is read, and how long a server keeps a
/// session of which the connection was lost.
const KEEP_ALIVE: Duration = Duration::from_secs(5);
const SESSION_TIMEOUT_MS: u32 = 30_000;

/// Protection of the traffic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    /// Signed and encrypted.
    #[default]
    Encrypt,
    /// Signed: readable for others on the network, but not changeable.
    Sign,
    None,
}

impl Security {
    fn mode(self) -> MessageSecurityMode {
        match self {
            Security::Encrypt => MessageSecurityMode::SignAndEncrypt,
            Security::Sign => MessageSecurityMode::Sign,
            Security::None => MessageSecurityMode::None,
        }
    }

    pub(crate) fn of(mode: MessageSecurityMode) -> Option<Security> {
        match mode {
            MessageSecurityMode::SignAndEncrypt => Some(Security::Encrypt),
            MessageSecurityMode::Sign => Some(Security::Sign),
            MessageSecurityMode::None => Some(Security::None),
            _ => None,
        }
    }
}

impl fmt::Display for Security {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Security::Encrypt => "signed and encrypted",
            Security::Sign => "signed",
            Security::None => "without security",
        })
    }
}

/// How to reach one server.
#[derive(Clone, PartialEq, Eq)]
pub struct UaLink {
    /// `192.168.0.10`, `plc:4840` or `opc.tcp://plc:4840/path`.
    pub address: String,
    pub security: Security,
    /// User name and password; `None`: anonymous.
    pub user: Option<(String, String)>,
    /// Thumbprint of the approved server certificate.
    pub server_certificate: Option<String>,
    /// Needed for everything except [`Security::None`].
    pub identity: Option<Arc<Identity>>,
    /// Longest wait for an answer.
    pub timeout: Duration,
    /// The settings cannot be used, and why; the driver only reports it.
    pub problem: Option<String>,
}

impl UaLink {
    pub fn new(address: impl Into<String>) -> UaLink {
        UaLink {
            address: address.into(),
            security: Security::None,
            user: None,
            server_certificate: None,
            identity: None,
            timeout: Duration::from_secs(5),
            problem: None,
        }
    }
}

// Without the password.
impl fmt::Debug for UaLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UaLink")
            .field("address", &self.address)
            .field("security", &self.security)
            .field("user", &self.user.as_ref().map(|u| &u.0))
            .field("server_certificate", &self.server_certificate)
            .field("identity", &self.identity)
            .field("problem", &self.problem)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConnectError {
    #[error("`{0}` is not an OPC UA address, such as 192.168.0.10 or opc.tcp://plc:4840")]
    Address(String),
    #[error("{address} cannot be reached: {reason}")]
    Unreachable { address: String, reason: String },
    #[error("the server offers no connection {wanted}{}; it offers: {offered}", if *.user { " with a user name" } else { " without a user name" })]
    Endpoint {
        wanted: Security,
        user: bool,
        offered: String,
    },
    #[error("the certificate of the server is not approved yet (thumbprint {0}); test the connection on the engineering screen and approve it")]
    NotApproved(String),
    #[error("the server shows another certificate than the approved one (thumbprint {0}); if it was replaced on purpose, approve the new certificate on the engineering screen")]
    Changed(String),
    #[error("a user name needs a connection that is signed or encrypted, or the password can be read on the network; a certificate protects it")]
    PasswordInClear,
    #[error("no certificate for Skipper itself: {0}")]
    Identity(String),
    #[error("password authentication failed: the server refuses the user name or the password")]
    Login,
    #[error("the server does not trust the certificate of Skipper; add it to the trusted clients of the PLC")]
    NotTrusted,
    #[error("the server refuses the connection: {0}")]
    Refused(String),
    #[error("timed out: the server does not answer")]
    Timeout,
    #[error("{0}")]
    Settings(String),
}

impl ConnectError {
    /// Short name, so that a screen can explain it in the language of the user.
    pub fn code(&self) -> &'static str {
        match self {
            ConnectError::Address(_) => "address",
            ConnectError::Unreachable { .. } => "unreachable",
            ConnectError::Endpoint { .. } => "endpoint",
            ConnectError::NotApproved(_) => "not_approved",
            ConnectError::Changed(_) => "changed",
            ConnectError::PasswordInClear => "password_in_clear",
            ConnectError::Identity(_) => "identity",
            ConnectError::Login => "login",
            ConnectError::NotTrusted => "not_trusted",
            ConnectError::Refused(_) => "refused",
            ConnectError::Timeout => "timeout",
            ConnectError::Settings(_) => "settings",
        }
    }
}

/// What a server offers, for the engineering screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offer {
    pub endpoints: Vec<OfferedEndpoint>,
    pub certificate: Option<ServerCertificate>,
    /// Name the server gives itself.
    pub server: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OfferedEndpoint {
    pub security: Security,
    pub policy: String,
    /// Out of date policies are never used.
    pub usable: bool,
    pub anonymous: bool,
    pub user_name: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerCertificate {
    pub thumbprint: String,
    pub subject: String,
    pub not_after: Option<chrono::DateTime<chrono::Utc>>,
}

/// An open session.
pub(crate) struct Connection {
    pub session: Arc<Session>,
    /// Ends when the connection is lost.
    pub task: JoinHandle<StatusCode>,
    pub namespaces: Vec<String>,
    pub limits: Limits,
    pub timeout: Duration,
}

/// Nodes per request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub read: usize,
    pub write: usize,
    pub register: usize,
    pub browse: usize,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `opc.tcp://host:port/path` for what an engineer types.
pub fn url(address: &str) -> Result<String, ConnectError> {
    let wrong = || ConnectError::Address(address.to_string());
    let a = address.trim();
    let rest = match a.split_once("://") {
        Some(("opc.tcp", rest)) => rest,
        Some(_) => return Err(wrong()),
        None => a,
    };
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, String::new()),
    };
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '@') {
        return Err(wrong());
    }
    // The last colon of [::1] is part of the address.
    let port = host.rsplit_once(':').filter(|(_, p)| !p.contains(']'));
    let host = match port {
        Some((h, p)) if !h.is_empty() && p.parse::<u16>().is_ok_and(|p| p > 0) => host.to_string(),
        Some(_) => return Err(wrong()),
        None => format!("{host}:{DEFAULT_PORT}"),
    };
    Ok(format!("opc.tcp://{host}{path}"))
}

fn host_port(url: &str) -> &str {
    let rest = url.strip_prefix("opc.tcp://").unwrap_or(url);
    rest.split('/').next().unwrap_or(rest)
}

/// A client for one connection. `approved`: thumbprint of the only certificate to accept.
fn client(link: &UaLink, approved: Option<String>) -> Result<Client, ConnectError> {
    let config = ClientBuilder::new()
        .application_name("Skipper")
        .application_uri(APPLICATION_URI)
        .product_uri("urn:skipper")
        .session_name("Skipper")
        .request_timeout(link.timeout)
        .session_timeout(SESSION_TIMEOUT_MS)
        .keep_alive_interval(KEEP_ALIVE)
        .max_failed_keep_alive_count(1)
        // The driver connects again itself, and says why it could not.
        .session_retry_limit(0)
        .recreate_subscriptions(false)
        // Large enough for a full batch of strings.
        .max_message_size(64 * 1024 * 1024)
        .max_array_length(100_000)
        .into_config();
    let check = move |c: &X509, _: &CertificateValidationContext<'_>| {
        let shown = c.to_der().map(|d| thumbprint(&d)).unwrap_or_default();
        if approved.as_ref() == Some(&shown) {
            Ok(())
        } else {
            Err(UaError::new(
                StatusCode::BadCertificateUntrusted,
                "not the approved certificate",
            ))
        }
    };
    let store = CertificateStore::new_in_memory(
        CertificateStoreConfig::default().certificate_validator(Arc::new(check)),
    );
    if let Some(i) = &link.identity {
        let (cert, key) = i.pair().map_err(ConnectError::Identity)?;
        store
            .set_own_key_pair(ApplicationCertificateKind::RSA, cert, key)
            .map_err(ConnectError::Identity)?;
    }
    Ok(Client::new_with_certificate_store(config, store))
}

async fn endpoints(
    client: &Client,
    url: &str,
    timeout: Duration,
) -> Result<Vec<EndpointDescription>, ConnectError> {
    let ask = client.get_server_endpoints_from_url(url);
    let error = match tokio::time::timeout(timeout * 2, ask).await {
        Ok(Ok(e)) => return Ok(e),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "timed out".to_string(),
    };
    // The library does not say why; a plain connection does.
    let address = host_port(url).to_string();
    let probe = tokio::time::timeout(timeout, tokio::net::TcpStream::connect(&address)).await;
    let reason = match probe {
        Ok(Ok(_)) => format!("something listens there, but it is not an OPC UA server ({error})"),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "timed out".to_string(),
    };
    Err(ConnectError::Unreachable { address, reason })
}

fn policy(e: &EndpointDescription) -> SecurityPolicy {
    SecurityPolicy::from_uri(e.security_policy_uri.as_ref())
}

fn usable(e: &EndpointDescription) -> bool {
    let p = policy(e);
    if e.security_mode == MessageSecurityMode::None {
        return p == SecurityPolicy::None;
    }
    p != SecurityPolicy::None && p.is_supported() && !p.is_deprecated()
}

fn takes(e: &EndpointDescription, token: UserTokenType) -> bool {
    let tokens = e.user_identity_tokens.as_deref().unwrap_or_default();
    // No list at all means anonymous.
    tokens.iter().any(|t| t.token_type == token)
        || (tokens.is_empty() && token == UserTokenType::Anonymous)
}

fn certificate(e: &EndpointDescription) -> Option<ServerCertificate> {
    let der = e
        .server_certificate
        .value
        .as_ref()
        .filter(|d| !d.is_empty())?;
    let cert = X509::from_der(der).ok()?;
    Some(ServerCertificate {
        thumbprint: thumbprint(der),
        subject: cert.subject_name(),
        not_after: cert.not_after().ok(),
    })
}

/// Ask a server what it offers. Needs no login and no approval.
pub async fn discover(link: &UaLink) -> Result<Offer, ConnectError> {
    let url = url(&link.address)?;
    let list = endpoints(&client(link, None)?, &url, link.timeout).await?;
    let mut offered: Vec<OfferedEndpoint> = Vec::new();
    for e in &list {
        let Some(security) = Security::of(e.security_mode) else {
            continue;
        };
        let o = OfferedEndpoint {
            security,
            policy: policy(e).to_string(),
            usable: usable(e),
            anonymous: takes(e, UserTokenType::Anonymous),
            user_name: takes(e, UserTokenType::UserName),
        };
        if !offered.contains(&o) {
            offered.push(o);
        }
    }
    Ok(Offer {
        endpoints: offered,
        certificate: list.iter().find_map(certificate),
        server: list
            .first()
            .map(|e| e.server.application_name.text.as_ref().to_string())
            .unwrap_or_default(),
    })
}

/// Pick the endpoint and check it against the settings.
fn choose(
    link: &UaLink,
    list: &[EndpointDescription],
) -> Result<EndpointDescription, ConnectError> {
    let token = match link.user {
        Some(_) => UserTokenType::UserName,
        None => UserTokenType::Anonymous,
    };
    let fits = |e: &&EndpointDescription| {
        e.security_mode == link.security.mode() && usable(e) && takes(e, token)
    };
    let best = list.iter().filter(fits).max_by_key(|e| e.security_level);
    let Some(e) = best else {
        let mut offered: Vec<String> = Vec::new();
        for e in list.iter().filter(|e| usable(e)) {
            let Some(s) = Security::of(e.security_mode) else {
                continue;
            };
            for (t, how) in [
                (UserTokenType::Anonymous, "without a user name"),
                (UserTokenType::UserName, "with a user name"),
            ] {
                let text = format!("{s} {how}");
                if takes(e, t) && !offered.contains(&text) {
                    offered.push(text);
                }
            }
        }
        return Err(ConnectError::Endpoint {
            wanted: link.security,
            user: link.user.is_some(),
            offered: if offered.is_empty() {
                "nothing usable".into()
            } else {
                offered.join(", ")
            },
        });
    };
    if link.security != Security::None {
        let der = e.server_certificate.value.as_ref();
        let shown = der.map(|d| thumbprint(d)).unwrap_or_default();
        match &link.server_certificate {
            None => return Err(ConnectError::NotApproved(shown)),
            Some(t) if !t.eq_ignore_ascii_case(&shown) => return Err(ConnectError::Changed(shown)),
            Some(_) => {}
        }
    }
    Ok(e.clone())
}

fn refused(code: StatusCode) -> ConnectError {
    match code {
        StatusCode::BadIdentityTokenRejected
        | StatusCode::BadIdentityTokenInvalid
        | StatusCode::BadUserAccessDenied => ConnectError::Login,
        StatusCode::BadSecurityChecksFailed
        | StatusCode::BadCertificateUntrusted
        | StatusCode::BadCertificateInvalid
        | StatusCode::BadCertificateUriInvalid
        | StatusCode::BadCertificateTimeInvalid
        | StatusCode::BadCertificateUseNotAllowed => ConnectError::NotTrusted,
        StatusCode::BadTimeout => ConnectError::Timeout,
        _ => ConnectError::Refused(code.to_string()),
    }
}

/// Connect, log in and learn what the server can take.
pub(crate) async fn connect(link: &UaLink) -> Result<Connection, ConnectError> {
    if let Some(p) = &link.problem {
        return Err(ConnectError::Settings(p.clone()));
    }
    let url = url(&link.address)?;
    if link.user.is_some() && link.security == Security::None {
        return Err(ConnectError::PasswordInClear);
    }
    if link.security != Security::None && link.identity.is_none() {
        return Err(ConnectError::Identity("none was made".into()));
    }
    let approved = link.server_certificate.as_ref().map(|t| t.to_lowercase());
    let mut client = client(link, approved)?;
    let list = endpoints(&client, &url, link.timeout).await?;
    let mut endpoint = choose(link, &list)?;
    // A server often names itself in a way that means nothing on this side of a router.
    let own = endpoint.endpoint_url.as_ref().to_string();
    let path = own
        .strip_prefix("opc.tcp://")
        .and_then(|r| r.split_once('/'))
        .map(|(_, p)| format!("/{p}"))
        .unwrap_or_default();
    endpoint.endpoint_url = format!("opc.tcp://{}{path}", host_port(&url)).into();
    let token = match &link.user {
        Some((user, password)) => IdentityToken::UserName(user.clone(), password.as_str().into()),
        None => IdentityToken::Anonymous,
    };
    let (session, events) = client
        .connect_to_endpoint_directly(endpoint, token)
        .map_err(|e| refused(e.status()))?;
    let mut c = Connection {
        session: session.clone(),
        task: events.spawn(),
        namespaces: Vec::new(),
        limits: Limits {
            read: DEFAULT_BATCH,
            write: DEFAULT_BATCH,
            register: DEFAULT_BATCH,
            browse: 100,
        },
        timeout: link.timeout,
    };
    tokio::select! {
        r = tokio::time::timeout(link.timeout * 3, session.wait_for_connection()) => match r {
            Ok(true) => {}
            Ok(false) => {
                let code = (&mut c.task).await.unwrap_or(StatusCode::BadUnexpectedError);
                return Err(refused(code));
            }
            Err(_) => return Err(ConnectError::Timeout),
        },
    }
    c.learn().await.map_err(|e| refused(e.status()))?;
    Ok(c)
}

impl Connection {
    /// Read the names of the namespaces and the limits of the server.
    async fn learn(&mut self) -> Result<(), UaError> {
        let ids = [
            VariableId::Server_NamespaceArray,
            VariableId::Server_ServerCapabilities_OperationLimits_MaxNodesPerRead,
            VariableId::Server_ServerCapabilities_OperationLimits_MaxNodesPerWrite,
            VariableId::Server_ServerCapabilities_OperationLimits_MaxNodesPerRegisterNodes,
            VariableId::Server_ServerCapabilities_OperationLimits_MaxNodesPerBrowse,
        ];
        let nodes: Vec<NodeId> = ids.iter().map(|v| NodeId::from(*v)).collect();
        let values = self.read_values(&nodes).await?;
        if let Some(Some(Variant::Array(a))) = values.first().map(|v| &v.value) {
            self.namespaces = a
                .values
                .iter()
                .map(|v| match v {
                    Variant::String(s) => s.as_ref().to_string(),
                    _ => String::new(),
                })
                .collect();
        }
        let limit = |n: usize, default: usize| match values.get(n).and_then(|v| v.value.as_ref()) {
            // Zero is no limit.
            Some(Variant::UInt32(x)) if *x > 0 => (*x as usize).min(default),
            _ => default,
        };
        self.limits = Limits {
            read: limit(1, self.limits.read),
            write: limit(2, self.limits.write),
            register: limit(3, self.limits.register),
            browse: limit(4, self.limits.browse),
        };
        Ok(())
    }

    pub async fn read_attributes(
        &self,
        nodes: &[NodeId],
        attribute: AttributeId,
    ) -> Result<Vec<DataValue>, UaError> {
        let items: Vec<ReadValueId> = nodes
            .iter()
            .map(|n| ReadValueId::new(n.clone(), attribute))
            .collect();
        let ask = self.session.read(&items, TimestampsToReturn::Neither, 0.0);
        let r = self.wait(ask).await?;
        if r.len() != nodes.len() {
            return Err(UaError::new(
                StatusCode::BadUnknownResponse,
                "another number of values than asked",
            ));
        }
        Ok(r)
    }

    /// At most [`Limits::read`] nodes.
    pub async fn read_values(&self, nodes: &[NodeId]) -> Result<Vec<DataValue>, UaError> {
        self.read_attributes(nodes, AttributeId::Value).await
    }

    /// The library has a limit of its own, but not in every state of the connection.
    pub async fn wait<T>(
        &self,
        f: impl std::future::Future<Output = Result<T, UaError>>,
    ) -> Result<T, UaError> {
        match tokio::time::timeout(self.timeout + Duration::from_secs(1), f).await {
            Ok(r) => r,
            Err(_) => Err(UaError::new(StatusCode::BadTimeout, "timed out")),
        }
    }

    /// Say goodbye, so that the server frees the session at once: a CPU has only a few.
    pub async fn close(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.session.disconnect()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (a, want) in [
            ("192.168.0.10", "opc.tcp://192.168.0.10:4840"),
            (" plc1:48010 ", "opc.tcp://plc1:48010"),
            ("opc.tcp://plc1", "opc.tcp://plc1:4840"),
            ("opc.tcp://plc1:4841/a/b", "opc.tcp://plc1:4841/a/b"),
            ("[::1]", "opc.tcp://[::1]:4840"),
            ("[::1]:5000", "opc.tcp://[::1]:5000"),
        ] {
            assert_eq!(url(a).as_deref(), Ok(want));
        }
        for a in [
            "",
            "http://plc1",
            "plc1:0",
            "plc1:x",
            "a b",
            ":4840",
            "opc.tcp://u@h",
        ] {
            assert!(url(a).is_err(), "{a}");
        }
    }

    #[test]
    fn debug_shows_no_password() {
        let mut l = UaLink::new("plc1");
        l.user = Some(("anna".into(), "s3cret".into()));
        let text = format!("{l:?}");
        assert!(text.contains("anna") && !text.contains("s3cret"));
    }
}
