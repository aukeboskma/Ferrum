//! A server that reads PLCs, in a plant with screen servers, shows no screens.
//!
//! With `[api] screens = ["https://…"]` there is no operating, analysis or engineering here,
//! for nobody: only the page *Status of this server* ([`page`]), which changes nothing. The
//! rest of the API answers 401 with the address of the screen servers. What other servers need
//! stays open ([`crate::link`]), so the screen servers notice nothing.

mod page;

use crate::config::Config;
use anyhow::{bail, Result};
use axum::extract::Query;
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;
use serde_json::json;

pub use page::routes;

/// For logging in, for the status page, and for the other servers.
const OPEN: &[&str] = &[
    crate::link::ROUTE,
    page::PAGE,
    "/api/server",
    "/api/server/points",
    "/api/server/logs",
    "/login",
    "/api/login",
    "/api/logout",
    "/api/environment",
    "/api/i18n",
    "/environment.js",
    "/i18n.js",
    "/login-flow.js",
    "/icon.svg",
    "/logo.svg",
    "/style.css",
];

pub struct Closed {
    /// Without a slash at the end, the preferred one first.
    screens: Vec<String>,
}

impl Closed {
    /// `None`: this server shows its screens.
    pub fn new(cfg: &Config) -> Result<Option<Closed>> {
        let screens = cfg.api.as_ref().map_or(&[][..], |a| &a.screens);
        if screens.is_empty() {
            return Ok(None);
        }
        if cfg.config_db.as_ref().is_some_and(|c| c.screen) {
            bail!("[api] screens is for the servers that read PLCs, not for a screen server");
        }
        for s in screens {
            if !is_address(s) {
                bail!("[api] screens: `{s}` is not like https://host:8443");
            }
        }
        Ok(Some(Closed {
            screens: screens
                .iter()
                .map(|s| s.trim_end_matches('/').to_string())
                .collect(),
        }))
    }

    /// `Some`: the answer to a request that has no business here.
    pub fn refuse(&self, method: &Method, uri: &Uri, headers: &HeaderMap) -> Option<Response> {
        let browser = method == Method::GET && crate::session::wants_html(headers);
        // The Windows client asks for the screens of a workstation, if need be after its login.
        if browser && wants_station(uri) {
            return Some(self.client());
        }
        let path = uri.path();
        if OPEN.contains(&path) || path.starts_with("/api/i18n/") {
            return None;
        }
        if browser {
            return Some(Redirect::to(page::PAGE).into_response());
        }
        let text = format!(
            "this server reads PLCs and shows no screens; use {}",
            self.screens.join(" or ")
        );
        Some((StatusCode::UNAUTHORIZED, text).into_response())
    }

    /// The client goes to another server of its list, or its user reads which one it must be.
    fn client(&self) -> Response {
        let data = json!(self.screens).to_string().replace('<', "\\u003c");
        let html = include_str!("../web/closed.html").replace("/*SCREENS*/[]", &data);
        ([(header::CACHE_CONTROL, "no-store")], Html(html)).into_response()
    }
}

/// Like `https://192.0.2.10:8443`, without a page.
fn is_address(url: &str) -> bool {
    url.parse::<Uri>().is_ok_and(|u| {
        matches!(u.scheme_str(), Some("https" | "http"))
            && u.host().is_some_and(|h| !h.is_empty())
            && u.path() == "/"
            && u.query().is_none()
    })
}

