//! The program of the Windows client, handed out to the workstations.
//!
//! | Route                      | Role     | What                                                 |
//! |----------------------------|----------|------------------------------------------------------|
//! | `GET /api/client`          | none     | Version, SHA-256 and size of the program, or `null`  |
//! | `GET /api/client/program`  | none     | The program itself                                   |
//! | `PUT /api/client`          | engineer | Put a program ready; asks the password again; audited |
//! | `DELETE /api/client`       | engineer | Do not hand it out any more; audited                 |
//!
//! A client that differs from this program takes it over (`apps/skipper-client/src/update.rs`),
//! so putting an older one here goes back to it. No internet is needed: an engineer brings the
//! file. The two `GET`s need no login because a client also updates before anybody logs in;
//! the program holds no secrets.
//!
//! What is here runs on every operator PC. That is why a session alone is not enough to put it
//! here: a script in a display could use the session of an engineer, but not their password.

use crate::api::{require, ApiState};
use crate::auth::Role;
use crate::stations::{connect, internal};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

type St = Arc<ApiState>;

const MAX_PROGRAM: usize = 48 * 1024 * 1024;
/// In front of the version inside the program (`apps/skipper-client/src/version.rs`).
const MARK: &[u8] = b"skipper-client-version:";
/// Every client asks each minute; the database is read at most this often.
const FRESH: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Program {
    version: String,
    sha256: String,
    size: i64,
}

static CACHE: Mutex<Option<(Instant, Option<Program>)>> = Mutex::const_new(None);

pub fn routes() -> Router<St> {
    Router::new()
        .route("/api/client", get(current).put(save).delete(remove))
        .route("/api/client/program", get(program))
        // Base64 makes it a third larger.
        .layer(DefaultBodyLimit::max(MAX_PROGRAM / 3 * 4 + 4096))
}

/// The version in a client program; an error for anything else.
fn check(program: &[u8]) -> Result<String, &'static str> {
    if program.len() > MAX_PROGRAM {
        return Err("this file is too large for the Skipper client");
    }
    // The text in front may be in the program more than once.
    let version = program
        .windows(MARK.len())
        .enumerate()
        .filter(|(_, w)| program.starts_with(b"MZ") && *w == MARK)
        .find_map(|(i, _)| {
            let rest = &program[i + MARK.len()..];
            let end = rest.iter().take(64).position(|b| *b == 0)?;
            let v = std::str::from_utf8(&rest[..end]).ok()?;
            (!v.is_empty() && v.chars().all(|c| c.is_ascii_graphic())).then_some(v)
        });
    version
        .map(str::to_string)
        .ok_or("this is not a skipper-client.exe that can update itself")
}

async fn current(State(st): State<St>) -> Response {
    if st.config_conn.is_none() {
        return Json(None::<Program>).into_response();
    }
    let mut cache = CACHE.lock().await;
    if let Some((at, p)) = &*cache {
        if at.elapsed() < FRESH {
            return Json(p).into_response();
        }
    }
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let row = c
        .query_opt("SELECT version, sha256, size FROM client_program", &[])
        .await;
    match row {
        Ok(r) => {
            let p = r.map(|r| Program {
                version: r.get(0),
                sha256: r.get(1),
                size: r.get(2),
            });
            *cache = Some((Instant::now(), p.clone()));
            Json(p).into_response()
        }
        Err(e) => internal(e),
    }
}

async fn program(State(st): State<St>) -> Response {
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c.query_opt("SELECT program FROM client_program", &[]).await {
        Ok(Some(r)) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"skipper-client.exe\"",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            r.get::<_, Vec<u8>>(0),
        )
            .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "no client program").into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    password: String,
    /// Base64.
    program: String,
}

async fn save(State(st): State<St>, headers: HeaderMap, Json(up): Json<Upload>) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    match crate::operate::password(&st, &me, &up.password).await {
        Ok((who, _)) if who == me => {}
        Ok(_) => return (StatusCode::FORBIDDEN, "wrong password").into_response(),
        Err(e) => {
            st.audit
                .record(AuditEvent::new(Category::Security, "client_program_save", me).failed(&e.1))
                .await;
            return (e.0, e.1).into_response();
        }
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&up.program) else {
        return (StatusCode::BAD_REQUEST, "not base64").into_response();
    };
    let version = match check(&bytes) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let new = Program {
        version,
        sha256: Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        size: i64::try_from(bytes.len()).unwrap_or_default(),
    };
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(e) = c
        .execute(
            "INSERT INTO client_program (one, version, sha256, size, program, changed_by, changed_at)
             VALUES (true, $1, $2, $3, $4, $5, now())
             ON CONFLICT (one) DO UPDATE SET version = $1, sha256 = $2, size = $3, program = $4,
                 changed_by = $5, changed_at = now()",
            &[&new.version, &new.sha256, &new.size, &bytes, &me],
        )
        .await
    {
        return internal(e);
    }
    *CACHE.lock().await = None;
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "client_program_save", me)
                .object("client_program")
                .change(None, Some(json!(new))),
        )
        .await;
    Json(new).into_response()
}

async fn remove(State(st): State<St>, headers: HeaderMap) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(e) = c.execute("DELETE FROM client_program", &[]).await {
        return internal(e);
    }
    *CACHE.lock().await = None;
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "client_program_delete", me)
                .object("client_program"),
        )
        .await;
    Json(json!({ "ok": true })).into_response()
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn only_a_client_with_its_version() {
        let exe = |v: &[u8]| [b"MZ\0\0 code ", v, b" more"].concat();
        assert_eq!(
            check(&exe(b"skipper-client-version:0.1.0+r512.gabcdef0\0")).as_deref(),
            Ok("0.1.0+r512.gabcdef0")
        );
        for bad in [
            &b"skipper-client-version:1\0"[..],
            b"",
            b"MZ",
            &exe(b""),
            &exe(b"skipper-client-version:\0"),
            &exe(b"skipper-client-version:a b\0"),
            b"MZskipper-client-version:1",
        ] {
            assert!(check(bad).is_err());
        }
    }
}
