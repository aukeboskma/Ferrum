//! The logo, for the header of every screen and the browser tab. The files are in `assets/`.
//!
//! | Route              | Role | What                          |
//! |--------------------|------|-------------------------------|
//! | `GET /logo.svg`    | -    | Logo, also on the login page  |
//! | `GET /icon.svg`    | -    | Icon of the browser tab       |
//! | `GET /favicon.ico` | -    | The same, for older browsers  |

use crate::api::ApiState;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use std::sync::Arc;

fn image(kind: &'static str, data: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "max-age=3600"),
        ],
        data,
    )
        .into_response()
}

pub fn routes() -> Router<Arc<ApiState>> {
    const SVG: &str = "image/svg+xml";
    Router::new()
        .route(
            "/logo.svg",
            get(|| async { image(SVG, include_bytes!("../../../assets/logo.svg")) }),
        )
        .route(
            "/icon.svg",
            get(|| async { image(SVG, include_bytes!("../../../assets/icon.svg")) }),
        )
        .route(
            "/favicon.ico",
            get(|| async { image("image/x-icon", include_bytes!("../../../assets/icon.ico")) }),
        )
}
