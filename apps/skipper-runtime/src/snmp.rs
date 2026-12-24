//! Switches, UPSes and other devices that are read over SNMP: the stored passwords,
//! starting the driver, the state of every device for the system monitoring, and the part of
//! the engineering screen to look into a device.
//!
//! | Route                       | What                                                    |
//! |-----------------------------|---------------------------------------------------------|
//! | `GET /eng/snmp.js`          | That part of the engineering screen                     |
//! | `POST /api/eng/snmp/read`   | What the device is, its ports or battery                |
//! | `POST /api/eng/snmp/walk`   | The objects below one number, for picking tags          |
//! | `GET /system-network.js`    | Switches and UPSes on the page System                   |
//!
//! Reading needs the `engineer` role and a configuration database. In a simulation
//! environment nothing here reaches a device.

use crate::api::ApiState;
use crate::drivers::Handle;
use crate::eng::engineer;
use crate::secrets::{is_encrypted, Secrets};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use skipper_driver::ScanGroup;
use skipper_model::DeviceKind;
use skipper_snmp::address::parse_oid;
use skipper_snmp::health::{found, Probe};
use skipper_snmp::settings::{Privacy, Version};
use skipper_snmp::{
    names, DriverConfig, Health, Session, SnmpAddress, SnmpDriver, SnmpError, SnmpSettings,
};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;
use tokio::sync::watch;

type St = Arc<ApiState>;

/// Objects in one answer to the screen.
const MAX_FOUND: usize = 3000;
/// A question from the screen never takes longer than this.
const LONGEST: Duration = Duration::from_secs(40);

/// The key for the passwords, for the drivers of this process.
static SECRETS: OnceLock<Secrets> = OnceLock::new();
/// The devices this process reads.
static DEVICES: RwLock<BTreeMap<String, watch::Receiver<Health>>> = RwLock::new(BTreeMap::new());

/// Once, before the first driver starts.
pub fn configure(secrets: Secrets) {
    let _ = SECRETS.set(secrets);
}

// --- passwords -----------------------------------------------------------------------

/// A password is for one device and one user: with another address it cannot be read, so
/// nobody can have it sent to a device of their own.
fn place(s: &SnmpSettings, field: &str) -> String {
    format!("snmp:{field}:{}:{}", s.address.trim(), s.user.trim())
}

