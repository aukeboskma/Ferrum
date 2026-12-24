//! Messages for the operators: what changed on the displays and in the objects.
//!
//! | Route                       | Right          | What                                             |
//! |-----------------------------|----------------|--------------------------------------------------|
//! | `GET /notices`              | viewer         | All messages, newest first                       |
//! | `GET /notices.js`           | viewer         | Button and card on every screen                  |
//! | `GET /api/notices`          | viewer         | Messages, older ones with `?before=`, `?q=`      |
//! | `GET /api/notices/state`    | viewer         | Unread messages of the user, polled by all screens |
//! | `POST /api/notices`         | `notice.write` | Write one by hand                                |
//! | `POST /api/notices/read`    | viewer         | Mark as read                                     |
//! | `POST /api/notices/withdraw`| `notice.write` | Take one away; it stays in the database          |
//!
//! A package that is published ([`crate::packages`]) or a deployment leaves a message by
//! itself. Who has read it is kept per user. Unread messages older than [`RECENT_DAYS`] are not
//! shown any more, so that somebody new does not start with a pile of them.

use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use crate::hmi::{client, db_err, err};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, Category};
use skipper_model::deploy::{DeployPlan, DeployStep};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio_postgres::{Client, GenericClient};

type St = Arc<ApiState>;

const WRITE: &str = "notice.write";
const RECENT_DAYS: i32 = 14;
const PAGE: i64 = 50;
/// All screens ask for the state; the database is asked at most once in this time.
const FRESH: Duration = Duration::from_secs(3);

/// Migration 5 of the `hmi` tables.
pub const SCHEMA: &str = "
    CREATE TABLE operator_notice (
        id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        at           timestamptz NOT NULL DEFAULT now(),
        author       text NOT NULL,
        kind         text NOT NULL CHECK (kind IN ('update', 'rollback', 'objects', 'message')),
        title        text NOT NULL,
        body         text NOT NULL,
        important    boolean NOT NULL DEFAULT false,
        items        jsonb NOT NULL DEFAULT '[]',
        package_id   bigint REFERENCES hmi_package,
        withdrawn_by text
    );
    COMMENT ON TABLE operator_notice IS 'Messages for the operators about changes';
    COMMENT ON COLUMN operator_notice.items IS 'The visuals or objects that changed, with their versions';
    CREATE TABLE operator_notice_read (
        notice_id bigint NOT NULL REFERENCES operator_notice ON DELETE CASCADE,
        user_name text NOT NULL,
        at        timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (notice_id, user_name)
    );
";

/// Something that changed.
#[derive(Debug, Serialize, Deserialize)]
pub struct NoticeItem {
    pub kind: String,
    pub name: String,
    pub title: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub note: String,
    /// Objects on the visual that look or work differently.
    pub objects: Vec<String>,
}

pub struct NewNotice {
    pub kind: &'static str,
    pub title: String,
    pub body: String,
    pub important: bool,
    pub items: Vec<NoticeItem>,
    pub package: Option<i64>,
}

pub async fn insert(
    c: &impl GenericClient,
    author: &str,
    n: &NewNotice,
) -> Result<i64, tokio_postgres::Error> {
    let items = serde_json::to_value(&n.items).unwrap_or_default();
    Ok(c.query_one(
        "INSERT INTO operator_notice (author, kind, title, body, important, items, package_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
        &[
            &author,
            &n.kind,
            &n.title,
            &n.body,
            &n.important,
            &items,
            &n.package,
        ],
    )
    .await?
    .get(0))
}

