//! Engineering on a server of its own: a screen server that leaves it to another one.
//!
//! With `[api] engineering = "https://…"` this screen server is for operating, analysis,
//! recipes and administration only. The pages of the workspace Engineering send a browser on to
//! that server, and the API refuses what they need, also for an engineer. The server that it
//! points to is an ordinary screen server without this setting.
//!
//! A new engineering screen or API goes in the lists below; a test compares the pages with
//! `web/workspaces.js`.

use crate::api::ApiState;
use crate::config::Config;
use anyhow::{bail, Result};
use axum::extract::State;
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use serde_json::json;
use std::sync::Arc;

const PAGES: &[&str] = &[
    "/ide",
    "/eng",
    "/hmi/edit",
    "/hmi/layout",
    "/io",
    "/calc",
    "/packages",
    // Dividing the PLCs over the servers is part of deploying.
    "/nodes",
];
/// With everything below them.
const API: &[&str] = &[
    "/api/eng",
    "/api/ide",
    "/api/calc",
    "/api/trend/calc/save",
    "/api/packages",
    "/api/nodes",
    // An extra environment has its own engineering, so it does not belong here either.
    "/api/environments/create",
];
/// Reading these is for the process displays; changing them is engineering.
const CHANGES: &[&str] = &["/api/hmi", "/api/theme"];

pub struct Elsewhere {
    /// Without a slash at the end.
    url: String,
}

impl Elsewhere {
    /// `None`: engineering is done on this server.
    pub fn new(cfg: &Config) -> Result<Option<Elsewhere>> {
        let Some(url) = cfg.api.as_ref().and_then(|a| a.engineering.as_deref()) else {
            return Ok(None);
        };
        if !cfg.config_db.as_ref().is_some_and(|c| c.screen) {
            bail!("[api] engineering is only for a screen server");
        }
        let right = url.parse::<Uri>().is_ok_and(|u| {
            matches!(u.scheme_str(), Some("https" | "http"))
                && u.host().is_some_and(|h| !h.is_empty())
                && u.path() == "/"
                && u.query().is_none()
        });
        if !right {
            bail!("[api] engineering: `{url}` is not like https://host:8443");
        }
        Ok(Some(Elsewhere {
            url: url.trim_end_matches('/').to_string(),
        }))
    }

    /// `Some`: the answer to a request that belongs on the engineering server.
    pub fn refuse(&self, method: &Method, uri: &Uri, headers: &HeaderMap) -> Option<Response> {
        let path = uri.path();
        let below = |list: &[&str]| {
            list.iter().any(|p| {
                path.strip_prefix(p)
                    .is_some_and(|r| r.is_empty() || r.starts_with('/'))
            })
        };
        let page = PAGES.contains(&path);
        if !page
            && !below(API)
            && (matches!(*method, Method::GET | Method::HEAD) || !below(CHANGES))
        {
            return None;
        }
        if page && *method == Method::GET && crate::session::wants_html(headers) {
            let to = format!(
                "{}{}",
                self.url,
                uri.path_and_query().map_or("/", |p| p.as_str())
            );
            return Some(
                ([(header::CACHE_CONTROL, "no-store")], Redirect::to(&to)).into_response(),
            );
        }
        let text = format!("engineering is not done on this server; use {}", self.url);
        Some((StatusCode::FORBIDDEN, text).into_response())
    }
}

