//! Several nodes on one configuration: each reads its own PLCs (see `skipper_config::nodes`).
//!
//! | Route                    | Role     | What                                              |
//! |--------------------------|----------|---------------------------------------------------|
//! | `GET /nodes`             | engineer | Screen: which PLC belongs to which node           |
//! | `GET /api/nodes`         | engineer | Nodes, PLCs, and what goes over from node to node |
//! | `PUT /api/nodes/devices` | engineer | Assign PLCs; works after the next deploy; audited |
//! | `PUT /api/nodes/scripts` | engineer | Choose who runs the scripts; the same           |
//! | `DELETE /api/nodes/{name}` | engineer | Take an unused node off the list; audited       |

use crate::api::{Live, TagInfo};
use crate::eng::{engineer, fail, St};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use skipper_audit::{AuditEvent, Category};
use skipper_config::nodes::Refused;
use skipper_config::{ConfigError, ConfigStore};
use skipper_model::deploy::Model;
use skipper_model::placement::{crossings, Placement};
use skipper_model::runtime::BatchUnit;
use skipper_model::runtime::DeviceConfig;
use skipper_model::{ResolvedScript, ResolvedTag, Resolver};
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;
use tracing::warn;

/// The part of the deployment that other nodes run.
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    /// Objects of this node.
    pub objects: HashSet<String>,
    /// Tags of other nodes.
    elsewhere: HashSet<String>,
    /// This is the default node: it also looks after what belongs to nobody.
    default: bool,
}

impl Share {
    /// Keep only the part of `node` in the lists.
    pub fn split(
        p: &Placement,
        node: &str,
        model: &Model,
        drivers: &mut Vec<DeviceConfig>,
        tags: &mut Vec<ResolvedTag>,
        scripts: &mut Vec<ResolvedScript>,
        batch: &mut Vec<BatchUnit>,
    ) -> Share {
        let homes = p.homes(model, tags);
        let here = |object: &str| homes.get(object).is_none_or(|n| *n == node);
        drivers.retain(|d| p.owner(&d.name) == node);
        scripts.retain(|s| p.scripts.is_none() && here(&s.instance));
        batch.retain(|b| here(&b.0));
        let (own, other): (Vec<_>, Vec<_>) = std::mem::take(tags)
            .into_iter()
            .partition(|t| p.node_of(t, &homes) == node);
        *tags = own;
        Share {
            objects: homes
                .iter()
                .filter(|(_, n)| **n == node)
                .map(|(o, _)| o.to_string())
                .collect(),
            elsewhere: other.into_iter().map(|t| t.name).collect(),
            default: p.default_node == node,
        }
    }
}

/// Say of every internal tag which node keeps it: the node of its object.
pub fn name_internal(p: Option<&Placement>, node: &str, model: &Model, tags: &mut [ResolvedTag]) {
    if tags.iter().all(|t| t.internal.is_none()) {
        return;
    }
    let homes = p.map(|p| p.homes(model, tags)).unwrap_or_default();
    for t in tags.iter_mut().filter(|t| t.internal.is_some()) {
        let home = p.map_or(node, |p| p.node_of(t, &homes));
        t.device = Some(skipper_model::internal::device_on(home));
    }
}

/// Which stored alarms this node takes over when it becomes active or gets a PLC.
pub struct AlarmScope<'a> {
    pub node: &'a str,
    pub share: Option<&'a Share>,
    /// Own tags that another node still reads.
    pub waiting: HashSet<&'a str>,
    pub own: HashSet<&'a str>,
}

impl<'a> AlarmScope<'a> {
    pub fn new(
        node: &'a str,
        share: Option<&'a Share>,
        tags: &'a [TagInfo],
        withheld: &[String],
    ) -> Self {
        let (waiting, own): (Vec<_>, Vec<_>) =
            tags.iter().partition(|t| withheld.contains(&t.device));
        let names = |l: Vec<&'a TagInfo>| l.into_iter().map(|t| t.name.as_str()).collect();
        AlarmScope {
            node,
            share,
            waiting: names(waiting),
            own: names(own),
        }
    }