/// The message about a deployment. Without a text there is none.
pub async fn deployed(st: &ApiState, user: &str, text: Option<&str>, plan: &DeployPlan) {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return;
    };
    let item = |kind: &str, name: &String, from: Option<String>, to: Option<String>| NoticeItem {
        kind: kind.into(),
        name: name.clone(),
        title: name.clone(),
        from,
        to,
        note: String::new(),
        objects: Vec::new(),
    };
    let items = plan
        .steps
        .iter()
        .map(|s| match s {
            DeployStep::Add {
                instance, version, ..
            } => item("object", instance, None, Some(version.to_string())),
            DeployStep::Change {
                instance, from, to, ..
            } => item(
                "object",
                instance,
                Some(from.to_string()),
                Some(to.to_string()),
            ),
            DeployStep::Remove { instance, version } => {
                item("object", instance, Some(version.to_string()), None)
            }
            DeployStep::Template { template, from, to } => item(
                "template",
                template,
                from.as_ref().map(ToString::to_string),
                Some(to.to_string()),
            ),
        })
        .collect();
    // The first line is the title.
    let (title, body) = text.split_once('\n').unwrap_or((text, ""));
    let n = NewNotice {
        kind: "objects",
        title: title.trim().chars().take(120).collect(),
        body: if title.trim().chars().count() > 120 {
            text
        } else {
            body.trim()
        }
        .to_string(),
        important: false,
        items,
        package: None,
    };
    let done = match client(st).await {
        Ok(c) => insert(&c, user, &n).await.map_err(|e| e.to_string()),
        Err(_) => Err("configuration database unavailable".into()),
    };
    // The deployment itself is done; do not let it look as if it failed.
    if let Err(e) = done {
        tracing::warn!(error = %e, "no message for the operators about this deployment");
    }
    changed().await;
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/notices", get(page))
        .route("/notices.js", get(script))
        .route("/api/notices", get(list).post(create))
        .route("/api/notices/state", get(state))
        .route("/api/notices/read", post(read))
        .route("/api/notices/withdraw", post(withdraw))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Viewer) {
        Ok(_) => Html(include_str!("../web/notices.html")).into_response(),
        Err(r) => r,
    }
}

async fn script(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Viewer) {
        Ok(_) => (
            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
            include_str!("../web/notices.js"),
        )
            .into_response(),
        Err(r) => r,
    }
}

#[derive(Clone, Serialize)]
struct Unread {
    id: i64,
    at: DateTime<Utc>,
    author: String,
    kind: String,
    title: String,
    body: String,
    important: bool,
    /// Number of visuals or objects.
    count: i32,
}

struct Known {
    at: Instant,
    /// Another number: operators got other visuals, so open displays have to be read again.
    revision: i64,
    recent: Vec<Unread>,
    read: HashSet<(i64, String)>,
}

static KNOWN: Mutex<Option<Known>> = Mutex::const_new(None);

/// Something was written: ask the database again.
pub async fn changed() {
    *KNOWN.lock().await = None;
}

async fn ask(c: &Client) -> Result<Known, tokio_postgres::Error> {
    let revision = c
        .query_one(
            "SELECT coalesce(max(id), 0) FROM hmi_package_event WHERE action IN ('published', 'rolled_back')",
            &[],
        )
        .await?
        .get(0);
    let recent: Vec<Unread> = c
        .query(
            "SELECT id, at, author, kind, title, body, important, jsonb_array_length(items) FROM operator_notice
              WHERE withdrawn_by IS NULL AND at > now() - make_interval(days => $1)
              ORDER BY id DESC LIMIT 100",
            &[&RECENT_DAYS],
        )
        .await?
        .iter()
        .map(|r| Unread {
            id: r.get(0),
            at: r.get(1),
            author: r.get(2),
            kind: r.get(3),
            title: r.get(4),
            body: r.get(5),
            important: r.get(6),
            count: r.get(7),
        })
        .collect();
    let ids: Vec<i64> = recent.iter().map(|n| n.id).collect();
    let read = c
        .query(
            "SELECT notice_id, user_name FROM operator_notice_read WHERE notice_id = ANY($1)",
            &[&ids],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    Ok(Known {
        at: Instant::now(),
        revision,
        recent,
        read,
    })
}

async fn state(State(st): State<St>, headers: HeaderMap) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if st.config_conn.is_none() {
        // No configuration database, so no messages: the screens stop asking.
        return Json(Value::Null).into_response();
    }
    // Who comes meanwhile waits here instead of asking the database too.
    let mut known = KNOWN.lock().await;
    if known.as_ref().is_none_or(|k| k.at.elapsed() > FRESH) {
        let c = match client(&st).await {
            Ok(c) => c,
            Err(r) => return r,
        };
        match ask(&c).await {
            Ok(k) => *known = Some(k),
            Err(e) => return db_err(e),
        }
    }
    let Some(k) = known.as_ref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let unread: Vec<&Unread> = k
        .recent
        .iter()
        .filter(|n| !k.read.contains(&(n.id, user.clone())))
        .collect();
    Json(json!({ "revision": k.revision, "unread": unread })).into_response()
}

#[derive(Deserialize)]
struct ListQ {
    before: Option<i64>,
    #[serde(default)]
    q: String,
}

fn may_write(st: &ApiState, headers: &HeaderMap) -> bool {
    identify(st, headers).is_some_and(|(u, r)| crate::rights::allowed(st, &u, r, WRITE))
}

