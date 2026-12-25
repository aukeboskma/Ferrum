//! A server that reads PLCs, in a plant with screen servers, shows no screens.
//!
//! With `[api] screens = ["https://…"]` operating and engineering are closed here: a browser
//! goes to a screen server, and the API answers 401 with its address. What other servers need
//! stays open ([`crate::link`]), so the screen servers notice nothing.
//!
//! | Route              | What                                                         |
//! |--------------------|--------------------------------------------------------------|
//! | `GET /maintenance` | Log in here after all, for engineers; ends after [`PERMIT`]  |
//!
//! That is for when no screen server works. Whoever still has a session of before is not let
//! in by it, and a restart ends it too.

use crate::api::{identify, ApiState};
use crate::auth::Role;
use crate::config::Config;
use anyhow::{bail, Context, Result};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

type St = Arc<ApiState>;

/// How long an engineer can use the screens of this server after logging in here.
pub const PERMIT: Duration = Duration::from_secs(3600);
const CONNECT: Duration = Duration::from_secs(1);

/// For the login screen, and for the other servers.
const OPEN: &[&str] = &[
    crate::link::ROUTE,
    "/maintenance",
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
    /// Session token -> when it was let in.
    permits: Mutex<HashMap<String, Instant>>,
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
            address(s)
                .with_context(|| format!("[api] screens: `{s}` is not like https://host:8443"))?;
        }
        Ok(Some(Closed {
            screens: screens
                .iter()
                .map(|s| s.trim_end_matches('/').to_string())
                .collect(),
            permits: Mutex::default(),
        }))
    }

    pub fn permit(&self, token: &str) {
        if let Ok(mut p) = self.permits.lock() {
            p.retain(|_, at| at.elapsed() < PERMIT);
            p.insert(token.to_string(), Instant::now());
        }
    }

    fn permitted(&self, headers: &HeaderMap) -> bool {
        crate::session::token(headers).is_some_and(|t| {
            self.permits
                .lock()
                .is_ok_and(|p| p.get(&t).is_some_and(|at| at.elapsed() < PERMIT))
        })
    }

    /// `Some`: the answer to a request that has no business here.
    pub async fn refuse(
        &self,
        st: &ApiState,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
    ) -> Option<Response> {
        let path = uri.path();
        if OPEN.contains(&path) || path.starts_with("/api/i18n/") {
            return None;
        }
        if self.permitted(headers) && identify(st, headers).is_some_and(|x| x.1 >= Role::Engineer) {
            return None;
        }
        if method != Method::GET || !crate::session::wants_html(headers) {
            let text = format!(
                "this server reads PLCs and shows no screens; use {}",
                self.screens.join(" or ")
            );
            return Some((StatusCode::UNAUTHORIZED, text).into_response());
        }
        Some(self.elsewhere(uri).await)
    }

    /// To the same page on the first screen server that answers.
    async fn elsewhere(&self, uri: &Uri) -> Response {
        let page = wanted(uri);
        let mut up = None;
        for s in &self.screens {
            if answers(s).await {
                up = Some(format!("{s}{page}"));
                break;
            }
        }
        // The Windows client only opens servers that are in its settings, so it gets a page
        // that says so instead of a redirect.
        if let (Some(url), false) = (&up, page.starts_with("/station?")) {
            return ([(header::CACHE_CONTROL, "no-store")], Redirect::to(url)).into_response();
        }
        let data = json!({ "up": up, "screens": self.screens })
            .to_string()
            .replace('<', "\\u003c");
        let html = include_str!("../web/closed.html").replace("/*DATA*/null", &data);
        let status = match up {
            Some(_) => StatusCode::OK,
            None => StatusCode::SERVICE_UNAVAILABLE,
        };
        (status, [(header::CACHE_CONTROL, "no-store")], Html(html)).into_response()
    }
}

