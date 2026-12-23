//! Screenshots of the operator screens.
//!
//! | Route                             | Role   | What                                             |
//! |-----------------------------------|--------|--------------------------------------------------|
//! | `GET /screenshots`                | viewer | Screen: all screenshots                          |
//! | `GET /screenshot.js`              | -      | The camera button (loaded by `/session.js`)      |
//! | `GET /screenshot-mail.js`         | -      | The window to mail one (`mail/share.rs`)         |
//! | `GET /api/screenshots`            | viewer | List, newest first; filters and paging           |
//! | `POST /api/screenshots`           | viewer | Save a screenshot                                |
//! | `GET /api/screenshots/{id}/image` | viewer | The picture (PNG)                                |
//! | `GET /api/screenshots/{id}/thumb` | viewer | A small version for the list (JPEG)              |
//! | `PUT /api/screenshots/{id}`       | viewer | Change the note (maker or engineer)              |
//! | `DELETE /api/screenshots/{id}`    | viewer | Delete (maker or engineer); audited              |
//!
//! The browser makes the picture itself, so it shows exactly what this user had on the
//! screen. It is kept in the history database: every workstation finds it there, and it is
//! not copied along with the configuration to another environment.

use crate::api::{identify, require, ApiState};
use crate::auth::Role;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::sync::Arc;
use tokio_postgres::Client;
use tracing::warn;

type St = Arc<ApiState>;

/// A 4K monitor full of displays is 1 to 3 MB.
const MAX_IMAGE: usize = 16 * 1024 * 1024;
const MAX_THUMB: usize = 256 * 1024;
/// Everything together. Screenshots must never fill the disk of the historian.
const MAX_TOTAL: i64 = 4 * 1024 * 1024 * 1024;
const MAX_NOTE: usize = 1000;
const PAGE: i64 = 60;

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE screenshot (
        id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        ts         timestamptz NOT NULL DEFAULT now(),
        user_name  text NOT NULL,
        title      text NOT NULL,
        page       text NOT NULL,
        note       text NOT NULL DEFAULT '',
        width      integer NOT NULL,
        height     integer NOT NULL,
        bytes      integer NOT NULL,
        image      bytea NOT NULL,
        thumb      bytea NOT NULL
    );
    -- Compressed already.
    ALTER TABLE screenshot ALTER COLUMN image SET STORAGE EXTERNAL;
    ALTER TABLE screenshot ALTER COLUMN thumb SET STORAGE EXTERNAL;
    COMMENT ON TABLE screenshot IS 'Screenshots that users made of the Skipper screens (PNG)';
    "#,
)];

pub fn routes() -> Router<St> {
    Router::new()
        .route("/screenshots", get(page))
        .route("/screenshot.js", get(script))
        .route("/screenshot-mail.js", get(mail_script))
        .route("/api/screenshots", get(list).post(create))
        .route("/api/screenshots/{id}", put(change).delete(remove))
        .route("/api/screenshots/{id}/image", get(image))
        .route("/api/screenshots/{id}/thumb", get(thumb))
        // Base64 takes a third more than the pictures.
        .layer(DefaultBodyLimit::max(
            (MAX_IMAGE + MAX_THUMB) * 4 / 3 + 64 * 1024,
        ))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Viewer) {
        Ok(_) => Html(include_str!("../web/screenshots.html")).into_response(),
        Err(r) => r,
    }
}

async fn script() -> Response {
    javascript(include_str!("../web/screenshot.js"))
}

/// The window to mail one; the server side is in `mail/share.rs`.
async fn mail_script() -> Response {
    javascript(include_str!("../web/screenshot-mail.js"))
}

fn javascript(source: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        source,
    )
        .into_response()
}

pub(crate) async fn connect(st: &ApiState) -> Result<Client, Response> {
    let mut c = skipper_historian::connect(&st.historian_conn)
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response())?;
    crate::trendlib::migrate(&mut c, "screenshot", 7_202_640, MIGRATIONS)
        .await
        .map_err(internal)?;
    Ok(c)
}

fn internal(e: tokio_postgres::Error) -> Response {
    warn!(error = %e, "screenshots");
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

fn bad(msg: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, msg).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "no such screenshot").into_response()
}

/// Width and height of a PNG; none when it is something else.
fn png_size(b: &[u8]) -> Option<(i32, i32)> {
    let head = b.get(..24)?;
    if !head.starts_with(b"\x89PNG\r\n\x1a\n") || &head[12..16] != b"IHDR" {
        return None;
    }
    let n = |at: usize| {
        let v = u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        i32::try_from(v).ok().filter(|v| (1..=20_000).contains(v))
    };
    Some((n(16)?, n(20)?))
}

/// A page of Skipper itself: the list makes a link of it.
fn own_page(p: &str) -> bool {
    p.len() <= 500
        && p.starts_with('/')
        && !p.starts_with("//")
        && !p.contains(|c: char| c == '\\' || c.is_control())
}

#[derive(Deserialize)]
struct New {
    title: String,
    page: String,
    #[serde(default)]
    note: String,
    /// PNG, base64.
    image: String,
    /// JPEG, base64.
    thumb: String,
}

