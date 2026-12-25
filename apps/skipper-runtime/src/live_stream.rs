//! Optional scoped live protocol: `/api/ws?scoped=true` sends only the tags a client asks
//! for. Without it `/api/ws` sends everything. Alarms have their own feed ([`crate::alarms`]).
use crate::api::{sample_json, ApiState};
use crate::roles::{Scope, Watch};
use axum::extract::ws::{Message, WebSocket};
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

/// Largest message a client may send: a selection of [`MAX_TAGS`] tags of normal length.
pub const MAX_MESSAGE: usize = 2 * 1024 * 1024;
const MAX_TAGS: usize = 50_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    tags: Vec<String>,
    revision: u64,
}
impl Selection {
    fn validate(self) -> Result<(HashSet<String>, u64), &'static str> {
        if self.tags.len() > MAX_TAGS || self.tags.iter().any(|t| t.is_empty() || t.len() > 1024) {
            return Err("invalid tag selection (maximum 50000 tags, 1024 bytes per tag)");
        }
        Ok((self.tags.into_iter().collect(), self.revision))
    }
}
fn snapshot(st: &ApiState, tags: &HashSet<String>, scope: &Scope) -> Vec<serde_json::Value> {
    st.live
        .values
        .read()
        .map(|v| {
            tags.iter()
                .filter(|t| scope.sees_tag(t))
                .filter_map(|t| v.get(t.as_str()).map(|s| sample_json(t, s)))
                .collect()
        })
        .unwrap_or_default()
}
async fn send(st: &ApiState, ws: &mut WebSocket, msg: serde_json::Value, samples: usize) -> bool {
    let text = msg.to_string();
    let bytes = text.len();
    // Slow clients cannot hold a task forever; reconnect gets a fresh snapshot.
    if matches!(
        tokio::time::timeout(Duration::from_secs(10), ws.send(Message::Text(text.into()))).await,
        Ok(Ok(()))
    ) {
        st.live.diagnostics.sent(samples, bytes);
        true
    } else {
        false
    }
}
pub async fn serve(st: Arc<ApiState>, mut ws: WebSocket, mut watch: Watch) {
    let mut connection = crate::diagnostics::Connection::new(st.live.clone());
    let mut rx = st.live.tx.subscribe();
    let mut selected = HashSet::new();
    let mut revision = 0;
    let mut pending = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    if !send(
        &st,
        &mut ws,
        json!({"revision": revision, "snapshot": []}),
        0,
    )
    .await
    {
        return;
    }
    loop {
        tokio::select! {
            msg = ws.recv() => match msg {
                Some(Ok(Message::Text(text))) => {
                    let selection = serde_json::from_str::<Selection>(&text).map_err(|_| "expected {tags: [...], revision: number}").and_then(Selection::validate);
                    match selection {
                        Ok((tags, next)) if next > revision => {
                            selected = tags; revision = next; pending.clear();
                            connection.select(selected.len());
                            let rows = snapshot(&st, &selected, watch.scope()); let count = rows.len();
                            if !send(&st, &mut ws, json!({"revision": revision, "snapshot": rows}), count).await { return; }
                        },
                        Ok(_) => {}, // obsolete selection
                        Err(error) => if !send(&st, &mut ws, json!({"error": error}), 0).await { return; },
                    }
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {},
            },
            msg = rx.recv() => match msg {
                Ok(batch) => for u in batch.iter().filter(|u| selected.contains(u.tag.as_ref()) && watch.sees_tag(&u.tag)) { pending.insert(u.tag.clone(), u.sample.clone()); },
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    st.live.diagnostics.lagged(); pending.clear();
                    let rows = snapshot(&st, &selected, watch.scope()); let count = rows.len();
                    if !send(&st, &mut ws, json!({"revision": revision, "snapshot": rows}), count).await { return; }
                },
                Err(_) => return,
            },
            _ = tick.tick() => {
                if watch.changed() {
                    pending.clear();
                    let rows = snapshot(&st, &selected, watch.scope()); let count = rows.len();
                    if !send(&st, &mut ws, json!({"revision": revision, "snapshot": rows}), count).await { return; }
                }
                if !pending.is_empty() {
                    let rows: Vec<_> = pending.drain().map(|(t,s)| sample_json(&t,&s)).collect(); let count = rows.len();
                    if !send(&st, &mut ws, json!({"revision": revision, "updates": rows}), count).await { return; }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_bounded_and_deduplicated() {
        let s: Selection = serde_json::from_str(r#"{"tags":["A.PV","A.PV","B.PV"],"revision":1}"#)
            .expect("valid test selection");
        assert_eq!(s.validate().expect("valid test selection").0.len(), 2);
        assert!(Selection {
            tags: vec!["".into()],
            revision: 1
        }
        .validate()
        .is_err());
        assert!(Selection {
            tags: vec!["x".into(); 50_001],
            revision: 1
        }
        .validate()
        .is_err());
        assert!(Selection {
            tags: vec![],
            revision: 1
        }
        .validate()
        .expect("valid test selection")
        .0
        .is_empty());
    }
}

#[cfg(test)]
mod socket_tests {
    use super::*;
    use crate::test_support;
    use futures_util::{SinkExt, StreamExt};
    use skipper_core::{Sample, Value};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{client::IntoClientRequest, Message as ClientMessage},
    };
    #[tokio::test]
    async fn scoped_snapshot_updates_unsubscribe_and_legacy() {
        let st = test_support::state(String::new());
        st.live.values.write().expect("values").insert(
            Arc::from("A.PV"),
            Sample::good(Value::Int(1), chrono::Utc::now()),
        );
        st.live.values.write().expect("values").insert(
            Arc::from("B.PV"),
            Sample::good(Value::Int(2), chrono::Utc::now()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let app = crate::api::router(st.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        let mut req = format!("ws://{addr}/api/ws?scoped=true")
            .into_client_request()
            .expect("request");
        req.headers_mut().insert(
            "authorization",
            test_support::headers("viewer")["authorization"].clone(),
        );
        let (mut ws, _) = connect_async(req).await.expect("ws");
        let first = ws.next().await.expect("message").expect("message");
        let first: serde_json::Value =
            serde_json::from_str(first.to_text().expect("text")).expect("json");
        assert_eq!(first["snapshot"], json!([]));
        ws.send(ClientMessage::Text(
            json!({"tags":["A.PV"],"revision":1}).to_string().into(),
        ))
        .await
        .expect("send");
        let m = ws.next().await.expect("message").expect("message");
        let m: serde_json::Value = serde_json::from_str(m.to_text().expect("text")).expect("json");
        assert_eq!(m["snapshot"].as_array().expect("array").len(), 1);
        assert_eq!(m["snapshot"][0]["tag"], "A.PV");
        st.live.apply(Arc::new(vec![
            skipper_s7::TagUpdate {
                device: Arc::from("PLC1"),
                tag: Arc::from("B.PV"),
                sample: Sample::good(Value::Int(3), chrono::Utc::now()),
            },
            skipper_s7::TagUpdate {
                device: Arc::from("PLC1"),
                tag: Arc::from("A.PV"),
                sample: Sample::good(Value::Int(4), chrono::Utc::now()),
            },
        ]));
        let m = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("timeout")
            .expect("message")
            .expect("message");
        let m: serde_json::Value = serde_json::from_str(m.to_text().expect("text")).expect("json");
        assert_eq!(m["updates"].as_array().expect("array").len(), 1);
        assert_eq!(m["updates"][0]["v"].as_f64(), Some(4.0));
        ws.send(ClientMessage::Text(
            json!({"tags":[],"revision":2}).to_string().into(),
        ))
        .await
        .expect("send");
        let m = ws.next().await.expect("message").expect("message");
        let m: serde_json::Value = serde_json::from_str(m.to_text().expect("text")).expect("json");
        assert_eq!(m["snapshot"], json!([]));
        let mut req = format!("ws://{addr}/api/ws")
            .into_client_request()
            .expect("request");
        req.headers_mut().insert(
            "authorization",
            test_support::headers("viewer")["authorization"].clone(),
        );
        let (mut legacy, _) = connect_async(req).await.expect("legacy");
        let m = legacy.next().await.expect("message").expect("message");
        let m: serde_json::Value = serde_json::from_str(m.to_text().expect("text")).expect("json");
        assert_eq!(m["snapshot"].as_array().expect("array").len(), 2);
        ws.close(None).await.expect("close");
        legacy.close(None).await.expect("close");
        server.abort();
    }
}
