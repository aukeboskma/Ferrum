//! PLCs that are read over OPC UA: the certificate of Skipper, the stored passwords, and
//! the parts of the engineering screen to test a connection and pick tags from a server.
//!
//! | Route                             | What                                              |
//! |-----------------------------------|---------------------------------------------------|
//! | `GET /eng/opcua.js`               | That part of the engineering screen               |
//! | `POST /api/eng/opcua/test`        | What the server offers, and whether login works   |
//! | `POST /api/eng/opcua/browse`      | The nodes below one node                          |
//! | `GET /api/eng/opcua/certificate`  | Certificate of Skipper, to trust in the PLC       |
//!
//! Everything needs the `engineer` role and a configuration database. In a simulation
//! environment nothing here reaches a PLC.

use crate::api::ApiState;
use crate::drivers::Handle;
use crate::eng::engineer;
use crate::secrets::{is_encrypted, Secrets};
use anyhow::Context;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use skipper_driver::ScanGroup;
use skipper_model::opcua::{OpcUaSecurity, OpcUaSettings};
use skipper_model::{DeviceKind, TagAddress};
use skipper_opcua::browse::Browser;
use skipper_opcua::connect::discover;
use skipper_opcua::driver::UaAddress;
use skipper_opcua::{Identity, LinkSource, Security, UaConfig, UaDriver, UaLink};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OnceCell};
use tokio_postgres::Client;

type St = Arc<ApiState>;

/// One certificate for all servers of an installation: a standby that takes over must not
/// find that the PLC does not trust it.
const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE opcua_identity (
        only_row    boolean PRIMARY KEY DEFAULT true CHECK (only_row),
        certificate bytea NOT NULL,
        private_key text NOT NULL,
        made_at     timestamptz NOT NULL DEFAULT now()
    );
    COMMENT ON TABLE opcua_identity IS 'Certificate with which Skipper makes itself known to OPC UA servers';
    "#,
)];

/// Where the private key belongs, for [`crate::secrets`].
const KEY: &str = "opcua_identity.private_key";

/// The certificate of this installation; made at first use.
pub async fn identity(conn: &str, secrets: &Secrets) -> anyhow::Result<Arc<Identity>> {
    let mut c = skipper_historian::connect(conn).await?;
    crate::trendlib::migrate(&mut c, "opcua", 7_202_653, MIGRATIONS).await?;
    if let Some(i) = stored(&c, secrets).await? {
        return Ok(Arc::new(i));
    }
    let new = tokio::task::spawn_blocking(Identity::make).await?;
    let new = new.map_err(anyhow::Error::msg)?;
    let key = secrets.close(KEY, &hex(&new.key))?;
    // Another server may have been first; then its certificate counts.
    c.execute(
        "INSERT INTO opcua_identity (certificate, private_key) VALUES ($1, $2)
         ON CONFLICT (only_row) DO NOTHING",
        &[&new.certificate, &key],
    )
    .await?;
    let made = stored(&c, secrets).await?;
    made.context("no certificate in the database").map(Arc::new)
}

async fn stored(c: &Client, secrets: &Secrets) -> anyhow::Result<Option<Identity>> {
    let sql = "SELECT certificate, private_key FROM opcua_identity";
    let Some(r) = c.query_opt(sql, &[]).await? else {
        return Ok(None);
    };
    let key = secrets.open(KEY, r.get(1)).context("private key")?;
    Ok(Some(Identity {
        certificate: r.get(0),
        key: unhex(&key).context("private key: damaged")?,
    }))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u8>> = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    let digits = digits.filter(|d| d.len() % 2 == 0)?;
    Some(digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect())
}

/// A password is for one server and one user: with another address it cannot be read, so
/// nobody can have it sent to a server of their own.
fn place(s: &OpcUaSettings) -> String {
    format!("opcua:{}:{}", s.address.trim(), s.user.trim())
}

