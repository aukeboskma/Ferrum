//! `POST /api/write`: the one way an operator gives a command, from every screen.
//!
//! What is checked, in this order: the role (operator), whether the attribute can be written
//! here (a command that is meant for simulation only is refused in every other environment),
//! the right for its function ([`crate::rights`]), whether the value is an allowed command,
//! and the confirmation. [`crate::api::Live::write_text`] checks the first of these again,
//! because scripts write without passing here. Every attempt is audited, refused ones too.
//!
//! When a confirmation is missing the answer is 428 with `{"need": "confirm" | "password" |
//! "second"}`; the screen (`web/operate.js`) then asks for it and sends the command again.

use crate::api::{identify, plain, require, ApiState, WriteError};
use crate::auth::Role;
use crate::roles::{Access, Scope};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_core::Value;
use skipper_model::Confirm;
use std::sync::Arc;

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/api/write", post(write))
        .route(
            "/operate.js",
            get(|| script(include_str!("../web/operate.js"))),
        )
        .route(
            "/eng/operate.js",
            get(|| script(include_str!("../web/eng-operate.js"))),
        )
}

async fn script(js: &'static str) -> impl IntoResponse {
    (
        [
            (
                axum::http::header::CONTENT_TYPE,
                "text/javascript; charset=utf-8",
            ),
            (axum::http::header::CACHE_CONTROL, "no-cache"),
        ],
        js,
    )
}

#[derive(Deserialize)]
struct WriteReq {
    tag: String,
    value: serde_json::Value,
    #[serde(default)]
    comment: Option<String>,
    /// Where the operator gave the command, e.g. `faceplate Klep · display Ontvangst`.
    #[serde(default)]
    via: Option<String>,
    /// The operator confirmed in a dialog.
    #[serde(default)]
    confirmed: bool,
    /// The operator's own password, for [`Confirm::Password`] and [`Confirm::Second`].
    #[serde(default)]
    password: Option<String>,
    /// The second person, for [`Confirm::Second`].
    #[serde(default)]
    second: Option<Login>,
}

#[derive(Deserialize)]
struct Login {
    user: String,
    password: String,
}

/// Why a command is not sent.
pub(crate) struct Refused(pub(crate) StatusCode, pub(crate) String, Option<Confirm>);

impl Refused {
    fn new(status: StatusCode, msg: impl Into<String>) -> Refused {
        Refused(status, msg.into(), None)
    }

    fn need(level: Confirm) -> Refused {
        Refused(
            StatusCode::PRECONDITION_REQUIRED,
            "confirmation required".into(),
            Some(level),
        )
    }
}

impl From<WriteError> for Refused {
    fn from(e: WriteError) -> Refused {
        Refused::new(e.status(), e.to_string())
    }
}

/// Check a password, with the same lockout as logging in. Returns the name of the user,
/// which can differ from what was typed for a Windows account.
pub(crate) async fn password(
    st: &ApiState,
    typed: &str,
    password: &str,
) -> Result<(String, Role), Refused> {
    use crate::directory::{count_as, verify, Fail};
    let user = &count_as(st, typed);
    if st.sessions.locked(user).is_some() {
        return Err(Refused::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!("{user}: locked after too many wrong passwords"),
        ));
    }
    match verify(st, typed, password).await {
        Ok(who) => {
            st.sessions.succeeded(user);
            Ok(who)
        }
        Err(e @ (Fail::Unavailable(_) | Fail::Expired | Fail::NoRole)) => {
            Err(Refused::new(StatusCode::FORBIDDEN, format!("{user}: {e}")))
        }
        Err(Fail::Wrong) => {
            st.sessions.failed(user);
            Err(Refused::new(
                StatusCode::FORBIDDEN,
                format!("{user}: wrong password"),
            ))
        }
    }
}

/// How a user confirms.
#[derive(Default, Deserialize)]
pub(crate) struct Sign {
    #[serde(default)]
    confirmed: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    second: Option<Login>,
}

/// Why something is not allowed; `need`: only because this confirmation is missing.
pub(crate) struct NotAllowed {
    pub status: StatusCode,
    pub error: String,
    pub need: Option<Confirm>,
}