async fn list(State(st): State<St>, headers: HeaderMap, Query(q): Query<ListQ>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let rows = c
        .query(
            "SELECT n.id, n.at, n.author, n.kind, n.title, n.body, n.important, n.items, n.package_id,
                    r.notice_id IS NOT NULL OR n.at <= now() - make_interval(days => $5),
                    (SELECT count(*) FROM operator_notice_read a WHERE a.notice_id = n.id)
               FROM operator_notice n
               LEFT JOIN operator_notice_read r ON r.notice_id = n.id AND r.user_name = $1
              WHERE n.withdrawn_by IS NULL AND ($2::bigint IS NULL OR n.id < $2)
                AND ($3 = '' OR strpos(lower(concat_ws(' ', n.title, n.body, n.items::text)), lower($3)) > 0)
              ORDER BY n.id DESC LIMIT $4",
            &[&user, &q.before, &q.q.trim(), &(PAGE + 1), &RECENT_DAYS],
        )
        .await;
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return db_err(e),
    };
    let write = may_write(&st, &headers);
    let page = usize::try_from(PAGE).unwrap_or(usize::MAX);
    let notices: Vec<Value> = rows
        .iter()
        .take(page)
        .map(|r| {
            json!({
                "id": r.get::<_, i64>(0), "at": r.get::<_, DateTime<Utc>>(1),
                "author": r.get::<_, String>(2), "kind": r.get::<_, String>(3),
                "title": r.get::<_, String>(4), "body": r.get::<_, String>(5),
                "important": r.get::<_, bool>(6), "items": r.get::<_, Value>(7),
                "package": r.get::<_, Option<i64>>(8), "read": r.get::<_, bool>(9),
                "readers": write.then(|| r.get::<_, i64>(10)),
            })
        })
        .collect();
    Json(json!({ "notices": notices, "more": rows.len() > page, "can_write": write }))
        .into_response()
}

#[derive(Deserialize)]
struct NewReq {
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    important: bool,
}

/// The user, if they may write messages.
fn writer(st: &ApiState, headers: &HeaderMap) -> Result<String, Response> {
    let user = require(st, headers, Role::Operator)?;
    if may_write(st, headers) {
        Ok(user)
    } else {
        Err(err(
            StatusCode::FORBIDDEN,
            format!("no right for `{WRITE}`"),
        ))
    }
}

async fn create(State(st): State<St>, headers: HeaderMap, Json(req): Json<NewReq>) -> Response {
    let user = match writer(&st, &headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let (title, body) = (req.title.trim(), req.body.trim());
    if title.is_empty() || title.chars().count() > 120 || body.chars().count() > 4000 {
        return err(
            StatusCode::BAD_REQUEST,
            "a title of 1-120 characters is required, and a text of at most 4000",
        );
    }
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let n = NewNotice {
        kind: "message",
        title: title.into(),
        body: body.into(),
        important: req.important,
        items: Vec::new(),
        package: None,
    };
    let id = match insert(&c, &user, &n).await {
        Ok(id) => id,
        Err(e) => return db_err(e),
    };
    let e = AuditEvent::new(Category::Engineering, "notice_written", &user)
        .object(format!("notice:{id}"))
        .details(json!({ "title": title, "body": body }));
    st.audit.record(e).await;
    changed().await;
    Json(json!({ "id": id })).into_response()
}

#[derive(Deserialize)]
struct ReadReq {
    ids: Vec<i64>,
}

async fn read(State(st): State<St>, headers: HeaderMap, Json(req): Json<ReadReq>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let done = c
        .execute(
            "INSERT INTO operator_notice_read (notice_id, user_name)
             SELECT id, $2 FROM operator_notice WHERE id = ANY($1) ON CONFLICT DO NOTHING",
            &[&req.ids, &user],
        )
        .await;
    if let Err(e) = done {
        return db_err(e);
    }
    changed().await;
    Json(json!({})).into_response()
}

#[derive(Deserialize)]
struct WithdrawReq {
    id: i64,
}

async fn withdraw(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<WithdrawReq>,
) -> Response {
    let user = match writer(&st, &headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let c = match client(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let n = c
        .execute(
            "UPDATE operator_notice SET withdrawn_by = $2 WHERE id = $1 AND withdrawn_by IS NULL",
            &[&req.id, &user],
        )
        .await;
    match n {
        Ok(0) => return err(StatusCode::NOT_FOUND, "unknown message"),
        Ok(_) => {}
        Err(e) => return db_err(e),
    }
    let e = AuditEvent::new(Category::Engineering, "notice_withdrawn", &user)
        .object(format!("notice:{}", req.id));
    st.audit.record(e).await;
    changed().await;
    Json(json!({})).into_response()
}