/// Encrypt a new password before the settings are saved.
pub fn protect(s: &mut OpcUaSettings, secrets: &Secrets) -> Result<(), String> {
    s.address = s.address.trim().to_string();
    s.user = s.user.trim().to_string();
    if s.user.is_empty() {
        s.password.clear();
    }
    if is_encrypted(&s.password) {
        return secrets.open(&place(s), &s.password).map(drop).map_err(|_| {
            "type the password again: the stored one is for another address or user".into()
        });
    }
    let closed = secrets.close(&place(s), &s.password);
    s.password = closed.map_err(|e| e.to_string())?;
    Ok(())
}

/// The settings as the driver wants them. What is wrong with them becomes the reason that
/// the PLC is not connected, so that it does not stop the other PLCs.
pub fn link(
    s: &OpcUaSettings,
    secrets: &Secrets,
    identity: Result<Arc<Identity>, String>,
) -> UaLink {
    let mut l = UaLink::new(s.address.trim());
    l.security = match s.security {
        OpcUaSecurity::Encrypt => Security::Encrypt,
        OpcUaSecurity::Sign => Security::Sign,
        OpcUaSecurity::None => Security::None,
    };
    l.server_certificate = s.server_certificate.clone();
    if !s.user.trim().is_empty() {
        match secrets.open(&place(s), &s.password) {
            Ok(p) => l.user = Some((s.user.trim().to_string(), p)),
            Err(e) => l.problem = Some(format!("password: {e}")),
        }
    }
    match identity {
        Ok(i) => l.identity = Some(i),
        Err(e) if l.security != Security::None => {
            l.problem = Some(format!("certificate of Skipper: {e}"));
        }
        Err(_) => {}
    }
    l
}

/// What the drivers of this process need besides the settings of their device.
struct Own {
    conn: String,
    secrets: Secrets,
    identity: OnceCell<Arc<Identity>>,
}

static OWN: OnceLock<Own> = OnceLock::new();

/// Once, before the first driver starts.
pub fn configure(conn: String, secrets: Secrets) {
    let _ = OWN.set(Own {
        conn,
        secrets,
        identity: OnceCell::new(),
    });
}

async fn complete(s: &OpcUaSettings) -> UaLink {
    let Some(own) = OWN.get() else {
        let none = Err("no configuration database".to_string());
        return link(s, &Secrets::default(), none);
    };
    let get = || identity(&own.conn, &own.secrets);
    // Without security there is no need for a certificate.
    let identity = match s.security {
        OpcUaSecurity::None => Err("not needed".to_string()),
        _ => own
            .identity
            .get_or_try_init(get)
            .await
            .cloned()
            .map_err(|e| format!("{e:#}")),
    };
    link(s, &own.secrets, identity)
}

pub fn own_address(a: &TagAddress) -> Option<UaAddress> {
    match a {
        TagAddress::OpcUa(a) => Some(UaAddress {
            node: a.node.clone(),
            data_type: a.data_type,
        }),
        _ => None,
    }
}

pub fn spawn(name: &str, s: &OpcUaSettings, groups: Vec<ScanGroup<UaAddress>>) -> Handle {
    let s = Arc::new(s.clone());
    let source: LinkSource = Arc::new(move || {
        let s = s.clone();
        Box::pin(async move { complete(&s).await })
    });
    let mut c = UaConfig::with_source(name, source);
    c.groups = groups;
    Handle::new(UaDriver::spawn(c), own_address)
}

/// [`protect`] for everything an engineer saves.
pub fn protect_all(changes: &mut skipper_config::Changes, secrets: &Secrets) -> Vec<String> {
    let mut errors = Vec::new();
    for d in &mut changes.devices {
        if let DeviceKind::OpcUa(s) = &mut d.kind {
            if let Err(e) = protect(s, secrets) {
                errors.push(format!("PLC `{}`: {e}", d.name));
            }
        }
    }
    errors
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/eng/opcua.js", get(js))
        .route("/api/eng/opcua/test", post(test))
        .route("/api/eng/opcua/browse", post(browse))
        .route("/api/eng/opcua/certificate", get(certificate))
}

async fn js() -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (kind, include_str!("../web/eng-opcua.js")).into_response()
}