    /// `written_by`: the node that stored it. An alarm of a tag that no longer exists goes to
    /// the node that had it, which then takes it off the list.
    pub fn takes(&self, tag: &str, written_by: Option<&str>) -> bool {
        if self.waiting.contains(tag) {
            return false;
        }
        if self.own.contains(tag) {
            return true;
        }
        match self.share {
            // From before the nodes were stored. A node without a deployment has nothing yet, so
            // those are of another one.
            None => written_by.map_or(!self.own.is_empty(), |n| n == self.node),
            Some(s) => {
                !s.elsewhere.contains(tag) && written_by.map_or(s.default, |n| n == self.node)
            }
        }
    }
}

/// Tags that moved to another node take their alarms along, without a transition.
pub fn hand_over(live: &Live, share: Option<&Share>) {
    if let (Some(s), Ok(mut e)) = (share, live.alarms.lock()) {
        e.hand_over(|tag| s.elsewhere.contains(tag));
    }
}

/// Claim the PLCs this node is going to read. Returns the ones it must leave alone, because
/// another node still reads them. `before`: the answer to keep when the database is silent.
pub async fn claim(
    store: &ConfigStore,
    node: &str,
    names: &[String],
    ttl: Duration,
    wait: Duration,
    before: &[String],
) -> Vec<String> {
    let error = match tokio::time::timeout(wait, store.claim_devices(node, names, ttl)).await {
        Ok(Ok(taken)) => {
            for t in taken.iter().filter(|t| !before.contains(&t.device)) {
                warn!(plc = %t.device, node = %t.node, "another node still reads this PLC: waiting for it");
            }
            return taken.into_iter().map(|t| t.device).collect();
        }
        Ok(Err(e)) => e.to_string(),
        Err(_) => "no answer".to_string(),
    };
    warn!(%error, "could not claim the PLCs of this node");
    before.to_vec()
}

pub fn routes() -> Router<St> {
    Router::new()
        .route("/nodes", get(page))
        .route("/api/nodes", get(list))
        .route("/api/nodes/devices", put(assign))
        .route("/api/nodes/scripts", put(choose_scripts))
        .route("/api/nodes/{name}", delete(remove))
}

async fn page(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = crate::api::require(&st, &headers, crate::auth::Role::Engineer) {
        return r;
    }
    Html(include_str!("../web/nodes.html")).into_response()
}

async fn list(State(st): State<St>, headers: HeaderMap) -> Response {
    let (_, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    match overview(&store, &st.node).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => fail(e),
    }
}

async fn overview(store: &ConfigStore, node: &str) -> Result<serde_json::Value, ConfigError> {
    let model = store.configured().await?;
    let nodes = store.nodes().await?;
    let script_nodes = store.script_nodes().await?;
    let placement = store.placement().await?.unwrap_or_else(|| Placement {
        default_node: node.to_string(),
        ..Default::default()
    });
    let claims: BTreeMap<String, String> = store
        .claims()
        .await?
        .into_iter()
        .map(|c| (c.device, c.node))
        .collect();
    let invalid = |e| ConfigError::Invalid(vec![e]);
    let tags = Resolver::new(&model.templates, &model.instances)
        .and_then(|r| r.all_tags())
        .map_err(invalid)?;
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for t in tags.iter().filter(|t| t.address.is_some()) {
        *count
            .entry(t.device.as_deref().unwrap_or_default())
            .or_default() += 1;
    }
    let mut pending = false;
    for n in &nodes {
        pending |= store.deployed_placement(&n.name).await?.as_ref() != Some(&placement);
    }
    let mut devices: Vec<_> = model
        .devices
        .iter()
        .map(|d| {
            json!({
                "name": d.name, "enabled": d.enabled, "node": placement.owner(&d.name),
                "read_by": claims.get(&d.name), "tags": count.get(d.name.as_str()).copied().unwrap_or(0),
            })
        })
        .collect();
    let calculated = tags.iter().filter(|t| t.calc.is_some()).count();
    if calculated > 0 {
        // Assigned like a PLC, so that a server can do nothing but calculate.
        let name = skipper_model::calc::DEVICE;
        devices.push(json!({
            "name": name, "enabled": true, "calculated": true, "node": placement.owner(name),
            "read_by": claims.get(name), "tags": calculated,
        }));
    }
    Ok(json!({
        "node": node,
        "nodes": nodes,
        "devices": devices,
        "pending": pending && (nodes.len() > 1 || !script_nodes.is_empty()),
        "script_nodes": script_nodes,
        "scripts": placement.scripts,
        "crossings": crossings(&model, &placement).map_err(invalid)?,
    }))
}

