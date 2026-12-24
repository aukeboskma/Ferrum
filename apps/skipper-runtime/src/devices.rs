//! `GET /devices.js`: what the engineering screens know about each kind of device.
//!
//! One file per kind in `web/`, sent as one script. The kinds are shown in this order.

use crate::api::ApiState;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use std::sync::Arc;

pub const SCRIPTS: &[(&str, &str)] = &[
    ("devices.js", include_str!("../web/devices.js")),
    ("device-opcua.js", include_str!("../web/device-opcua.js")),
    ("device-fetch.js", include_str!("../web/device-fetch.js")),
    // S7 stays first: a new device starts as the first kind.
    ("device-snmp.js", include_str!("../web/device-snmp.js")),
    ("device-s7.js", include_str!("../web/device-s7.js")),
    ("device-dali.js", include_str!("../web/device-dali.js")),
    ("device-modbus.js", include_str!("../web/device-modbus.js")),
    ("device-mqtt.js", include_str!("../web/device-mqtt.js")),
];

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/devices.js", get(script))
}

async fn script() -> impl IntoResponse {
    let code: Vec<&str> = SCRIPTS.iter().map(|(_, code)| *code).collect();
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        code.join("\n"),
    )
}