/// `host:port` of an address such as `https://192.0.2.10:8443`.
fn address(url: &str) -> Option<String> {
    let uri: Uri = url.parse().ok()?;
    let port = match uri.scheme_str()? {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let host = uri.host().filter(|h| !h.is_empty())?;
    (uri.path() == "/" && uri.query().is_none())
        .then(|| format!("{host}:{}", uri.port_u16().unwrap_or(port)))
}

async fn answers(url: &str) -> bool {
    let Some(a) = address(url) else { return false };
    matches!(
        tokio::time::timeout(CONNECT, TcpStream::connect(a)).await,
        Ok(Ok(_))
    )
}

/// The page that was asked for; of the login screen the one that comes after it.
fn wanted(uri: &Uri) -> String {
    #[derive(Deserialize)]
    struct Next {
        next: Option<String>,
    }
    let page = if uri.path() == "/login" {
        Query::<Next>::try_from_uri(uri)
            .ok()
            .and_then(|q| q.0.next)
            .filter(|n| n.starts_with('/'))
    } else {
        uri.path_and_query().map(|p| p.as_str().to_string())
    };
    // It was decoded, and goes into a header.
    page.unwrap_or_else(|| "/".into())
        .bytes()
        .map(|b| match b {
            b'!'..=b'~' if !b"\"<>\\^`{|}".contains(&b) => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn routes() -> Router<St> {
    Router::new().route("/maintenance", get(page))
}

async fn page(State(st): State<St>) -> Response {
    if st.closed.is_none() {
        return Redirect::to("/login").into_response();
    }
    Html(include_str!("../web/login.html")).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{headers, state};
    use axum::body::Body;
    use axum::extract::Request;
    use tokio::net::TcpListener;
    use tower::ServiceExt;

    fn closed(screens: &[&str]) -> St {
        let toml = format!("[historian]\nconn='x'\n[api]\nbind='x'\nscreens={screens:?}");
        let cfg: Config = toml::from_str(&toml).unwrap_or_else(|e| panic!("{e}"));
        let mut st = Arc::into_inner(state("unused".into())).unwrap_or_else(|| panic!("shared"));
        st.closed = Closed::new(&cfg).unwrap_or_else(|e| panic!("{e:#}"));
        Arc::new(st)
    }

    async fn ask(st: &St, path: &str, html: bool, more: HeaderMap) -> Response {
        let mut r = Request::new(Body::empty());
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

    async fn log_in(st: &St, user: &str) -> Response {
        let r = Request::builder()
            .method("POST")
            .uri("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "user": user, "password": "test" }).to_string(),
            ));
        let r = r.unwrap_or_else(|e| panic!("{e}"));
        match crate::api::router(st.clone()).oneshot(r).await {
            Ok(r) => r,
            Err(e) => match e {},
        }
    }

    #[tokio::test]
    async fn browsers_go_to_a_screen_server_that_answers() {
        let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let up = format!("http://{}", l.local_addr().expect("address"));
        let gone = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let down = format!("http://{}", gone.local_addr().expect("address"));
        drop(gone);
        let st = closed(&[&down, &format!("{up}/")]);
        for (path, there) in [
            ("/", "/"),
            ("/hmi?d=Tank%201", "/hmi?d=Tank%201"),
            ("/ide", "/ide"),
            ("/login", "/"),
            ("/login?next=%2Ftrend%3Ftag%3DTT%25201", "/trend?tag=TT%201"),
            ("/login?next=%2Fa%0D%0Ab", "/a%0D%0Ab"),
            ("/login?next=https%3A%2F%2Fevil.example", "/"),
        ] {
            let r = ask(&st, path, true, HeaderMap::new()).await;
            assert_eq!(r.status(), StatusCode::SEE_OTHER, "{path}");
            assert_eq!(to(&r), format!("{up}{there}"), "{path}");
        }
        // The client gets a page, also after its login screen.
        for path in ["/station?station=A", "/login?next=%2Fstation%3Fstation%3DA"] {
            let r = ask(&st, path, true, HeaderMap::new()).await;
            assert_eq!(r.status(), StatusCode::OK, "{path}");
        }
        let r = ask(&closed(&[&down]), "/hmi", true, HeaderMap::new()).await;
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn only_an_engineer_who_logs_in_here_gets_in() {
        let st = closed(&["https://127.0.0.1:1"]);
        for path in ["/api/values", "/api/ws", "/api/eng/model"] {
            // A password with every request does not open it either.
            let r = ask(&st, path, false, headers("engineer")).await;
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
        let cookie = |t: &str| {
            let mut h = HeaderMap::new();
            h.insert(
                "cookie",
                format!("skipper_session={t}").parse().expect("cookie"),
            );
            h
        };
        // A session from the shared database, made elsewhere or before.
        let old = st.sessions.create("engineer", None).await;
        let r = ask(&st, "/api/values", false, cookie(&old)).await;
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        assert_eq!(log_in(&st, "viewer").await.status(), StatusCode::FORBIDDEN);
        let r = log_in(&st, "engineer").await;
        assert_eq!(r.status(), StatusCode::OK);
        let set = r.headers()["set-cookie"].to_str().expect("text");
        let token = set
            .split(['=', ';'])
            .nth(1)
            .expect("a session in the cookie");
        for path in ["/api/values", "/hmi", "/ide"] {
            let r = ask(&st, path, true, cookie(token)).await;
            assert_eq!(r.status(), StatusCode::OK, "{path}");
        }
        // It ends by itself.
        if let (Some(c), Some(long_ago)) = (&st.closed, Instant::now().checked_sub(PERMIT)) {
            c.permits
                .lock()
                .expect("lock")
                .insert(token.into(), long_ago);
            let r = ask(&st, "/api/values", false, cookie(token)).await;
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn what_others_need_stays_open() {
        let st = closed(&["https://127.0.0.1:1"]);
        for path in OPEN.iter().filter(|p| !p.starts_with("/api/log")) {
            let r = ask(&st, path, false, HeaderMap::new()).await;
            if *path == crate::link::ROUTE {
                // Not a WebSocket here; the question got through to the link.
                assert_ne!(r.status(), StatusCode::UNAUTHORIZED);
            } else {
                assert_eq!(r.status(), StatusCode::OK, "{path}");
            }
        }
        // Without screen servers nothing changes.
        let open = state("unused".into());
        let r = ask(&open, "/api/values", false, headers("viewer")).await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(
            to(&ask(&open, "/maintenance", true, HeaderMap::new()).await),
            "/login"
        );
    }

    #[test]
    fn addresses() {
        let a = |s| address(s);
        assert_eq!(
            a("https://192.0.2.1:8443").as_deref(),
            Some("192.0.2.1:8443")
        );
        assert_eq!(
            a("https://screen.example/").as_deref(),
            Some("screen.example:443")
        );
        assert_eq!(
            a("https://[2001:db8::1]:8443").as_deref(),
            Some("[2001:db8::1]:8443")
        );
        for wrong in ["192.0.2.1:8443", "ftp://a", "https://a/hmi", ""] {
            assert_eq!(a(wrong), None, "{wrong}");
        }
    }
}