fn refused(r: Refused) -> Response {
    (StatusCode::CONFLICT, Json(r)).into_response()
}

async fn assign(
    State(st): State<St>,
    headers: HeaderMap,
    Json(devices): Json<BTreeMap<String, String>>,
) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let before = match store.placement().await {
        Ok(p) => p.unwrap_or_default(),
        Err(e) => return fail(e),
    };
    match store.assign(&devices).await {
        Ok(Ok(())) => {
            let events = devices
                .iter()
                .filter(|(d, n)| before.owner(d) != n.as_str())
                .map(|(d, n)| {
                    AuditEvent::new(Category::Engineering, "assign_plc", &user)
                        .object(d.clone())
                        .change(Some(json!(before.owner(d))), Some(json!(n)))
                })
                .collect();
            st.audit.record_many(events).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(Err(r)) => refused(r),
        Err(e) => fail(e),
    }
}

#[derive(Deserialize)]
struct Scripts {
    /// `None`: every node runs its own.
    node: Option<String>,
}

async fn choose_scripts(
    State(st): State<St>,
    headers: HeaderMap,
    Json(to): Json<Scripts>,
) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let before = match store.placement().await {
        Ok(p) => p.unwrap_or_default().scripts,
        Err(e) => return fail(e),
    };
    match store.choose_script_node(to.node.as_deref()).await {
        Ok(Ok(())) => {
            if before != to.node {
                let e = AuditEvent::new(Category::Engineering, "assign_scripts", &user)
                    .object("scripts")
                    .change(Some(json!(before)), Some(json!(to.node)));
                st.audit.record(e).await;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(Err(r)) => refused(r),
        Err(e) => fail(e),
    }
}

async fn remove(State(st): State<St>, headers: HeaderMap, Path(name): Path<String>) -> Response {
    let (user, store) = match engineer(&st, &headers) {
        Ok(x) => x,
        Err(r) => return r,
    };
    match store.remove_node(&name).await {
        Ok(Ok(())) => {
            st.audit
                .record(AuditEvent::new(Category::Engineering, "remove_node", &user).object(name))
                .await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(Err(r)) => refused(r),
        Err(e) => fail(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope<'a>(share: Option<&'a Share>, own: &[&'a str], waiting: &[&'a str]) -> AlarmScope<'a> {
        AlarmScope {
            node: "plc-2",
            share,
            own: own.iter().copied().collect(),
            waiting: waiting.iter().copied().collect(),
        }
    }

    #[test]
    fn a_node_leaves_the_alarms_of_other_nodes_alone() {
        let mut share = Share {
            objects: HashSet::new(),
            elsewhere: ["TA1.Level".to_string()].into(),
            default: false,
        };
        let s = scope(Some(&share), &["TA2.Level"], &["TA3.Level"]);
        // Its own, whoever wrote it: the PLC may have moved here.
        assert!(s.takes("TA2.Level", Some("plc-1")));
        // Of another node, even when this one had it before.
        assert!(!s.takes("TA1.Level", Some("plc-1")));
        assert!(!s.takes("TA1.Level", Some("plc-2")));
        // Not yet: the other node still reads that PLC.
        assert!(!s.takes("TA3.Level", Some("plc-1")));
        // A tag that is gone: the node that had it cleans up.
        assert!(s.takes("Old.Level", Some("plc-2")));
        assert!(!s.takes("Old.Level", Some("plc-1")));
        assert!(!s.takes("Old.Level", None));
        share.default = true;
        assert!(scope(Some(&share), &[], &[]).takes("Old.Level", None));
        // The only node cleans up; a new one that has no deployment yet does not.
        assert!(scope(None, &["TA2.Level"], &[]).takes("Old.Level", None));
        assert!(!scope(None, &[], &[]).takes("TA1.Level", None));
    }
}