async fn create(State(st): State<St>, headers: HeaderMap, Json(new): Json<New>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let title: String = new.title.trim().chars().take(200).collect();
    if !own_page(&new.page) {
        return bad("page must be a path of this server");
    }
    if new.note.len() > MAX_NOTE {
        return bad("note: at most 1000 characters");
    }
    let (Ok(image), Ok(thumb)) = (STANDARD.decode(&new.image), STANDARD.decode(&new.thumb)) else {
        return bad("image and thumb must be base64");
    };
    let Some((width, height)) = png_size(&image) else {
        return bad("image must be a PNG");
    };
    if !thumb.starts_with(b"\xff\xd8\xff") {
        return bad("thumb must be a JPEG");
    }
    if image.len() > MAX_IMAGE || thumb.len() > MAX_THUMB {
        return (StatusCode::PAYLOAD_TOO_LARGE, "screenshot is too large").into_response();
    }
    let bytes = i32::try_from(image.len() + thumb.len()).unwrap_or(i32::MAX);
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let row = c
        .query_opt(
            "INSERT INTO screenshot (user_name, title, page, note, width, height, bytes, image, thumb)
             SELECT $1::text, $2::text, $3::text, $4::text, $5::integer, $6::integer, $7::integer,
                    $8::bytea, $9::bytea
              WHERE (SELECT coalesce(sum(bytes), 0) FROM screenshot) + $7::integer <= $10::bigint
             RETURNING id, ts",
            &[
                &user, &title, &new.page, &new.note.trim(), &width, &height, &bytes, &image,
                &thumb, &MAX_TOTAL,
            ],
        )
        .await;
    match row {
        Ok(Some(r)) => {
            let ts: DateTime<Utc> = r.get(1);
            Json(json!({ "id": r.get::<_, i64>(0), "ts": ts })).into_response()
        }
        Ok(None) => (
            StatusCode::INSUFFICIENT_STORAGE,
            "the room for screenshots is full; delete old ones first",
        )
            .into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct ListQuery {
    /// Older than this one, for the next page.
    before: Option<i64>,
    /// Only this one, for a link to a screenshot.
    id: Option<i64>,
    /// Part of the title, the note or the user name.
    #[serde(default)]
    q: String,
    #[serde(default)]
    mine: bool,
}

async fn list(State(st): State<St>, headers: HeaderMap, Query(q): Query<ListQuery>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let engineer = identify(&st, &headers).is_some_and(|(_, r)| r >= Role::Engineer);
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let rows = c
        .query(
            "SELECT id, ts, user_name, title, page, note, width, height, bytes
               FROM screenshot
              WHERE ($1::bigint IS NULL OR id < $1)
                AND ($2::bigint IS NULL OR id = $2)
                AND ($3::text = '' OR strpos(lower(title || ' ' || note || ' ' || user_name), lower($3)) > 0)
                AND (NOT $4::boolean OR user_name = $5)
              ORDER BY id DESC LIMIT $6",
            &[&q.before, &q.id, &q.q.trim(), &q.mine, &user, &(PAGE + 1)],
        )
        .await;
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let more = rows.len() as i64 > PAGE;
    let items: Vec<_> = rows
        .iter()
        .take(PAGE as usize)
        .map(|r| {
            let by: String = r.get(2);
            json!({
                "id": r.get::<_, i64>(0), "ts": r.get::<_, DateTime<Utc>>(1),
                "can_edit": engineer || by == user, "user": by,
                "title": r.get::<_, String>(3), "page": r.get::<_, String>(4),
                "note": r.get::<_, String>(5), "width": r.get::<_, i32>(6),
                "height": r.get::<_, i32>(7), "bytes": r.get::<_, i32>(8),
            })
        })
        .collect();
    Json(json!({ "items": items, "more": more })).into_response()
}

async fn image(st: State<St>, headers: HeaderMap, id: Path<i64>) -> Response {
    picture(st, headers, id, "image", "image/png").await
}

async fn thumb(st: State<St>, headers: HeaderMap, id: Path<i64>) -> Response {
    picture(st, headers, id, "thumb", "image/jpeg").await
}

async fn picture(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    column: &'static str,
    kind: &'static str,
) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let sql = format!("SELECT {column} FROM screenshot WHERE id = $1");
    match c.query_opt(&sql, &[&id]).await {
        Ok(Some(r)) => (
            [
                (header::CONTENT_TYPE, kind),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                // A picture never changes, but it is only for who is logged in.
                (header::CACHE_CONTROL, "private, max-age=86400"),
            ],
            r.get::<_, Vec<u8>>(0),
        )
            .into_response(),
        Ok(None) => not_found(),
        Err(e) => internal(e),
    }
}

/// Maker, title and page of a screenshot that this user may change.
async fn editable(
    st: &ApiState,
    headers: &HeaderMap,
    c: &Client,
    id: i64,
    user: &str,
) -> Result<(String, String, DateTime<Utc>), Response> {
    let row = c
        .query_opt(
            "SELECT user_name, title, ts FROM screenshot WHERE id = $1",
            &[&id],
        )
        .await
        .map_err(internal)?
        .ok_or_else(not_found)?;
    let by: String = row.get(0);
    if by == user || identify(st, headers).is_some_and(|(_, r)| r >= Role::Engineer) {
        Ok((by, row.get(1), row.get(2)))
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "only the maker or an engineer may change a screenshot",
        )
            .into_response())
    }
}

