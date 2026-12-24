//! Workstations: which screen of an operator PC shows what.
//!
//! | Route                             | Role     | What                                          |
//! |-----------------------------------|----------|-----------------------------------------------|
//! | `GET /stations`                   | engineer | Screen: monitors of every workstation         |
//! | `GET /api/stations`               | engineer | All workstations                              |
//! | `PUT /api/stations/{name}`        | engineer | Set up a workstation; audited                 |
//! | `DELETE /api/stations/{name}`     | engineer | Forget a workstation; audited                 |
//! | `GET /station`                    | viewer   | One monitor: alarm line and panes             |
//! | `GET /api/station/{name}`         | viewer   | Set-up of one workstation                     |
//! | `POST /api/station/{name}/report` | viewer   | The Windows client tells which monitors it has |
//!
//! The Windows client (`apps/skipper-client`) opens `/station?station=NAME&screen=N` on
//! monitor N, counted from left to right. What is on it is decided here, so an engineer sets
//! up every workstation in one place and the screens follow within [`FRESH`] plus the
//! polling time of the page.

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio_postgres::Client;

type St = Arc<ApiState>;

const MAX_SCREENS: usize = 12;
/// Workstations that report themselves; more than this is a mistake or abuse.
const MAX_STATIONS: usize = 500;
/// Every monitor asks regularly; the database is read at most this often.
const FRESH: Duration = Duration::from_secs(5);

const MIGRATIONS: &[(i32, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE workstation (
        name       text PRIMARY KEY,
        setup      jsonb NOT NULL DEFAULT '{}',
        changed_by text,
        changed_at timestamptz,
        monitors   jsonb NOT NULL DEFAULT '[]',
        client     text,
        last_seen  timestamptz
    );
    COMMENT ON TABLE workstation IS 'Operator PCs: what every monitor shows, and the monitors they reported';
    "#,
    ),
    (
        2,
        r#"
    ALTER TABLE workstation ADD COLUMN client_problem text;
    CREATE TABLE client_program (
        one        boolean PRIMARY KEY DEFAULT true CHECK (one),
        version    text NOT NULL,
        sha256     text NOT NULL,
        size       bigint NOT NULL,
        program    bytea NOT NULL,
        changed_by text NOT NULL,
        changed_at timestamptz NOT NULL
    );
    COMMENT ON TABLE client_program IS 'The Windows client that workstations update to; see client_program.rs';
    "#,
    ),
];

/// What a workstation shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Setup {
    title: String,
    /// Sound for unacknowledged alarms up to this priority class; 0 is no sound.
    sound_prio: u8,
    /// Monitor 1 first. A monitor without an entry shows a default.
    screens: Vec<Screen>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Screen {
    /// Leave this monitor to Windows.
    off: bool,
    layout: Layout,
    /// Size of texts and buttons in percent; 0 follows the resolution.
    zoom: u16,
    alarm_line: bool,
    panes: Vec<Pane>,
}

