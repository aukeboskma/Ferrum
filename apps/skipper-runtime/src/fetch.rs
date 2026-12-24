//! Other software that is read over REST or SQL: the stored passwords, the driver, and
//! trying a request from the engineering screen.
//!
//! | Route                     | What                                                    |
//! |---------------------------|---------------------------------------------------------|
//! | `GET /eng/fetch.js`       | That part of the engineering screen                     |
//! | `POST /api/eng/fetch/try` | The answer to a request, with the settings on the screen |
//!
//! Everything needs the `engineer` role. In a simulation environment nothing here reaches
//! another system.

use crate::api::{ApiState, Live};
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
use skipper_audit::{AuditEvent, Category};
use skipper_driver::ScanGroup;
use skipper_fetch::{check_certificates, Client, Data, FetchConfig, FetchDriver};
use skipper_model::fetch::{FetchAddress, RestAuth, Source, SqlSettings, Tls};
use skipper_model::DeviceKind;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

type St = Arc<ApiState>;

static SECRETS: OnceLock<Secrets> = OnceLock::new();
static LIVE: OnceLock<Arc<Live>> = OnceLock::new();

/// Once, before the first driver starts.
pub fn configure(secrets: Secrets) {
    let _ = SECRETS.set(secrets);
}

/// Where the values in a request come from, and who wants to know the drivers.
pub fn connect(live: &Arc<Live>) {
    let _ = LIVE.set(live.clone());
}

/// A password is for one address, one login and one way to check who is at the other end:
/// with something else it cannot be read, so nobody can have it sent to a place of their own.
fn place(s: &Source) -> String {
    match s {
        Source::Rest(s) => format!(
            "rest:{}:{:?}:{}:{:?}:{}",
            s.address, s.auth, s.user, s.tls, s.ca_pem
        ),
        Source::Sql(s) => format!(
            "sql:{:?}:{}:{}:{:?}:{}",
            s.server, s.address, s.user, s.tls, s.ca_pem
        ),
    }
}

fn password(s: &mut Source) -> &mut String {
    match s {
        Source::Rest(s) => &mut s.password,
        Source::Sql(s) => &mut s.password,
    }
}

fn tidy(s: &mut Source) {
    let trim = |t: &mut String| *t = t.trim().to_string();
    let (address, user, ca) = match s {
        Source::Rest(s) => (&mut s.address, &mut s.user, &mut s.ca_pem),
        Source::Sql(s) => {
            trim(&mut s.database);
            (&mut s.address, &mut s.user, &mut s.ca_pem)
        }
    };
    [address, user, ca].into_iter().for_each(trim);
    // What is not used is not kept.
    if let Source::Rest(s) = s {
        if matches!(s.auth, RestAuth::None | RestAuth::Bearer) {
            s.user.clear();
        }
        if s.auth == RestAuth::None {
            s.password.clear();
        }
    }
}

/// Check the settings and encrypt a new password before they are saved.
pub fn protect(s: &mut Source, secrets: &Secrets) -> Result<(), String> {
    tidy(s);
    s.check()?;
    let (tls, ca) = match s {
        Source::Rest(s) => (s.tls, &s.ca_pem),
        Source::Sql(s) => (s.tls, &s.ca_pem),
    };
    if tls == Tls::Verify && !ca.is_empty() {
        check_certificates(ca)?;
    }
    let at = place(s);
    let p = password(s);
    if is_encrypted(p) {
        return secrets.open(&at, p).map(drop).map_err(|_| {
            "type the password again: the stored one is for another address, user or security"
                .into()
        });
    }
    *p = secrets.close(&at, p).map_err(|e| e.to_string())?;
    Ok(())
}