#[derive(Deserialize)]
struct Change {
    note: String,
}

async fn change(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(new): Json<Change>,
) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if new.note.len() > MAX_NOTE {
        return bad("note: at most 1000 characters");
    }
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = editable(&st, &headers, &c, id, &user).await {
        return r;
    }
    match c
        .execute(
            "UPDATE screenshot SET note = $2 WHERE id = $1",
            &[&id, &new.note.trim()],
        )
        .await
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => internal(e),
    }
}

async fn remove(State(st): State<St>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    let user = match require(&st, &headers, Role::Viewer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (by, title, ts) = match editable(&st, &headers, &c, id, &user).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if let Err(e) = c
        .execute("DELETE FROM screenshot WHERE id = $1", &[&id])
        .await
    {
        return internal(e);
    }
    st.audit
        .record(
            AuditEvent::new(Category::OperatorAction, "screenshot_delete", user)
                .object(format!("screenshot:{id}"))
                .details(json!({ "title": title, "by": by, "ts": ts })),
        )
        .await;
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{body, headers, state};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(width.to_be_bytes());
        b.extend(height.to_be_bytes());
        b
    }

    fn new(title: &str) -> New {
        New {
            title: title.into(),
            page: "/hmi?d=Tanks".into(),
            note: String::new(),
            image: STANDARD.encode(png(1920, 1080)),
            thumb: STANDARD.encode(b"\xff\xd8\xff\xe0"),
        }
    }

    #[test]
    fn checks_what_comes_in() {
        assert_eq!(png_size(&png(3840, 2160)), Some((3840, 2160)));
        assert_eq!(png_size(&png(0, 10)), None);
        assert_eq!(png_size(b"<svg onload=alert(1)>          "), None);
        assert_eq!(png_size(b"\x89PNG"), None);
        assert!(own_page("/station?station=PC1&screen=2"));
        for p in [
            "",
            "javascript:alert(1)",
            "//evil.example",
            "/\\evil",
            "/a\nb",
        ] {
            assert!(!own_page(p), "{p}");
        }
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    async fn save_find_and_delete() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            eprintln!("SKIPPER_TEST_PG not set, skipping");
            return;
        };
        let schema = format!("screenshots_{}", std::process::id());
        let admin = skipper_historian::connect(&conn).await.expect("connect");
        admin
            .batch_execute(&format!("CREATE SCHEMA {schema}"))
            .await
            .expect("schema");
        let st = state(format!("{conn} options='-c search_path={schema}'"));
        let (eng, view) = (headers("engineer"), headers("viewer"));
        let find = |h: &HeaderMap, q: &str, mine| {
            list(
                State(st.clone()),
                h.clone(),
                Query(ListQuery {
                    before: None,
                    id: None,
                    q: q.into(),
                    mine,
                }),
            )
        };

        let r = create(State(st.clone()), HeaderMap::new(), Json(new("x"))).await;
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        let mut wrong = new("x");
        wrong.image = STANDARD.encode("<html>");
        let r = create(State(st.clone()), view.clone(), Json(wrong)).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);

        let a = body(create(State(st.clone()), eng.clone(), Json(new("Tanks"))).await).await;
        let b = body(create(State(st.clone()), view.clone(), Json(new("Alarms"))).await).await;
        let (a, b) = (a["id"].as_i64().expect("id"), b["id"].as_i64().expect("id"));

        let all = body(find(&view, "", false).await).await;
        assert_eq!(all["items"][0]["id"], b, "newest first");
        assert_eq!(all["items"][0]["can_edit"], true);
        assert_eq!(all["items"][1]["can_edit"], false);
        assert_eq!(all["items"][1]["width"], 1920);
        assert_eq!(all["more"], false);
        let mine = body(find(&view, "", true).await).await;
        assert_eq!(mine["items"].as_array().map(Vec::len), Some(1));

        let r = image(State(st.clone()), view.clone(), Path(a)).await;
        assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");

        // A note of your own, and found by it; not on that of somebody else.
        let note = |h: &HeaderMap, id| {
            let c = Change {
                note: " Level 100% ".into(),
            };
            change(State(st.clone()), h.clone(), Path(id), Json(c))
        };
        assert_eq!(note(&view, a).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(note(&view, b).await.status(), StatusCode::NO_CONTENT);
        let hit = body(find(&eng, "level 100%", false).await).await;
        assert_eq!(hit["items"][0]["note"], "Level 100%");
        assert_eq!(hit["items"].as_array().map(Vec::len), Some(1));

        let del = |h: &HeaderMap, id| remove(State(st.clone()), h.clone(), Path(id));
        assert_eq!(del(&view, a).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(del(&eng, b).await.status(), StatusCode::NO_CONTENT);
        assert_eq!(del(&eng, b).await.status(), StatusCode::NOT_FOUND);

        admin
            .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .expect("drop");
    }
}