impl Default for Screen {
    fn default() -> Self {
        Screen {
            off: false,
            layout: Layout::One,
            zoom: 0,
            alarm_line: true,
            panes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Layout {
    One,
    Columns,
    Rows,
    /// One large pane on the left, two on the right.
    Large,
    Grid,
}

impl Layout {
    fn panes(self) -> usize {
        match self {
            Layout::One => 1,
            Layout::Columns | Layout::Rows => 2,
            Layout::Large => 3,
            Layout::Grid => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pane {
    show: Show,
    /// Name of the process display; empty: the start display.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    display: String,
    /// Saved trend (`trend_set`) that a trend pane starts with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    set: Option<i64>,
    /// Tabs to other displays.
    #[serde(default = "yes")]
    tabs: bool,
    /// Screen layout (`/hmi/layout`) with the menu; absent: the standard one, empty: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    menu: Option<String>,
    /// Displays chosen here open in this pane: monitor and pane, both from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opens: Option<(usize, usize)>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Show {
    Display,
    Alarms,
    Trend,
    Live,
}

impl Setup {
    fn check(&self) -> Result<(), String> {
        if self.title.len() > 120 {
            return Err("description: at most 120 characters".into());
        }
        if self.sound_prio > 8 {
            return Err("sound: priority class 0 to 8".into());
        }
        if self.screens.len() > MAX_SCREENS {
            return Err(format!("at most {MAX_SCREENS} monitors"));
        }
        for (i, s) in self.screens.iter().enumerate() {
            let n = i + 1;
            if s.zoom != 0 && !(50..=400).contains(&s.zoom) {
                return Err(format!("monitor {n}: size 50 to 400 percent"));
            }
            if s.panes.len() > s.layout.panes() {
                return Err(format!("monitor {n}: more panes than the layout has"));
            }
            for (j, p) in s.panes.iter().enumerate() {
                if p.display.len() > 200 {
                    return Err(format!("monitor {n}: display name too long"));
                }
                if p.menu.as_ref().is_some_and(|m| m.len() > 200) {
                    return Err(format!("monitor {n}: layout name too long"));
                }
                let Some((m, k)) = p.opens else { continue };
                let exists = self
                    .screens
                    .get(m.wrapping_sub(1))
                    .is_some_and(|t| !t.off && (1..=t.layout.panes()).contains(&k));
                if !exists || (m, k) == (n, j + 1) {
                    return Err(format!(
                        "monitor {n}: displays open in a pane that does not exist"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A monitor as the client reported it, in physical pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Monitor {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    /// Display scale of Windows: 1.5 is 150%.
    scale: f64,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Clone, Serialize)]
struct Station {
    name: String,
    setup: Setup,
    changed_by: Option<String>,
    changed_at: Option<DateTime<Utc>>,
    monitors: Vec<Monitor>,
    client: Option<String>,
    last_seen: Option<DateTime<Utc>>,
    /// Why the client could not update itself.
    client_problem: Option<String>,
}

fn valid_name(n: &str) -> bool {
    (1..=63).contains(&n.len())
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Windows computer names are not case sensitive.
fn station_name(n: &str) -> Result<String, Response> {
    let n = n.trim().to_uppercase();
    if valid_name(&n) {
        Ok(n)
    } else {
        Err((
            StatusCode::BAD_REQUEST,
            "name: 1-63 letters, digits, '-', '_' or '.'",
        )
            .into_response())
    }
}

type Known = Arc<BTreeMap<String, Station>>;
/// The workstations as last read. A process serves one configuration database.
static CACHE: Mutex<Option<(Instant, Known)>> = Mutex::const_new(None);

pub async fn migrate(c: &mut Client) -> Result<(), tokio_postgres::Error> {
    crate::trendlib::migrate(c, "workstation", 7_202_618, MIGRATIONS).await
}

pub(crate) async fn connect(st: &ApiState) -> Result<Client, Response> {
    let unavailable = |e: String| (StatusCode::SERVICE_UNAVAILABLE, e).into_response();
    let Some(conn) = &st.config_conn else {
        return Err(unavailable(
            "no configuration database ([config_db])".into(),
        ));
    };
    let mut c = skipper_historian::connect(conn)
        .await
        .map_err(|e| unavailable(e.to_string()))?;
    migrate(&mut c)
        .await
        .map_err(|e| unavailable(e.to_string()))?;
    Ok(c)
}

pub(crate) fn internal(e: tokio_postgres::Error) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

async fn read(c: &Client) -> Result<Known, tokio_postgres::Error> {
    let rows = c
        .query(
            "SELECT name, setup, changed_by, changed_at, monitors, client, last_seen, client_problem FROM workstation",
            &[],
        )
        .await?;
    Ok(Arc::new(
        rows.iter()
            .map(|r| {
                let name: String = r.get(0);
                let s = Station {
                    name: name.clone(),
                    // Written by a newer version: the default is better than nothing.
                    setup: serde_json::from_value(r.get(1)).unwrap_or_default(),
                    changed_by: r.get(2),
                    changed_at: r.get(3),
                    monitors: serde_json::from_value(r.get(4)).unwrap_or_default(),
                    client: r.get(5),
                    last_seen: r.get(6),
                    client_problem: r.get(7),
                };
                (name, s)
            })
            .collect(),
    ))
}

/// All workstations, at most [`FRESH`] old. While the database is away the last known ones
/// count: the monitors must not change because of that.
async fn known(st: &ApiState) -> Result<Known, Response> {
    let mut cache = CACHE.lock().await;
    if let Some((at, k)) = &*cache {
        if at.elapsed() < FRESH {
            return Ok(k.clone());
        }
    }
    let fresh = match connect(st).await {
        Ok(c) => read(&c).await.map_err(internal),
        Err(r) => Err(r),
    };
    let k = match (fresh, &*cache) {
        (Ok(k), _) => k,
        (Err(_), Some((_, old))) => old.clone(),
        (Err(r), None) => return Err(r),
    };
    *cache = Some((Instant::now(), k.clone()));
    Ok(k)
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/stations", get(setup_page))
        .route("/station", get(station_page))
        .route("/station-pane.js", get(pane_script))
        .route("/api/stations", get(list))
        .route("/api/stations/{name}", put(save).delete(remove))
        .route("/api/station/{name}", get(one))
        .route("/api/station/{name}/report", post(report))
}

async fn setup_page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Engineer) {
        Ok(_) => Html(include_str!("../web/stations.html")).into_response(),
        Err(r) => r,
    }
}

async fn station_page(State(st): State<St>, headers: HeaderMap) -> Response {
    match require(&st, &headers, Role::Viewer) {
        Ok(_) => Html(include_str!("../web/station.html")).into_response(),
        Err(r) => r,
    }
}

async fn pane_script() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../web/station-pane.js"),
    )
        .into_response()
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Engineer) {
        return r;
    }
    match known(&st).await {
        Ok(k) => Json(k.values().cloned().collect::<Vec<_>>()).into_response(),
        Err(r) => r,
    }
}

async fn one(State(st): State<St>, headers: HeaderMap, Path(name): Path<String>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let name = match station_name(&name) {
        Ok(n) => n,
        Err(r) => return r,
    };
    if st.config_conn.is_none() {
        return Json(json!({ "name": name, "setup": Setup::default() })).into_response();
    }
    match known(&st).await {
        Ok(k) => {
            let setup = k.get(&name).map(|s| s.setup.clone()).unwrap_or_default();
            Json(json!({ "name": name, "setup": setup })).into_response()
        }
        Err(r) => r,
    }
}

async fn save(
    State(st): State<St>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(setup): Json<Setup>,
) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let name = match station_name(&name) {
        Ok(n) => n,
        Err(r) => return r,
    };
    if let Err(e) = setup.check() {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let old = match read(&c).await {
        Ok(k) => k.get(&name).map(|s| json!(s.setup)),
        Err(e) => return internal(e),
    };
    let new = json!(setup);
    if let Err(e) = c
        .execute(
            "INSERT INTO workstation (name, setup, changed_by, changed_at) VALUES ($1, $2, $3, now())
             ON CONFLICT (name) DO UPDATE SET setup = $2, changed_by = $3, changed_at = now()",
            &[&name, &new, &me],
        )
        .await
    {
        return internal(e);
    }
    *CACHE.lock().await = None;
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "workstation_save", me)
                .object(format!("workstation:{name}"))
                .change(old, Some(new)),
        )
        .await;
    Json(json!({ "ok": true })).into_response()
}

async fn remove(State(st): State<St>, headers: HeaderMap, Path(name): Path<String>) -> Response {
    let me = match require(&st, &headers, Role::Engineer) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c
        .execute("DELETE FROM workstation WHERE name = $1", &[&name])
        .await
    {
        Ok(0) => return (StatusCode::NOT_FOUND, "no such workstation").into_response(),
        Ok(_) => {}
        Err(e) => return internal(e),
    }
    *CACHE.lock().await = None;
    st.audit
        .record(
            AuditEvent::new(Category::Engineering, "workstation_delete", me)
                .object(format!("workstation:{name}")),
        )
        .await;
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    monitors: Vec<Monitor>,
    #[serde(default)]
    client: Option<String>,
    /// Why the client could not update itself.
    #[serde(default)]
    problem: Option<String>,
}

async fn report(
    State(st): State<St>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(r): Json<Report>,
) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let name = match station_name(&name) {
        Ok(n) => n,
        Err(r) => return r,
    };
    if r.monitors.len() > MAX_SCREENS
        || r.client.as_ref().is_some_and(|c| c.len() > 100)
        || r.problem.as_ref().is_some_and(|p| p.len() > 1000)
    {
        return (StatusCode::BAD_REQUEST, "invalid report").into_response();
    }
    if st.config_conn.is_none() {
        return Json(json!({ "ok": true })).into_response();
    }
    let full = match known(&st).await {
        Ok(k) => k.len() >= MAX_STATIONS && !k.contains_key(&name),
        Err(r) => return r,
    };
    if full {
        return (StatusCode::CONFLICT, "too many workstations").into_response();
    }
    let c = match connect(&st).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c
        .execute(
            "INSERT INTO workstation (name, monitors, client, client_problem, last_seen) VALUES ($1, $2, $3, $4, now())
             ON CONFLICT (name) DO UPDATE SET monitors = $2, client = $3, client_problem = $4, last_seen = now()",
            &[&name, &json!(r.monitors), &r.client, &r.problem],
        )
        .await
    {
        Ok(_) => Json(json!({ "ok": true })).into_response(),
        Err(e) => internal(e),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn setup(v: serde_json::Value) -> Result<(), String> {
        serde_json::from_value::<Setup>(v)
            .map_err(|e| e.to_string())?
            .check()
    }

    #[test]
    fn checks_a_setup() {
        assert!(setup(json!({})).is_ok());
        let two = |opens: serde_json::Value| {
            json!({ "screens": [
                { "layout": "columns", "panes": [{ "show": "display", "opens": opens }, { "show": "alarms" }] },
                { "layout": "one" },
                { "off": true },
            ] })
        };
        assert!(setup(two(json!([2, 1]))).is_ok());
        assert!(setup(two(json!([1, 2]))).is_ok());
        assert!(setup(two(json!([1, 1]))).is_err(), "itself");
        assert!(setup(two(json!([2, 2]))).is_err(), "no such pane");
        assert!(setup(two(json!([3, 1]))).is_err(), "monitor is off");
        assert!(setup(two(json!([0, 1]))).is_err());
        assert!(setup(json!({ "screens": [{ "zoom": 10 }] })).is_err());
        assert!(setup(
            json!({ "screens": [{ "panes": [{ "show": "live" }, { "show": "live" }] }] })
        )
        .is_err());
        assert!(setup(json!({ "screens": [{ "panes": [{ "show": "evil" }] }] })).is_err());
    }

    /// The standard layout, none and a chosen one stay apart.
    #[test]
    fn a_pane_keeps_its_screen_layout() {
        for pane in [
            json!({ "show": "display", "tabs": true }),
            json!({ "show": "display", "tabs": true, "menu": "" }),
            json!({ "show": "display", "tabs": true, "menu": "Control room" }),
        ] {
            let p: Pane = serde_json::from_value(pane.clone()).unwrap();
            assert_eq!(serde_json::to_value(p).unwrap(), pane);
        }
        let long = "x".repeat(201);
        let screens = json!([{ "panes": [{ "show": "display", "menu": long }] }]);
        assert!(setup(json!({ "screens": screens })).is_err());
    }

    #[test]
    fn names_are_computer_names() {
        assert_eq!(
            station_name(" pc-control1 ").ok().as_deref(),
            Some("PC-CONTROL1")
        );
        assert!(station_name("").is_err());
        assert!(station_name("a/b").is_err());
    }
}
