//! Read-only runtime diagnostics; counters reset on restart.
use crate::api::{require, ApiState, Live};
use crate::auth::Role;
use axum::{
    extract::State,
    http::HeaderMap,
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Arc, OnceLock,
};
use std::time::{Duration, Instant};

pub struct Metrics {
    started: Instant,
    clients: AtomicU64,
    subscriptions: AtomicU64,
    samples: AtomicU64,
    bytes: AtomicU64,
    lagged: AtomicU64,
    pub historian: OnceLock<tokio::sync::watch::Receiver<ferrum_historian::HistorianStats>>,
}
impl Default for Metrics {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            clients: AtomicU64::new(0),
            subscriptions: AtomicU64::new(0),
            samples: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            lagged: AtomicU64::new(0),
            historian: OnceLock::new(),
        }
    }
}
impl Metrics {
    pub fn sent(&self, samples: usize, bytes: usize) {
        self.samples.fetch_add(samples as u64, Relaxed);
        self.bytes.fetch_add(bytes as u64, Relaxed);
    }
    pub fn lagged(&self) {
        self.lagged.fetch_add(1, Relaxed);
    }
}
pub struct Connection {
    live: Arc<Live>,
    selected: usize,
}
impl Connection {
    pub fn new(live: Arc<Live>) -> Self {
        live.diagnostics.clients.fetch_add(1, Relaxed);
        Self { live, selected: 0 }
    }
    pub fn select(&mut self, n: usize) {
        self.live
            .diagnostics
            .subscriptions
            .fetch_sub(self.selected as u64, Relaxed);
        self.live
            .diagnostics
            .subscriptions
            .fetch_add(n as u64, Relaxed);
        self.selected = n;
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.live.diagnostics.clients.fetch_sub(1, Relaxed);
        self.live
            .diagnostics
            .subscriptions
            .fetch_sub(self.selected as u64, Relaxed);
    }
}
type St = Arc<ApiState>;
pub fn routes() -> Router<St> {
    Router::new()
        .route("/diagnostics", get(page))
        .route("/api/diagnostics", get(status))
        .route("/api/diagnostics/database", get(database))
}
async fn page(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/diagnostics.html")).into_response()
}
async fn status(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Engineer) {
        return r;
    }
    let m = &st.live.diagnostics;
    let drivers: Vec<_> = st
        .live
        .drivers
        .read()
        .map(|ds| {
            ds.iter()
                .map(|(name, d)| json!({"name":name,"status":d.status().borrow().clone()}))
                .collect()
        })
        .unwrap_or_default();
    let historian = m.historian.get().map(|r| r.borrow().clone());
    let mqtt = st
        .live
        .mqtt
        .read()
        .ok()
        .and_then(|r| r.as_ref().map(|r| r.borrow().clone()));
    let (known, bad) = st
        .live
        .values
        .read()
        .map(|v| (v.len(), v.values().filter(|s| !s.quality.is_good()).count()))
        .unwrap_or_default();
    Json(json!({"ts":chrono::Utc::now(),"node":st.node,"role":st.live.role.read().map(|r| *r).unwrap_or("unknown"),"uptime_s":m.started.elapsed().as_secs(),"drivers":drivers,"historian":historian,"mqtt":mqtt,"known_values":known,"bad_values":bad,"websocket":{"clients":m.clients.load(Relaxed),"scoped_subscriptions":m.subscriptions.load(Relaxed),"scoped_samples_sent":m.samples.load(Relaxed),"scoped_bytes_sent":m.bytes.load(Relaxed),"scoped_resyncs":m.lagged.load(Relaxed)}})).into_response()
}
async fn database(State(st): State<St>, h: HeaderMap) -> Response {
    if let Err(r) = require(&st, &h, Role::Engineer) {
        return r;
    }
    let started = Instant::now();
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        let c = ferrum_historian::connect(&st.historian_conn).await?;
        c.simple_query("SELECT 1").await?;
        Ok::<(), tokio_postgres::Error>(())
    })
    .await;
    // Do not expose connection strings or server error details to the browser.
    Json(json!({"ok":matches!(result,Ok(Ok(()))),"connection_and_query_ms":started.elapsed().as_millis()})).into_response()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn connections_release_counts() {
        let live = Live::new(false);
        {
            let mut a = Connection::new(live.clone());
            a.select(4);
            a.select(2);
            let mut b = Connection::new(live.clone());
            b.select(1);
            assert_eq!(live.diagnostics.subscriptions.load(Relaxed), 3);
        }
        assert_eq!(live.diagnostics.clients.load(Relaxed), 0);
        assert_eq!(live.diagnostics.subscriptions.load(Relaxed), 0);
    }
}