/// `/workspaces.js`; its first line tells the screens where engineering is, before they draw.
pub async fn workspaces(State(st): State<Arc<ApiState>>) -> Response {
    let url = st.engineering.as_ref().map(|e| &e.url);
    let js = format!(
        "window.SKIPPER_ENGINEERING = {};\n{}",
        json!(url),
        include_str!("../web/workspaces.js")
    );
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        js,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{headers, state};
    use axum::body::Body;
    use axum::extract::Request;
    use tower::ServiceExt;

    type St = Arc<ApiState>;

    fn config(engineering: &str, db: &str) -> Config {
        let text = format!(
            "[historian]\nconn='x'\n[api]\nbind='x'\nengineering='{engineering}'\n[config_db]\nconn='x'\nnode='screen-1'\n{db}"
        );
        toml::from_str(&text).unwrap_or_else(|e| panic!("{e}"))
    }

    fn screen_server() -> St {
        let mut st = Arc::into_inner(state("unused".into())).unwrap_or_else(|| panic!("shared"));
        st.engineering = Elsewhere::new(&config("https://192.0.2.2:8443/", "screen=true"))
            .unwrap_or_else(|e| panic!("{e:#}"));
        Arc::new(st)
    }

    async fn ask(st: &St, method: &str, path: &str, html: bool) -> Response {
        let mut r = Request::new(Body::empty());
        *r.method_mut() = method.parse().unwrap_or_else(|e| panic!("{method}: {e}"));
        *r.uri_mut() = path.parse().unwrap_or_else(|e| panic!("{path}: {e}"));
        *r.headers_mut() = headers("engineer");
        if html {
            r.headers_mut()
                .insert("accept", header::HeaderValue::from_static("text/html,*/*"));
        }
        match crate::api::router(st.clone()).oneshot(r).await {
            Ok(r) => r,
            Err(e) => match e {},
        }
    }

    /// The addresses of the workspace Engineering in the menu.
    fn menu() -> Vec<&'static str> {
        let js = include_str!("../web/workspaces.js");
        let from = js.find("id: 'engineering'").expect("engineering");
        let to = js.find("id: 'administration'").expect("administration");
        js[from..to]
            .split('\'')
            .filter(|s| s.starts_with('/') && !s.contains('#'))
            .collect()
    }

    #[tokio::test]
    async fn every_engineering_page_is_on_the_other_server() {
        let st = screen_server();
        let pages = menu();
        assert!(pages.len() >= 7, "{pages:?}");
        for page in pages.iter().chain(PAGES) {
            let r = ask(&st, "GET", &format!("{page}?d=Tank%201"), true).await;
            assert_eq!(r.status(), StatusCode::SEE_OTHER, "{page}");
            assert_eq!(
                r.headers()["location"],
                format!("https://192.0.2.2:8443{page}?d=Tank%201")
            );
            let r = ask(&st, "GET", page, false).await;
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "{page}");
        }
    }

    #[tokio::test]
    async fn the_api_of_engineering_is_closed_also_for_an_engineer() {
        let st = screen_server();
        for (method, path) in [
            ("GET", "/api/eng/model"),
            ("POST", "/api/eng/save"),
            ("POST", "/api/eng/deploy"),
            ("POST", "/api/eng/deploy/objects"),
            ("POST", "/api/eng/io/save"),
            ("POST", "/api/ide/folders"),
            ("POST", "/api/hmi/save"),
            ("POST", "/api/hmi/release"),
            ("POST", "/api/hmi/remove"),
            ("POST", "/api/hmi/objects"),
            ("PUT", "/api/theme"),
            ("GET", "/api/packages"),
            ("POST", "/api/packages/3/status"),
            ("POST", "/api/calc/fill"),
            ("POST", "/api/trend/calc/save"),
            ("PUT", "/api/nodes/devices"),
            ("POST", "/api/environments/create"),
        ] {
            let r = ask(&st, method, path, false).await;
            let status = r.status();
            let text = axum::body::to_bytes(r.into_body(), 1 << 20).await;
            let text = String::from_utf8_lossy(&text.expect("body")).into_owned();
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
            assert!(text.contains("https://192.0.2.2:8443"), "{path}: {text}");
        }
    }

    #[tokio::test]
    async fn the_rest_stays() {
        let st = screen_server();
        for path in [
            "/hmi",
            "/alarms",
            "/trend",
            "/recipes",
            "/users",
            "/stations",
            "/environments",
        ] {
            assert_eq!(
                ask(&st, "GET", path, true).await.status(),
                StatusCode::OK,
                "{path}"
            );
        }
        for (method, path) in [
            ("GET", "/api/values"),
            ("GET", "/api/hmi/list"),
            ("GET", "/api/theme"),
            ("GET", "/api/environments"),
            ("POST", "/api/trend/calc"),
            ("POST", "/api/write"),
        ] {
            let status = ask(&st, method, path, false).await.status();
            assert_ne!(status, StatusCode::FORBIDDEN, "{method} {path}");
            assert_ne!(status, StatusCode::NOT_FOUND, "{method} {path}");
        }
    }

    #[tokio::test]
    async fn the_menu_knows_where_engineering_is() {
        for (st, first) in [
            (
                screen_server(),
                r#"window.SKIPPER_ENGINEERING = "https://192.0.2.2:8443";"#,
            ),
            (state("unused".into()), "window.SKIPPER_ENGINEERING = null;"),
        ] {
            let r = ask(&st, "GET", "/workspaces.js", false).await;
            let js = axum::body::to_bytes(r.into_body(), 1 << 20)
                .await
                .expect("body");
            let js = String::from_utf8_lossy(&js);
            assert_eq!(js.lines().next(), Some(first));
        }
    }

    #[tokio::test]
    async fn without_an_engineering_server_nothing_changes() {
        let st = state("unused".into());
        let r = ask(&st, "GET", "/ide", true).await;
        assert_ne!(r.status(), StatusCode::SEE_OTHER);
        let cfg: Config = toml::from_str("[historian]\nconn='x'").expect("config");
        assert!(Elsewhere::new(&cfg).expect("config").is_none());
    }

    #[test]
    fn only_a_screen_server_and_a_whole_address() {
        assert!(Elsewhere::new(&config("https://192.0.2.2:8443", "")).is_err());
        for wrong in ["192.0.2.2:8443", "https://192.0.2.2/ide", "ftp://a", ""] {
            assert!(
                Elsewhere::new(&config(wrong, "screen=true")).is_err(),
                "{wrong}"
            );
        }
    }
}