fn error(status: StatusCode, e: impl std::fmt::Display) -> Response {
    (status, Json(json!({ "errors": [e.to_string()] }))).into_response()
}

async fn own_identity(st: &ApiState) -> Result<Arc<Identity>, String> {
    let conn = st.config_conn.as_ref();
    let conn = conn.ok_or("no configuration database ([config_db])")?;
    let i = identity(conn, &st.secrets).await;
    i.map_err(|e| format!("{e:#}"))
}

/// The settings on the screen, saved or not.
async fn link_for(
    st: &ApiState,
    headers: &HeaderMap,
    s: &OpcUaSettings,
) -> Result<UaLink, Response> {
    engineer(st, headers)?;
    if st.live.simulation {
        let e = "a simulation environment never reaches a PLC";
        let body = json!({ "errors": [e], "code": "simulation" });
        return Err((StatusCode::CONFLICT, Json(body)).into_response());
    }
    Ok(link(s, &st.secrets, own_identity(st).await))
}

async fn test(State(st): State<St>, headers: HeaderMap, Json(s): Json<OpcUaSettings>) -> Response {
    let link = match link_for(&st, &headers, &s).await {
        Ok(l) => l,
        Err(r) => return r,
    };
    let start = Instant::now();
    let failed = |e: skipper_opcua::ConnectError, offer| {
        Json(json!({ "ok": false, "code": e.code(), "error": e.to_string(), "offer": offer }))
            .into_response()
    };
    let offer = match discover(&link).await {
        Ok(o) => o,
        Err(e) => return failed(e, None),
    };
    match Browser::open(&link).await {
        Ok(b) => {
            b.close().await;
            let ms = start.elapsed().as_millis() as u64;
            Json(json!({
                "ok": true, "ms": ms, "offer": offer, "key": st.secrets.has_key(),
            }))
            .into_response()
        }
        Err(e) => failed(e, Some(offer)),
    }
}

#[derive(Deserialize)]
struct BrowseReq {
    settings: OpcUaSettings,
    /// Address of a node; none: the top.
    #[serde(default)]
    at: Option<String>,
}

/// The session of the last one who browsed. Setting up a secure session takes a PLC a
/// second or more, too long for every folder that is opened.
struct Open {
    link: UaLink,
    browser: Arc<Browser>,
    used: Instant,
}

static OPEN: Mutex<Option<Open>> = Mutex::const_new(None);
const IDLE: Duration = Duration::from_secs(60);

async fn browser(link: UaLink) -> Result<Arc<Browser>, skipper_opcua::ConnectError> {
    let mut open = OPEN.lock().await;
    if let Some(o) = open.as_mut().filter(|o| o.link == link) {
        o.used = Instant::now();
        return Ok(o.browser.clone());
    }
    close(&mut open).await;
    let browser = Arc::new(Browser::open(&link).await?);
    *open = Some(Open {
        link,
        browser: browser.clone(),
        used: Instant::now(),
    });
    // A PLC has few sessions: give it back when nobody looks any more.
    let mine = Arc::downgrade(&browser);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(IDLE / 4).await;
            let mut open = OPEN.lock().await;
            match open.as_ref() {
                Some(o) if std::ptr::eq(Arc::as_ptr(&o.browser), mine.as_ptr()) => {
                    if o.used.elapsed() > IDLE {
                        return close(&mut open).await;
                    }
                }
                _ => return,
            }
        }
    });
    Ok(browser)
}

async fn close(open: &mut Option<Open>) {
    if let Some(o) = open.take() {
        o.browser.close().await;
    }
}

async fn browse(State(st): State<St>, headers: HeaderMap, Json(req): Json<BrowseReq>) -> Response {
    let link = match link_for(&st, &headers, &req.settings).await {
        Ok(l) => l,
        Err(r) => return r,
    };
    let mut again = true;
    loop {
        let b = match browser(link.clone()).await {
            Ok(b) => b,
            Err(e) => {
                let body = json!({ "errors": [e.to_string()], "code": e.code() });
                return (StatusCode::BAD_GATEWAY, Json(body)).into_response();
            }
        };
        match b.children(req.at.as_deref()).await {
            Ok(page) => return Json(page).into_response(),
            // The PLC may have closed the session since the last time.
            Err(_) if again => {
                again = false;
                close(&mut *OPEN.lock().await).await;
            }
            Err(e) => return error(StatusCode::BAD_GATEWAY, e),
        }
    }
}

