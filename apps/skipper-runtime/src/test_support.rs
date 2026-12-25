//! Shared test state; never connects to a real PLC.
use crate::{
    api::{ApiState, Live},
    auth::{Authenticator, Role, User},
};
use axum::http::HeaderMap;
use base64::Engine;
use std::{sync::Arc, time::Duration};
pub fn state(conn: String) -> Arc<ApiState> {
    let cfg: crate::config::Config = toml::from_str("[historian]\nconn='unused'").expect("config");
    let hash = crate::auth::hash_password("test").expect("hash");
    Arc::new(ApiState {
        live: Live::new(false),
        auth: Authenticator::new(vec![
            User {
                name: "engineer".into(),
                password_hash: hash.clone(),
                role: Role::Engineer,
                language: None,
                custom_role: None,
            },
            User {
                name: "viewer".into(),
                password_hash: hash,
                role: Role::Viewer,
                language: None,
                custom_role: None,
            },
        ]),
        sessions: Arc::new(crate::session::Sessions::new(
            Duration::from_secs(60),
            Duration::from_secs(600),
            None,
            false,
        )),
        closed: None,
        engineering: None,
        rights: crate::rights::Rights::new(false),
        audit: crate::Audit::new(None, None, "test".into()),
        audit_log: None,
        historian_conn: conn,
        config: None,
        config_conn: None,
        node: "test".into(),
        deploy_node: "test".into(),
        link_token: None,
        i18n: Arc::new(crate::i18n::Catalogs::load(&Default::default()).expect("catalogs")),
        mqtt_prefix: None,
        environments: crate::environments::Environments::new(&cfg),
        secrets: Default::default(),
    })
}
pub fn headers(user: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        "authorization",
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:test"))
        )
        .parse()
        .expect("header"),
    );
    h
}
pub async fn body(r: axum::response::Response) -> serde_json::Value {
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 1024 * 1024)
        .await
        .expect("body");
    assert!(
        status.is_success(),
        "{status}: {}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).expect("json")
}
/// An S7 device `PLC1` with one scan group.
pub fn device(
    addr: std::net::SocketAddr,
    interval: Duration,
    tags: Vec<skipper_s7::TagDef>,
) -> skipper_model::runtime::DeviceConfig {
    use skipper_driver::{ScanGroup, TagDef};
    use skipper_model::{runtime, TagAddress};
    runtime::DeviceConfig {
        name: "PLC1".into(),
        link: runtime::Link::s7(skipper_s7::LinkConfig::new(addr, 0, 2)),
        groups: vec![ScanGroup {
            name: "default".into(),
            interval,
            tags: tags
                .into_iter()
                .map(|t| TagDef::new(t.name, TagAddress::S7(t.address)))
                .collect(),
        }],
    }
}