/// The right and the confirmation for something that is no tag. Returns the second person.
pub(crate) async fn authorize(
    st: &ApiState,
    user: &str,
    role: Role,
    function: &str,
    object: Option<&str>,
    level: Confirm,
    sign: Sign,
) -> Result<Option<String>, NotAllowed> {
    if let Some(o) = object.filter(|o| !Scope::of(st, user).operates(o)) {
        return Err(NotAllowed {
            status: StatusCode::FORBIDDEN,
            error: Scope::refusal(o),
            need: None,
        });
    }
    if !crate::rights::allowed(st, user, role, function) {
        return Err(NotAllowed {
            status: StatusCode::FORBIDDEN,
            error: format!("no right for `{function}`"),
            need: None,
        });
    }
    let req = WriteReq {
        tag: String::new(),
        value: serde_json::Value::Null,
        comment: None,
        via: None,
        confirmed: sign.confirmed,
        password: sign.password,
        second: sign.second,
    };
    let level = level.max(st.rights.confirm(function));
    let checked = confirmed(st, user, function, object, level, &req).await;
    checked.map_err(|Refused(status, error, need)| NotAllowed {
        status,
        error,
        need,
    })
}

/// The same check for other screens that ask for a password as a signature.
pub(crate) async fn signature(
    st: &ApiState,
    user: &str,
    pw: &str,
) -> Result<(), (StatusCode, String)> {
    password(st, user, pw)
        .await
        .map(|_| ())
        .map_err(|Refused(status, msg, _)| (status, msg))
}

/// Whether the confirmation `level` was given. Returns the second person, if any.
async fn confirmed(
    st: &ApiState,
    user: &str,
    function: &str,
    object: Option<&str>,
    level: Confirm,
    req: &WriteReq,
) -> Result<Option<String>, Refused> {
    if level >= Confirm::Confirm && !req.confirmed {
        return Err(Refused::need(level));
    }
    if level >= Confirm::Password {
        let p = req.password.as_deref().ok_or(Refused::need(level))?;
        password(st, user, p).await?;
    }
    if level < Confirm::Second {
        return Ok(None);
    }
    let second = req.second.as_ref().ok_or(Refused::need(level))?;
    // One person can write the own name in several ways, so compare what the check returns.
    let (name, role) = password(st, second.user.trim(), &second.password).await?;
    if name.eq_ignore_ascii_case(user) {
        return Err(Refused::new(
            StatusCode::FORBIDDEN,
            "the second person must be somebody else",
        ));
    }
    if !crate::rights::allowed(st, &name, role, function) {
        return Err(Refused::new(
            StatusCode::FORBIDDEN,
            format!("{name} has no right for `{function}`"),
        ));
    }
    if let Some(o) = object.filter(|o| !Scope::of(st, &name).operates(o)) {
        return Err(Refused::new(
            StatusCode::FORBIDDEN,
            format!("the role of {name} may not operate {o}"),
        ));
    }
    Ok(Some(name))
}