async fn certificate(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = engineer(&st, &headers) {
        return r;
    }
    match own_identity(&st).await {
        Ok(i) => (
            [
                (header::CONTENT_TYPE, "application/pkix-cert"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"skipper-opcua.cer\"",
                ),
            ],
            i.certificate.clone(),
        )
            .into_response(),
        Err(e) => error(StatusCode::SERVICE_UNAVAILABLE, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> OpcUaSettings {
        OpcUaSettings {
            address: "192.168.0.10".into(),
            user: "skipper".into(),
            password: "s3cret".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_password_stays_with_its_server() {
        let secrets = Secrets::from_text(&"k".repeat(40)).expect("key");
        let mut s = settings();
        protect(&mut s, &secrets).expect("protect");
        assert!(is_encrypted(&s.password));
        let l = link(&s, &secrets, Err("none".into()));
        assert_eq!(l.user, Some(("skipper".into(), "s3cret".into())));
        // Saving it again changes nothing.
        let once = s.clone();
        protect(&mut s, &secrets).expect("again");
        assert_eq!(s, once);

        for change in [
            |s: &mut OpcUaSettings| s.address = "192.168.0.66".into(),
            |s: &mut OpcUaSettings| s.user = "other".into(),
        ] {
            let mut moved = s.clone();
            change(&mut moved);
            assert!(protect(&mut moved.clone(), &secrets).is_err());
            let l = link(&moved, &secrets, Err("none".into()));
            assert!(l.user.is_none() && l.problem.is_some());
        }
        s.user = " ".into();
        protect(&mut s, &secrets).expect("no user");
        assert_eq!(s.password, "");
    }

    #[test]
    fn hexadecimal() {
        assert_eq!(unhex(&hex(&[0, 1, 0xfe])), Some(vec![0, 1, 0xfe]));
        assert_eq!(unhex("0"), None);
        assert_eq!(unhex("zz"), None);
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn one_certificate_and_nothing_from_a_simulation() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let admin = skipper_historian::connect(&conn).await.expect("connect");
        let fresh = "DROP SCHEMA IF EXISTS t_opcua CASCADE; CREATE SCHEMA t_opcua";
        admin.batch_execute(fresh).await.expect("schema");
        let conn = format!("{conn} options='-c search_path=t_opcua'");
        let secrets = Secrets::from_text(&"k".repeat(40)).expect("key");
        // Two servers that start at the same time.
        let (a, b) = tokio::join!(identity(&conn, &secrets), identity(&conn, &secrets));
        assert_eq!(a.expect("first"), b.expect("second"));
        let row = admin
            .query_one("SELECT private_key FROM t_opcua.opcua_identity", &[])
            .await
            .expect("row");
        assert!(is_encrypted(row.get(0)));

        let mut st = crate::test_support::state(conn.clone());
        let s = Arc::get_mut(&mut st).expect("one owner");
        s.live = crate::api::Live::new(true);
        let store = skipper_config::ConfigStore::connect(&conn).await;
        s.config = Some(Arc::new(store.expect("store")));
        s.config_conn = Some(conn);
        let engineer = crate::test_support::headers("engineer");
        let r = test(State(st.clone()), engineer.clone(), Json(settings())).await;
        assert_eq!(r.status(), StatusCode::CONFLICT);
        let req = BrowseReq {
            settings: settings(),
            at: None,
        };
        let r = browse(State(st.clone()), engineer, Json(req)).await;
        assert_eq!(r.status(), StatusCode::CONFLICT);
        let viewer = crate::test_support::headers("viewer");
        let r = test(State(st), viewer, Json(settings())).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
    }
}