/// [`protect`] for everything an engineer saves.
pub fn protect_all(changes: &mut skipper_config::Changes, secrets: &Secrets) -> Vec<String> {
    let mut errors = Vec::new();
    for d in &mut changes.devices {
        let Some(mut s) = Source::of(&d.kind) else {
            continue;
        };
        match protect(&mut s, secrets) {
            Ok(()) => {
                d.kind = match s {
                    Source::Rest(s) => DeviceKind::Rest(s),
                    Source::Sql(s) => DeviceKind::Sql(s),
                }
            }
            Err(e) => errors.push(format!("`{}`: {e}", d.name)),
        }
    }
    errors
}

/// The settings with a readable password.
fn open(s: &Source, secrets: &Secrets) -> Result<Source, String> {
    let mut s = s.clone();
    tidy(&mut s);
    let at = place(&s);
    let p = password(&mut s);
    *p = secrets.open(&at, p).map_err(|e| format!("password: {e}"))?;
    Ok(s)
}

/// The settings of a database as they are stored, with a readable password.
pub fn readable(s: &SqlSettings) -> Result<SqlSettings, String> {
    let none = Secrets::default();
    match open(&Source::Sql(s.clone()), SECRETS.get().unwrap_or(&none))? {
        Source::Sql(s) => Ok(s),
        Source::Rest(_) => Err("not a database".into()),
    }
}

pub fn spawn(name: &str, s: &Source, groups: Vec<ScanGroup<FetchAddress>>) -> Handle {
    let none = Secrets::default();
    let source = open(s, SECRETS.get().unwrap_or(&none));
    let mut c = FetchConfig::new(name, source);
    c.groups = groups;
    c.values = Arc::new(|tag| LIVE.get()?.values.read().ok()?.get(tag).cloned());
    let driver = FetchDriver::spawn(c);
    if let Some(l) = LIVE.get() {
        l.procedures.attach(name, &driver);
    }
    Handle::new(driver, |a| a.fetch().cloned())
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/eng/fetch.js", get(js))
        .route("/api/eng/fetch/try", post(try_request))
}

async fn js() -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (kind, include_str!("../web/eng-fetch.js")).into_response()
}

#[derive(Deserialize)]
struct TryReq {
    /// The device as on the screen, saved or not.
    device: DeviceKind,
    /// The path or query of the request.
    text: String,
    /// It runs on command: whatever it changes is undone.
    #[serde(default)]
    run: bool,
    /// For `{me}`.
    #[serde(default)]
    object: Option<String>,
    /// As typed, for the names that have to be given.
    #[serde(default)]
    values: BTreeMap<String, String>,
}

