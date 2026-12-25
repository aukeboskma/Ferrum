//! The tour that explains a screen to new users, see `docs/tour.md`.
//!
//! | Route                | Role | What                                                       |
//! |----------------------|------|------------------------------------------------------------|
//! | `GET /tour.js`       | -    | The footer with the button *Tour* on every screen, and the tour itself |
//! | `GET /tour-steps.js` | -    | What it points at, per screen                              |

use crate::api::ApiState;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use std::sync::Arc;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/tour.js", get(|| script(include_str!("../web/tour.js"))))
        .route(
            "/tour-steps.js",
            get(|| script(include_str!("../web/tour-steps.js"))),
        )
}

async fn script(source: &'static str) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        source,
    )
}