/// The fields that are stored encrypted.
fn fields(s: &mut SnmpSettings) -> [(&'static str, &mut String); 3] {
    [
        ("community", &mut s.community),
        ("password", &mut s.password),
        ("privacy", &mut s.privacy_password),
    ]
}

/// The settings with readable passwords, as the driver wants them.
fn open(s: &SnmpSettings, secrets: &Secrets) -> Result<SnmpSettings, String> {
    let mut out = s.clone();
    for (name, value) in fields(&mut out) {
        *value = secrets
            .open(&place(s, name), value)
            .map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(out)
}

/// Check the settings and encrypt new passwords before they are saved.
fn protect(s: &mut SnmpSettings, secrets: &Secrets) -> Result<(), String> {
    s.address = s.address.trim().to_string();
    s.user = s.user.trim().to_string();
    // What this version does not use is not kept.
    if s.version == Version::V3 {
        s.community.clear();
        if s.privacy == Privacy::None {
            s.privacy_password.clear();
        }
    } else {
        s.user.clear();
        s.password.clear();
        s.privacy_password.clear();
    }
    let plain = open(s, secrets).map_err(|_| {
        "type the community or passwords again: the stored ones are for another address or user"
            .to_string()
    })?;
    plain.check()?;
    let of = s.clone();
    for (name, value) in fields(s) {
        if !is_encrypted(value) {
            *value = secrets
                .close(&place(&of, name), value)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// [`protect`] for everything an engineer saves.
// The error is the answer to the request, as elsewhere in the API.
#[allow(clippy::result_large_err)]
pub fn protect_all(
    changes: &mut skipper_config::Changes,
    secrets: &Secrets,
) -> Result<(), Response> {
    let mut errors = Vec::new();
    for d in &mut changes.devices {
        if let DeviceKind::Snmp(s) = &mut d.kind {
            if let Err(e) = protect(s, secrets) {
                errors.push(format!("`{}`: {e}", d.name));
            }
        }
    }
    if errors.is_empty() {
        return Ok(());
    }
    let body = Json(json!({ "errors": errors }));
    Err((StatusCode::UNPROCESSABLE_ENTITY, body).into_response())
}

// --- drivers and their state -----------------------------------------------------------

pub fn spawn(name: &str, s: &SnmpSettings, groups: Vec<ScanGroup<SnmpAddress>>) -> Handle {
    let opened = open(s, SECRETS.get().unwrap_or(&Secrets::default()));
    let mut c = DriverConfig::new(name, s.clone());
    match opened {
        Ok(s) => c.settings = s,
        // The reason that it is not read, so that it does not stop the other devices.
        Err(e) => c.problem = Some(e),
    }
    c.groups = groups;
    let driver = SnmpDriver::spawn(c);
    if let Ok(mut d) = DEVICES.write() {
        d.insert(name.to_string(), driver.health());
    }
    Handle::new(driver, |a| a.snmp().cloned())
}

/// The state of every device this process reads now.
pub fn states() -> BTreeMap<String, Health> {
    let Ok(mut d) = DEVICES.write() else {
        return BTreeMap::new();
    };
    // The driver has stopped: this server is standby, or the device is gone from the model.
    d.retain(|_, h| h.has_changed().is_ok());
    d.iter()
        .map(|(n, h)| (n.clone(), h.borrow().clone()))
        .collect()
}

/// Whether the system monitoring follows this device here, and not as a PLC.
pub fn follows(name: &str) -> bool {
    DEVICES.read().is_ok_and(|d| d.contains_key(name))
}

// --- engineering screen ------------------------------------------------------------------

pub fn routes() -> Router<St> {
    Router::new()
        .route(
            "/eng/snmp.js",
            get(|| js(include_str!("../web/eng-snmp.js"))),
        )
        .route(
            "/system-network.js",
            get(|| js(include_str!("../web/system-network.js"))),
        )
        .route("/api/eng/snmp/read", post(read))
        .route("/api/eng/snmp/walk", post(walk))
}

async fn js(code: &'static str) -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (kind, code).into_response()
}

fn failed(status: StatusCode, code: &str, text: String) -> Response {
    (status, Json(json!({ "errors": [text], "code": code }))).into_response()
}

/// Connect with the settings as on the screen, saved or not.
#[allow(clippy::result_large_err)]
async fn connect(
    st: &ApiState,
    headers: &HeaderMap,
    settings: &SnmpSettings,
) -> Result<(Session, SnmpSettings), Response> {
    engineer(st, headers)?;
    if st.live.simulation {
        let e = "a simulation environment never reaches a device";
        return Err(failed(StatusCode::CONFLICT, "simulation", e.into()));
    }
    let settings = open(settings, &st.secrets).map_err(|e| refuse(&SnmpError::Settings(e)))?;
    let session = Session::connect(&settings).await.map_err(|e| refuse(&e))?;
    Ok((session, settings))
}

fn refuse(e: &SnmpError) -> Response {
    failed(StatusCode::BAD_GATEWAY, e.code(), e.to_string())
}

/// An answer in time, or the message that there is none.
async fn in_time(work: impl std::future::Future<Output = Result<Response, Response>>) -> Response {
    match tokio::time::timeout(LONGEST, work).await {
        Ok(r) => r.unwrap_or_else(|r| r),
        Err(_) => failed(
            StatusCode::GATEWAY_TIMEOUT,
            "slow",
            "the device needs too long".into(),
        ),
    }
}

#[derive(Deserialize)]
struct ReadReq {
    settings: SnmpSettings,
}

async fn read(State(st): State<St>, headers: HeaderMap, Json(req): Json<ReadReq>) -> Response {
    in_time(async {
        let (mut session, settings) = connect(&st, &headers, &req.settings).await?;
        let mut probe = Probe::new(settings);
        probe.read(&mut session).await.map_err(|e| refuse(&e))?;
        let key = st.secrets.has_key();
        Ok(Json(json!({ "health": probe.health, "key": key })).into_response())
    })
    .await
}

#[derive(Deserialize)]
struct WalkReq {
    settings: SnmpSettings,
    /// A number (OID) or a name of a standard table.
    root: String,
}

async fn walk(State(st): State<St>, headers: HeaderMap, Json(req): Json<WalkReq>) -> Response {
    in_time(async {
        let (mut session, _) = connect(&st, &headers, &req.settings).await?;
        let root = req.root.trim();
        let root = parse_oid(names::number(root).unwrap_or(root)).ok_or_else(|| {
            let e = format!("`{root}` is not a number such as 1.3.6.1.2.1");
            failed(StatusCode::UNPROCESSABLE_ENTITY, "root", e)
        })?;
        let list = found(&mut session, &root, MAX_FOUND)
            .await
            .map_err(|e| refuse(&e))?;
        let more = list.len() >= MAX_FOUND;
        Ok(Json(json!({ "objects": list, "more": more })).into_response())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> SnmpSettings {
        let mut s = SnmpSettings::new("192.0.2.40");
        s.version = Version::V3;
        s.user = "skipper".into();
        s.password = "login-password".into();
        s.privacy_password = "other-password".into();
        s.community = "left over".into();
        s
    }

    #[test]
    fn passwords_stay_with_their_device() {
        let secrets = Secrets::from_text(&"k".repeat(40)).expect("key");
        let mut s = settings();
        protect(&mut s, &secrets).expect("protect");
        assert!(is_encrypted(&s.password) && is_encrypted(&s.privacy_password));
        assert_eq!(s.community, "", "not used in version 3");
        assert_eq!(open(&s, &secrets).expect("open").password, "login-password");
        // Saving it again changes nothing.
        let once = s.clone();
        protect(&mut s, &secrets).expect("again");
        assert_eq!(s, once);

        s.address = "192.0.2.66".into();
        assert!(protect(&mut s.clone(), &secrets).is_err());
        assert!(open(&s, &secrets).is_err());
        // One password in the place of the other.
        let mut s = once;
        s.password.clone_from(&s.privacy_password);
        assert!(open(&s, &secrets).is_err());
        let mut s = settings();
        s.password = "short".into();
        assert!(protect(&mut s, &secrets).is_err());
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn looking_into_a_device_is_for_engineers_and_not_from_a_simulation() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let admin = skipper_historian::connect(&conn).await.expect("connect");
        let fresh = "DROP SCHEMA IF EXISTS t_snmp CASCADE; CREATE SCHEMA t_snmp";
        admin.batch_execute(fresh).await.expect("schema");
        let conn = format!("{conn} options='-c search_path=t_snmp'");
        let mut st = crate::test_support::state(conn.clone());
        let s = Arc::get_mut(&mut st).expect("one owner");
        s.live = crate::api::Live::new(true);
        let store = skipper_config::ConfigStore::connect(&conn).await;
        s.config = Some(Arc::new(store.expect("store")));
        for (role, status) in [
            ("engineer", StatusCode::CONFLICT),
            ("viewer", StatusCode::FORBIDDEN),
        ] {
            let headers = crate::test_support::headers(role);
            let settings = settings();
            let r = read(
                State(st.clone()),
                headers.clone(),
                Json(ReadReq {
                    settings: settings.clone(),
                }),
            );
            assert_eq!(r.await.status(), status);
            let root = "1.3.6.1".into();
            let r = walk(State(st.clone()), headers, Json(WalkReq { settings, root }));
            assert_eq!(r.await.status(), status);
        }
    }
}