async fn try_request(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<TryReq>,
) -> Response {
    let user = match engineer(&st, &headers) {
        Ok((u, _)) => u,
        Err(r) => return r,
    };
    let failed = |code: &str, error: String| {
        Json(json!({ "ok": false, "code": code, "error": error })).into_response()
    };
    if st.live.simulation {
        let e = "a simulation environment never reaches another system";
        let body = json!({ "errors": [e], "code": "simulation" });
        return (StatusCode::CONFLICT, Json(body)).into_response();
    }
    let Some(s) = Source::of(&req.device) else {
        return failed("settings", "this device has no requests".into());
    };
    let s = match open(&s, &st.secrets).and_then(|s| s.check().map(|()| s)) {
        Ok(s) => s,
        Err(e) => return failed("settings", e),
    };
    let sql = matches!(s, Source::Sql(_));
    let object = req.object.filter(|o| !o.is_empty());
    let text = crate::procedures::try_values(&st.live, &req.text, sql, object, &req.values);
    let text = match text {
        Ok(t) => t,
        Err(e) => return failed("settings", e),
    };
    let start = Instant::now();
    let result = match &s {
        Source::Sql(s) if req.run => {
            let r = skipper_fetch::run(s, &text, false).await;
            let e = AuditEvent::new(Category::Engineering, "try_procedure", user)
                .object(s.address.clone())
                .details(json!({ "text": req.text, "undone": true }));
            st.audit.record(e).await;
            r.map(Data::Table).map_err(|e| e.error)
        }
        _ => Client::new(&s).ask(&text).await,
    };
    match result {
        Ok(data) => {
            let ms = start.elapsed().as_millis() as u64;
            Json(json!({ "ok": true, "ms": ms, "data": data, "key": st.secrets.has_key() }))
                .into_response()
        }
        Err(e) => failed(e.fault.code(), e.text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_model::fetch::RestSettings;

    fn sql() -> SqlSettings {
        SqlSettings {
            address: "erp.example".into(),
            database: "erp".into(),
            user: "skipper".into(),
            password: "s3cret".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_password_stays_with_its_address() {
        let secrets = Secrets::from_text(&"k".repeat(40)).expect("key");
        let mut s = Source::Sql(sql());
        protect(&mut s, &secrets).expect("protect");
        assert!(is_encrypted(password(&mut s)));
        assert_eq!(open(&s, &secrets), Ok(Source::Sql(sql())));
        let once = s.clone();
        protect(&mut s, &secrets).expect("again");
        assert_eq!(s, once);
        let Source::Sql(stored) = s else {
            panic!("kind")
        };
        for change in [
            |s: &mut SqlSettings| s.address = "other.example".into(),
            |s: &mut SqlSettings| s.user = "sa".into(),
            |s: &mut SqlSettings| s.tls = Tls::Off,
            |s: &mut SqlSettings| s.ca_pem = "x".into(),
        ] {
            let mut moved = stored.clone();
            change(&mut moved);
            assert!(protect(&mut Source::Sql(moved.clone()), &secrets).is_err());
            assert!(open(&Source::Sql(moved), &secrets).is_err());
        }

        let rest = RestSettings {
            address: "https://lab.example".into(),
            auth: RestAuth::Bearer,
            user: "left over".into(),
            password: "t0ken".into(),
            ..Default::default()
        };
        let mut s = Source::Rest(rest);
        protect(&mut s, &secrets).expect("protect");
        let Source::Rest(mut stored) = s else {
            panic!("kind")
        };
        assert_eq!(stored.user, "");
        stored.address = "http://lab.example".into();
        assert!(protect(&mut Source::Rest(stored.clone()), &secrets).is_err());
        stored.auth = RestAuth::None;
        let mut s = Source::Rest(stored);
        protect(&mut s, &secrets).expect("without login");
        assert_eq!(password(&mut s), "");
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn nothing_from_a_simulation_or_for_a_viewer() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let admin = skipper_historian::connect(&conn).await.expect("connect");
        let fresh = "DROP SCHEMA IF EXISTS t_fetch CASCADE; CREATE SCHEMA t_fetch";
        admin.batch_execute(fresh).await.expect("schema");
        let conn = format!("{conn} options='-c search_path=t_fetch'");
        let store = Arc::new(
            skipper_config::ConfigStore::connect(&conn)
                .await
                .expect("store"),
        );
        for (user, simulation, status) in [
            ("viewer", false, StatusCode::FORBIDDEN),
            ("engineer", true, StatusCode::CONFLICT),
            ("engineer", false, StatusCode::OK),
        ] {
            let mut st = crate::test_support::state(conn.clone());
            let s = Arc::get_mut(&mut st).expect("one owner");
            s.live = crate::api::Live::new(simulation);
            s.config = Some(store.clone());
            let req = TryReq {
                device: DeviceKind::Rest(RestSettings {
                    address: "http://127.0.0.1:1".into(),
                    ..Default::default()
                }),
                text: "/".into(),
                run: false,
                object: None,
                values: Default::default(),
            };
            let headers = crate::test_support::headers(user);
            let r = try_request(State(st), headers, Json(req)).await;
            assert_eq!(r.status(), status, "{user} {simulation}");
            if status == StatusCode::OK {
                let b = crate::test_support::body(r).await;
                assert_eq!(
                    (&b["ok"], &b["code"]),
                    (&json!(false), &json!("unreachable"))
                );
            }
        }
    }
}
