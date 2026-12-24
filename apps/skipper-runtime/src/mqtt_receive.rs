//! Devices whose values arrive over MQTT: the stored passwords, starting the driver, and
//! the part of the engineering screen to listen to a broker and pick tags. (Publishing the
//! values of Skipper itself is in [`crate::mqtt`].)
//!
//! | Route                       | What                                            |
//! |-----------------------------|-------------------------------------------------|
//! | `GET /eng/mqtt.js`          | That part of the engineering screen             |
//! | `POST /api/eng/mqtt/listen` | What is published on a broker for a few seconds |
//!
//! Listening needs the `engineer` role and a configuration database. In a simulation
//! environment nothing here reaches a broker.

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
use skipper_model::mqtt::MqttSettings;
use skipper_model::{DeviceKind, TagAddress};
use skipper_mqtt::receive::connection::host_port;
use skipper_mqtt::receive::listen::listen;
use skipper_mqtt::receive::{MqttDriver, ReceiveConfig, ReceiveLink, Source};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

type St = Arc<ApiState>;

/// The key for the passwords, for the drivers of this process.
static SECRETS: OnceLock<Secrets> = OnceLock::new();

/// Once, before the first driver starts.
pub fn configure(secrets: Secrets) {
    let _ = SECRETS.set(secrets);
}

/// A password is for one broker and one user: with another address it cannot be read, so
/// nobody can have it sent to a broker of their own.
fn place(s: &MqttSettings) -> String {
    format!("mqtt:{}:{}", s.address.trim(), s.user.trim())
}

/// Check the settings and encrypt a new password before they are saved.
fn protect(s: &mut MqttSettings, secrets: &Secrets) -> Result<(), String> {
    s.address = s.address.trim().to_string();
    s.user = s.user.trim().to_string();
    host_port(&s.address, s.tls)?;
    if s.tls && !s.ca.trim().is_empty() {
        skipper_mqtt::tls_config(s.ca.as_bytes(), None).map_err(|e| e.0)?;
    }
    if s.user.is_empty() {
        s.password.clear();
    }
    if is_encrypted(&s.password) {
        return secrets.open(&place(s), &s.password).map(drop).map_err(|_| {
            "type the password again: the stored one is for another broker or user".into()
        });
    }
    let closed = secrets.close(&place(s), &s.password);
    s.password = closed.map_err(|e| e.to_string())?;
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
        if let DeviceKind::Mqtt(s) = &mut d.kind {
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

/// The settings as the driver wants them. A password that cannot be read becomes the reason
/// that there is no connection, so that it does not stop the other devices.
fn link(s: &MqttSettings, secrets: &Secrets) -> ReceiveLink {
    let mut l = ReceiveLink {
        address: s.address.clone(),
        tls: s.tls,
        ca: s.ca.clone(),
        silence: (s.silence_s > 0).then(|| Duration::from_secs(s.silence_s.into())),
        ..Default::default()
    };
    let user = s.user.trim();
    if !user.is_empty() {
        match secrets.open(&place(s), &s.password) {
            Ok(p) => l.user = Some((user.to_string(), p)),
            Err(e) => l.problem = Some(format!("password: {e}")),
        }
    }
    l
}

pub fn source(a: &TagAddress) -> Option<Source> {
    match a {
        TagAddress::Mqtt(a) => Some(Source {
            topic: a.topic.clone(),
            field: a.field.clone(),
            data_type: a.data_type,
        }),
        _ => None,
    }
}

pub fn spawn(name: &str, s: &MqttSettings, groups: Vec<ScanGroup<Source>>) -> Handle {
    let link = link(s, SECRETS.get().unwrap_or(&Secrets::default()));
    let mut c = ReceiveConfig::new(name, link);
    c.groups = groups;
    Handle::new(MqttDriver::spawn(c), source)
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/eng/mqtt.js", get(js))
        .route("/api/eng/mqtt/listen", post(heard))
}

async fn js() -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (kind, include_str!("../web/eng-mqtt.js")).into_response()
}

#[derive(Deserialize)]
struct ListenReq {
    /// As on the screen, saved or not.
    settings: MqttSettings,
    filter: String,
    seconds: u64,
}

async fn heard(State(st): State<St>, headers: HeaderMap, Json(req): Json<ListenReq>) -> Response {
    if let Err(r) = engineer(&st, &headers) {
        return r;
    }
    let failed = |status, code: &str, text: String| {
        (status, Json(json!({ "errors": [text], "code": code }))).into_response()
    };
    if st.live.simulation {
        let e = "a simulation environment never reaches a broker";
        return failed(StatusCode::CONFLICT, "simulation", e.into());
    }
    let filter = match req.filter.trim() {
        "" => "#",
        f => f,
    };
    let time = Duration::from_secs(req.seconds.clamp(1, 60));
    match listen(&link(&req.settings, &st.secrets), filter, time).await {
        Ok(h) => Json(json!({
            "topics": h.topics, "more": h.more, "key": st.secrets.has_key(),
        }))
        .into_response(),
        Err(e) => failed(StatusCode::BAD_GATEWAY, e.code, e.text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> MqttSettings {
        MqttSettings {
            address: "192.0.2.30".into(),
            user: "skipper".into(),
            password: "s3cret".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_password_stays_with_its_broker() {
        let secrets = Secrets::from_text(&"k".repeat(40)).expect("key");
        let mut s = settings();
        protect(&mut s, &secrets).expect("protect");
        assert!(is_encrypted(&s.password));
        assert_eq!(
            link(&s, &secrets).user,
            Some(("skipper".into(), "s3cret".into()))
        );
        // Saving it again changes nothing.
        let once = s.clone();
        protect(&mut s, &secrets).expect("again");
        assert_eq!(s, once);

        let mut moved = s.clone();
        moved.address = "192.0.2.66".into();
        assert!(protect(&mut moved.clone(), &secrets).is_err());
        let l = link(&moved, &secrets);
        assert!(l.user.is_none() && l.problem.is_some());

        s.address = "mqtt://192.0.2.30".into();
        assert!(protect(&mut s, &secrets).is_err(), "not a usable address");
        let mut s = settings();
        s.tls = true;
        s.ca = "no certificate".into();
        assert!(protect(&mut s, &secrets).is_err());
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise.
    #[tokio::test]
    async fn listening_is_for_engineers_and_not_from_a_simulation() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let admin = skipper_historian::connect(&conn).await.expect("connect");
        let fresh = "DROP SCHEMA IF EXISTS t_mqttin CASCADE; CREATE SCHEMA t_mqttin";
        admin.batch_execute(fresh).await.expect("schema");
        let conn = format!("{conn} options='-c search_path=t_mqttin'");
        let mut st = crate::test_support::state(conn.clone());
        let s = Arc::get_mut(&mut st).expect("one owner");
        s.live = crate::api::Live::new(true);
        let store = skipper_config::ConfigStore::connect(&conn).await;
        s.config = Some(Arc::new(store.expect("store")));
        let req = || {
            Json(ListenReq {
                settings: settings(),
                filter: "#".into(),
                seconds: 1,
            })
        };
        for (role, status) in [
            ("engineer", StatusCode::CONFLICT),
            ("viewer", StatusCode::FORBIDDEN),
        ] {
            let headers = crate::test_support::headers(role);
            assert_eq!(
                heard(State(st.clone()), headers, req()).await.status(),
                status
            );
        }
    }
}