fn wants_station(uri: &Uri) -> bool {
    #[derive(Deserialize)]
    struct Next {
        next: Option<String>,
    }
    let station = |page: &str| page == "/station" || page.starts_with("/station?");
    match uri.path() {
        "/login" => {
            Query::<Next>::try_from_uri(uri).is_ok_and(|q| q.0.next.is_some_and(|n| station(&n)))
        }
        path => station(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ApiState;
    use crate::test_support::{body, headers, state};
    use axum::body::Body;
    use axum::extract::Request;
    use skipper_core::{Quality, Sample, Value};
    use std::sync::Arc;
    use tower::ServiceExt;

    type St = Arc<ApiState>;

    fn closed() -> St {
        let toml = "[historian]\nconn='x'\n[api]\nbind='x'\nscreens=['https://192.0.2.1:8443/']";
        let cfg: Config = toml::from_str(toml).unwrap_or_else(|e| panic!("{e}"));
        let mut st = Arc::into_inner(state("unused".into())).unwrap_or_else(|| panic!("shared"));
        st.closed = Closed::new(&cfg).unwrap_or_else(|e| panic!("{e:#}"));
        Arc::new(st)
    }

    async fn ask(st: &St, method: &str, path: &str, html: bool, more: HeaderMap) -> Response {
        let mut r = Request::new(Body::empty());
        *r.method_mut() = method.parse().unwrap_or_else(|e| panic!("{method}: {e}"));
        *r.uri_mut() = path.parse().unwrap_or_else(|e| panic!("{path}: {e}"));
        *r.headers_mut() = more;
        if html {
            r.headers_mut()
                .insert("accept", header::HeaderValue::from_static("text/html,*/*"));
        }
        match crate::api::router(st.clone()).oneshot(r).await {
            Ok(r) => r,
            Err(e) => match e {},
        }
    }

    fn to(r: &Response) -> &str {
        r.headers()
            .get("location")
            .and_then(|l| l.to_str().ok())
            .unwrap_or("-")
    }

    #[tokio::test]
    async fn there_is_only_the_status_page_also_for_an_engineer() {
        let st = closed();
        for path in [
            "/",
            "/hmi?d=Tank%201",
            "/ide",
            "/trend",
            "/logs",
            "/maintenance",
        ] {
            let r = ask(&st, "GET", path, true, headers("engineer")).await;
            assert_eq!(r.status(), StatusCode::SEE_OTHER, "{path}");
            assert_eq!(to(&r), "/server", "{path}");
        }
        for (method, path) in [
            ("GET", "/api/values"),
            ("GET", "/api/ws"),
            ("GET", "/api/history"),
            ("GET", "/api/eng/model"),
            ("GET", "/api/system/logs"),
            ("POST", "/api/write"),
            ("POST", "/api/system/engines/switch"),
        ] {
            let r = ask(&st, method, path, false, headers("engineer")).await;
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
        }
        let r = ask(&st, "GET", "/server", true, headers("viewer")).await;
        assert_eq!(r.status(), StatusCode::OK);
        // Without logging in first the login screen.
        let r = ask(&st, "GET", "/server", true, HeaderMap::new()).await;
        assert_eq!(to(&r), "/login?next=/server");
    }

    #[tokio::test]
    async fn the_windows_client_hears_where_to_go() {
        let st = closed();
        for path in ["/station?station=A", "/login?next=%2Fstation%3Fstation%3DA"] {
            let r = ask(&st, "GET", path, true, HeaderMap::new()).await;
            assert_eq!(r.status(), StatusCode::OK, "{path}");
            let html = axum::body::to_bytes(r.into_body(), 1 << 20)
                .await
                .expect("body");
            assert!(String::from_utf8_lossy(&html).contains("\"https://192.0.2.1:8443\""));
        }
    }

    #[tokio::test]
    async fn what_others_need_stays_open() {
        let st = closed();
        for path in OPEN.iter().filter(|p| !p.contains("server")) {
            let r = ask(&st, "GET", path, false, HeaderMap::new()).await;
            match *path {
                // Not a WebSocket here; the question got through to the link.
                crate::link::ROUTE => assert_ne!(r.status(), StatusCode::UNAUTHORIZED),
                "/api/login" | "/api/logout" => {
                    assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED);
                }
                _ => assert_eq!(r.status(), StatusCode::OK, "{path}"),
            }
        }
    }

    #[tokio::test]
    async fn without_screen_servers_nothing_changes() {
        let open = state("unused".into());
        let r = ask(&open, "GET", "/api/values", false, headers("viewer")).await;
        assert_eq!(r.status(), StatusCode::OK);
        let r = ask(&open, "GET", "/server", true, headers("viewer")).await;
        assert_eq!(to(&r), "/");
    }

    #[tokio::test]
    async fn status_and_data_points() {
        let st = closed();
        for (name, sample) in [
            ("TA100100.Level", Some((Value::Real(42.5), Quality::Good))),
            (
                "TA100100.Temp",
                Some((Value::Real(7.0), Quality::Uncertain)),
            ),
            ("TA100200.Level", None),
        ] {
            st.live
                .tags
                .write()
                .expect("lock")
                .insert(name.into(), page::tests::tag(name));
            if let Some((v, q)) = sample {
                let s = Sample {
                    value: Some(v),
                    quality: q,
                    timestamp: chrono::Utc::now(),
                };
                st.live.values.write().expect("lock").insert(name.into(), s);
            }
        }
        let get = |path| ask(&st, "GET", path, false, headers("viewer"));
        let s = body(get("/api/server").await).await;
        assert_eq!(
            s["points"],
            json!({ "total": 3, "good": 1, "bad": 1, "none": 1 })
        );
        assert_eq!(s["screens"], json!(["https://192.0.2.1:8443"]));
        assert_eq!(s["logs"], json!(false));

        let names = |b: &serde_json::Value| -> Vec<String> {
            let rows = b["rows"].as_array().into_iter().flatten();
            rows.map(|r| r["tag"].as_str().unwrap_or("").to_string())
                .collect()
        };
        let b = body(get("/api/server/points?q=ta100100%20level").await).await;
        assert_eq!(names(&b), ["TA100100.Level"]);
        assert_eq!(
            (&b["rows"][0]["v"], &b["rows"][0]["good"]),
            (&json!(42.5), &json!(true))
        );
        let b = body(get("/api/server/points?bad=true").await).await;
        assert_eq!(names(&b), ["TA100100.Temp", "TA100200.Level"]);
        let b = body(get("/api/server/points?limit=1&offset=1").await).await;
        assert_eq!(
            (names(&b), &b["found"]),
            (vec!["TA100100.Temp".into()], &json!(3))
        );

        // The log is for engineers, as on the page Logs.
        let r = get("/api/server/logs").await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = ask(&st, "GET", "/api/server/points", false, HeaderMap::new()).await;
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn addresses() {
        for right in [
            "https://192.0.2.1:8443",
            "https://screen.example/",
            "https://[2001:db8::1]:8443",
        ] {
            assert!(is_address(right), "{right}");
        }
        for wrong in ["192.0.2.1:8443", "ftp://a", "https://a/hmi", ""] {
            assert!(!is_address(wrong), "{wrong}");
        }
    }
}