async fn write(State(st): State<St>, headers: HeaderMap, Json(req): Json<WriteReq>) -> Response {
    let user = match require(&st, &headers, Role::Operator) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let role = identify(&st, &headers).map_or(Role::Viewer, |x| x.1);
    let info = st
        .live
        .tags
        .read()
        .ok()
        .and_then(|t| t.get(&req.tag).cloned());
    let Some(info) = info else {
        return (StatusCode::NOT_FOUND, "unknown tag").into_response();
    };
    let places = st.live.alarm_feed.places();
    let object = places.object(&req.tag);
    let access = Scope::of(&st, &user).object(object);
    if access == Access::None {
        return (StatusCode::NOT_FOUND, "unknown tag").into_response();
    }
    let current = |tag: &str| -> Option<Value> {
        st.live
            .values
            .read()
            .ok()
            .and_then(|v| v.get(tag).and_then(|s| s.value.clone()))
    };
    let text = crate::scripts::value_text(&req.value);
    let function = info
        .function()
        .unwrap_or(skipper_model::operate::DEFAULT_FUNCTION);
    let operate = info.operate.as_ref();
    let mut details = json!({ "function": function });
    if let Some(v) = req.via.as_ref().filter(|v| !v.trim().is_empty()) {
        details["via"] = json!(v.chars().take(200).collect::<String>());
    }
    // The state before the command: a command bit itself is reset by the PLC.
    if let Some(s) = operate.and_then(|o| o.status.as_ref()) {
        let object = req.tag.rsplit_once('.').map_or("", |x| x.0);
        let old = current(&format!("{object}.{s}"));
        details["status"] = json!({ "attribute": s, "before": old.as_ref().map(plain) });
    }

    let mut level = Confirm::None;
    let mut checks = || -> Result<(), Refused> {
        st.live.may_write(&info)?;
        if access < Access::Operate {
            return Err(Refused::new(StatusCode::FORBIDDEN, Scope::refusal(object)));
        }
        if !crate::rights::allowed(&st, &user, role, function) {
            return Err(Refused::new(
                StatusCode::FORBIDDEN,
                format!("no right for `{function}`"),
            ));
        }
        let value = Value::parse_as(&text, info.data_type)
            .map_err(|e| Refused::new(StatusCode::BAD_REQUEST, e.to_string()))?;
        if let Some(o) = operate {
            let (l, command) = o
                .check(&value, info.data_type)
                .map_err(|e| Refused::new(StatusCode::BAD_REQUEST, e))?;
            level = l;
            if let Some(c) = command.filter(|c| !c.text.is_empty()) {
                details["command"] = json!(c.text);
            }
        }
        level = level.max(st.rights.confirm(function));
        Ok(())
    };
    let checked = match checks() {
        Ok(()) => confirmed(&st, &user, function, Some(object), level, &req).await,
        Err(e) => Err(e),
    };
    if level > Confirm::None {
        details["confirm"] = json!(level);
    }
    if let Ok(Some(second)) = &checked {
        details["second"] = json!(second);
    }
    let base = AuditEvent::new(Category::OperatorAction, "write", &user)
        .station(
            headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("web"),
        )
        .object(req.tag.clone())
        .attribute(info.address.clone())
        .change(current(&req.tag).as_ref().map(plain), Some(json!(text)))
        .details(details);
    let base = match &req.comment {
        Some(c) if !c.trim().is_empty() => base.comment(c.clone()),
        _ => base,
    };
    let refused = match checked {
        Err(e) => e,
        Ok(_) => match st.live.write_text(&req.tag, &text, &user).await {
            Ok((old, value)) => {
                st.audit
                    .record(base.change(old.as_ref().map(plain), Some(plain(&value))))
                    .await;
                return Json(json!({ "ok": true })).into_response();
            }
            Err(e) => e.into(),
        },
    };
    let Refused(status, msg, need) = refused;
    if let Some(level) = need {
        // Not an attempt yet: the screen asks and comes back.
        return (status, Json(json!({ "need": level, "error": msg }))).into_response();
    }
    st.audit.record(base.failed(&msg)).await;
    (status, msg).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Live, TagInfo};
    use crate::drivers::Handle;
    use base64::Engine;
    use skipper_core::DataType;
    use skipper_model::Operate;
    use skipper_s7::TagDef;
    use std::sync::Mutex;
    use std::time::Duration;

    const COMMAND: &str = "V100101.ManMain1";
    const PHASE: &str = "TA100100.Fill_C";

    struct Bench {
        st: St,
        driver: Handle,
        spool: Arc<Mutex<skipper_spool::Spool>>,
        dir: std::path::PathBuf,
    }

    fn ok<T, E: std::fmt::Display>(r: Result<T, E>) -> T {
        r.unwrap_or_else(|e| panic!("{e}"))
    }

    /// The operator API of an environment of this kind, with a PLC behind it.
    async fn bench(kind: &str) -> Bench {
        let user = |name: &str, role| crate::auth::User {
            name: name.into(),
            password_hash: ok(crate::auth::hash_password(&format!("{name}-geheim"))),
            role,
            language: None,
            custom_role: None,
        };
        let cfg: crate::config::Config = ok(toml::from_str(&format!(
            "[historian]\nconn = \"\"\n[environment]\nkind = \"{kind}\""
        )));
        let environments = crate::environments::Environments::new(&cfg);
        let live = Live::new(environments.simulation());
        let tags = [
            (COMMAND, "DB401.DBX1.3", "Open"),
            (PHASE, "DB1201.DBD4:DINT", "Fill_State"),
        ]
        .map(|(name, address, status)| {
            let operate = if name == PHASE {
                Operate::new("phase.command", Confirm::None)
                    .value(1 << 16, "Start", Confirm::Confirm)
                    .value(16 << 16, "Abort", Confirm::Password)
                    .value(64 << 16, "Stop", Confirm::Second)
            } else {
                Operate::new("valve.operate", Confirm::None)
            };
            TagInfo {
                name: name.into(),
                device: "PLC1".into(),
                address: address.into(),
                data_type: if name == PHASE {
                    DataType::DInt
                } else {
                    DataType::Bool
                },
                // Also where it is wrongly marked as writable, `sim_only` must stop it.
                writable: true,
                internal: false,
                sim_only: true,
                operate: Some(operate.status(status)),
                historize: false,
                publish: false,
                parameter: false,
                unit: None,
                description: String::new(),
                description_i18n: Default::default(),
                alarms: Vec::new(),
                role: None,
            }
        });
        // Every write that gets through ends up in the memory of this PLC.
        let defs = tags
            .iter()
            .map(|t| TagDef::new(&t.name, ok(t.address.parse())))
            .collect();
        let dcfg = crate::test_support::device(
            ([127, 0, 0, 1], 9).into(),
            Duration::from_millis(20),
            defs,
        );
        // Without the devices behind the commands: the bench looks at the bare values.
        let sim = Box::leak(Box::new(crate::simplc::Simulator::default()));
        let Some(driver) = crate::drivers::spawn(&dcfg, &[], Some(sim)).await else {
            panic!("no PLC")
        };
        let mut rx = driver.subscribe();
        live.install(tags.to_vec(), &[("PLC1".into(), driver.clone())], None);
        let l = live.clone();
        tokio::spawn(async move {
            while let Ok(b) = rx.recv().await {
                l.apply(b);
            }
        });
        static BENCHES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = BENCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("skipper-operate-{kind}-{}-{n}", std::process::id()));
        let Some(spool) = crate::storage::open_spool(Some(&dir), "audit", 1) else {
            panic!("no spool")
        };
        // The audit database is not there, so the events wait in the spool.
        let log = skipper_audit::AuditLog::lazy("host=127.0.0.1 port=1 user=x dbname=x");
        let st = Arc::new(ApiState {
            live: live.clone(),
            auth: crate::auth::Authenticator::new(vec![
                user("kijker", Role::Viewer),
                user("jan", Role::Operator),
                user("piet", Role::Operator),
                user("eva", Role::Engineer),
            ]),
            sessions: Arc::new(crate::session::Sessions::new(
                Duration::from_secs(60),
                Duration::from_secs(60),
                None,
                false,
            )),
            closed: None,
            engineering: None,
            rights: crate::rights::Rights::new(false),
            audit: crate::Audit::new(Some(Arc::new(log)), Some(spool.clone()), "test".into()),
            audit_log: None,
            historian_conn: String::new(),
            config: None,
            config_conn: None,
            node: "test".into(),
            deploy_node: "test".into(),
            link_token: None,
            i18n: Arc::new(ok(crate::i18n::Catalogs::load(&cfg.i18n))),
            secrets: Default::default(),
            mqtt_prefix: None,
            environments,
        });
        let b = Bench {
            st,
            driver,
            spool,
            dir,
        };
        for _ in 0..250 {
            if b.value(COMMAND).is_some() && b.value(PHASE).is_some() {
                return b;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the PLC does not answer")
    }

    impl Bench {
        fn value(&self, tag: &str) -> Option<Value> {
            let v = ok(self.st.live.values.read());
            v.get(tag).and_then(|s| s.value.clone())
        }

        async fn post(&self, user: &str, body: serde_json::Value) -> (StatusCode, String) {
            let mut h = HeaderMap::new();
            let login =
                base64::engine::general_purpose::STANDARD.encode(format!("{user}:{user}-geheim"));
            h.insert("authorization", ok(format!("Basic {login}").parse()));
            let r = write(
                State(self.st.clone()),
                h,
                Json(ok(serde_json::from_value(body))),
            )
            .await;
            let status = r.status();
            let b = ok(axum::body::to_bytes(r.into_body(), 10_000).await);
            (status, String::from_utf8_lossy(&b).into_owned())
        }

        fn audit(&self) -> Vec<serde_json::Value> {
            let mut s = ok(self.spool.lock());
            ok(s.peek::<serde_json::Value>(100)).0
        }

        async fn done(self) {
            self.driver.shutdown().await;
            // Last thing before the runtime stops: nothing reads the spool any more.
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Outside a simulation the command never reaches the PLC, whoever asks and however.
    async fn refused(kind: &str) {
        let b = bench(kind).await;
        assert!(!b.st.live.simulation);
        for user in ["jan", "eva"] {
            let (status, msg) = b
                    .post(
                        user,
                        json!({ "tag": COMMAND, "value": true, "confirmed": true, "password": format!("{user}-geheim") }),
                    )
                    .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{msg}");
            assert!(msg.contains("simulation"), "{msg}");
        }
        // Scripts do not pass the API, but they do pass here.
        let e = b.st.live.write_text(COMMAND, "true", "script").await;
        assert!(matches!(e, Err(WriteError::SimulationOnly)), "{e:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(b.value(COMMAND), Some(Value::Bool(false)));
        let events = b.audit();
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(events[0]["user"], "jan");
        assert_ne!(events[0]["outcome"], "success");
        b.done().await;
    }

    #[tokio::test]
    async fn refused_in_production() {
        refused("production").await;
    }

    #[tokio::test]
    async fn refused_in_a_test_environment() {
        refused("test").await;
    }

    #[tokio::test]
    async fn works_in_a_simulation_with_right_and_confirmation() {
        let b = bench("simulation").await;
        let (s, m) = b
            .post("kijker", json!({ "tag": COMMAND, "value": true }))
            .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{m}");
        let (s, m) = b
            .post("jan", json!({ "tag": COMMAND, "value": true }))
            .await;
        assert_eq!(s, StatusCode::OK, "{m}");

        let phase = |id: i32, more: serde_json::Value| {
            let mut v = json!({ "tag": PHASE, "value": id << 16 });
            if let (Some(v), Some(m)) = (v.as_object_mut(), more.as_object()) {
                v.extend(m.clone());
            }
            v
        };
        let need = |m: &str| ok(serde_json::from_str::<serde_json::Value>(m))["need"].clone();
        // Not a command of the list.
        let (s, m) = b.post("jan", phase(3, json!({ "confirmed": true }))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{m}");
        let (s, m) = b.post("jan", phase(1, json!({}))).await;
        assert_eq!((s.as_u16(), need(&m)), (428, json!("confirm")));
        let (s, m) = b.post("jan", phase(1, json!({ "confirmed": true }))).await;
        assert_eq!(s, StatusCode::OK, "{m}");
        // Own password.
        let (s, m) = b.post("jan", phase(16, json!({ "confirmed": true }))).await;
        assert_eq!((s.as_u16(), need(&m)), (428, json!("password")));
        let pw = |p: &str| json!({ "confirmed": true, "password": p });
        let (s, _) = b.post("jan", phase(16, pw("fout"))).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        let (s, m) = b.post("jan", phase(16, pw("jan-geheim"))).await;
        assert_eq!(s, StatusCode::OK, "{m}");
        // A second person: somebody else, with the right, and the own password too.
        let two = |u: &str| json!({ "confirmed": true, "password": "jan-geheim", "second": { "user": u, "password": format!("{u}-geheim") } });
        let (s, m) = b.post("jan", phase(64, pw("jan-geheim"))).await;
        assert_eq!((s.as_u16(), need(&m)), (428, json!("second")));
        for wrong in ["jan", "kijker", "niemand"] {
            let (s, m) = b.post("jan", phase(64, two(wrong))).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{wrong}: {m}");
        }
        let (s, m) = b.post("jan", phase(64, two("piet"))).await;
        assert_eq!(s, StatusCode::OK, "{m}");

        let events = b.audit();
        // Questions for a confirmation are not attempts; refusals are.
        assert_eq!(events.len(), 9, "{events:#?}");
        assert_eq!(events[0]["old_value"], json!(false));
        assert_eq!(events[0]["new_value"], json!(true));
        let last = &events[8]["details"];
        assert_eq!(last["command"], "Stop");
        assert_eq!(last["second"], "piet");
        assert_eq!(last["status"]["attribute"], "Fill_State");
        // No password in the audit trail.
        assert!(!json!(events).to_string().contains("geheim"));
        b.done().await;
    }

    /// A value for manual entry goes to a real PLC, within its limits; the rest stays closed.
    #[tokio::test]
    async fn manual_entry_in_production() {
        let b = bench("production").await;
        if let Some(t) = ok(b.st.live.tags.write()).get_mut(PHASE) {
            t.sim_only = false;
            let mut o = Operate::new("value.write", Confirm::None);
            o.entry = Some(skipper_model::Entry {
                min: Some(4.0),
                max: Some(9.0),
            });
            t.operate = Some(o);
        }
        let entry = |v: i32| json!({ "tag": PHASE, "value": v, "comment": "LAB-1" });
        let (s, m) = b.post("kijker", entry(5)).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{m}");
        let (s, m) = b.post("jan", entry(46)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{m}");
        assert!(m.contains("maximum"), "{m}");
        let (s, m) = b.post("jan", entry(5)).await;
        assert_eq!(s, StatusCode::OK, "{m}");
        let (s, m) = b
            .post("jan", json!({ "tag": COMMAND, "value": true }))
            .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{m}");
        for _ in 0..100 {
            if b.value(PHASE) == Some(Value::DInt(5)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(b.value(PHASE), Some(Value::DInt(5)));
        let events = b.audit();
        assert_eq!(events.len(), 3, "{events:#?}");
        assert_eq!(events[1]["comment"], "LAB-1");
        assert_eq!(events[1]["new_value"], json!(5.0));
        b.done().await;
    }
}
