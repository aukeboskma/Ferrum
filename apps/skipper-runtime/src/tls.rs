//! HTTPS for the operator API and screens.
//!
//! With `[api] tls = true` the runtime serves HTTPS itself (rustls), so no
//! reverse proxy is needed and passwords never cross the network in the clear.
//!
//! * `tls_cert` + `tls_key`: a certificate from the plant's own CA (PEM). The
//!   files are checked every minute and reloaded when they change, so a renewed
//!   certificate needs no restart.
//! * Neither: a self-signed certificate is made once and kept in `tls_dir`
//!   (default `/var/lib/skipper/tls`), valid for the host name, `localhost`, the
//!   bind address and `tls_names`. Its SHA-256 fingerprint is logged, so an
//!   operator can check it the first time the browser asks.
//! * `http_redirect`: an extra plain-HTTP listener that only sends browsers to
//!   the HTTPS address.
//!
//! Every response also gets security headers (`X-Content-Type-Options`,
//! `X-Frame-Options`, `Referrer-Policy`), and with TLS
//! `Strict-Transport-Security`.

use crate::config::ApiConfig;
use anyhow::{bail, Context, Result};
use axum::body::Body;
use axum::http::{header, HeaderValue, Request, Response, StatusCode, Uri};
use axum::middleware::Next;
use axum::Router;
use axum_server::tls_rustls::RustlsConfig;
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tracing::{error, info, warn};

/// Validity of a self-signed certificate.
const SELF_SIGNED_DAYS: i64 = 3650;

const SELF_SIGNED: &str = "self-signed.crt";

impl ApiConfig {
    /// Where the certificate is that clients get to see; `None` without HTTPS.
    pub fn certificate(&self) -> Option<PathBuf> {
        let own = || self.tls_dir.join(SELF_SIGNED);
        self.tls.then(|| self.tls_cert.clone().unwrap_or_else(own))
    }
}

/// Start the API server: HTTPS when configured, otherwise plain HTTP.
pub async fn serve(a: &ApiConfig, app: Router) -> Result<()> {
    let app = app.layer(axum::middleware::from_fn({
        let hsts = a.tls;
        move |req: Request<Body>, next: Next| security_headers(req, next, hsts)
    }));
    let addr: SocketAddr = a
        .bind
        .parse()
        .with_context(|| format!("[api] bind: '{}' is not an address:port", a.bind))?;
    if !a.tls {
        if a.http_redirect.is_some() {
            bail!("[api] http_redirect needs tls = true");
        }
        let listener = tokio::net::TcpListener::bind(addr).await?;
        warn!(bind = %addr, "operator API listening on plain HTTP; set [api] tls = true for HTTPS");
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                error!(error = %e, "API server stopped");
            }
        });
        return Ok(());
    }

    // rustls needs one process-wide crypto provider (both are linked in).
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (cert, key, watch) = match (&a.tls_cert, &a.tls_key) {
        (Some(c), Some(k)) => (c.clone(), k.clone(), true),
        (None, None) => {
            let (c, k) = self_signed(&a.tls_dir, addr, &a.tls_names)?;
            (c, k, false)
        }
        _ => bail!("[api] tls_cert and tls_key go together"),
    };
    let config = RustlsConfig::from_pem_file(&cert, &key)
        .await
        .with_context(|| format!("TLS certificate {} / key {}", cert.display(), key.display()))?;
    log_fingerprint(&cert);
    if watch {
        spawn_reload(config.clone(), cert, key);
    }
    // Bind here, so a port in use stops the start instead of only being logged.
    let listener =
        std::net::TcpListener::bind(addr).with_context(|| format!("[api] bind {addr}"))?;
    listener.set_nonblocking(true)?;
    tokio::spawn(async move {
        if let Err(e) = axum_server::from_tcp_rustls(listener, config)
            .serve(app.into_make_service())
            .await
        {
            error!(error = %e, "API server stopped");
        }
    });
    info!(bind = %addr, "operator API listening on HTTPS");

    if let Some(r) = &a.http_redirect {
        let raddr: SocketAddr = r
            .parse()
            .with_context(|| format!("[api] http_redirect: '{r}' is not an address:port"))?;
        let https_port = addr.port();
        let listener = tokio::net::TcpListener::bind(raddr).await?;
        let redirect = Router::new()
            .fallback(move |req: Request<Body>| async move { redirect_to_https(&req, https_port) });
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, redirect).await {
                error!(error = %e, "HTTP redirect listener stopped");
            }
        });
        info!(bind = %raddr, "plain HTTP redirects to HTTPS");
    }
    Ok(())
}

async fn security_headers(req: Request<Body>, next: Next, hsts: bool) -> Response<Body> {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    if hsts {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    res
}

/// `http://host:8080/path?q` -> `https://host:<https_port>/path?q`.
fn redirect_to_https(req: &Request<Body>, https_port: u16) -> Response<Body> {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(strip_port)
        .unwrap_or("localhost");
    let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
    let target = if https_port == 443 {
        format!("https://{host}{path}")
    } else {
        format!("https://{host}:{https_port}{path}")
    };
    match target.parse::<Uri>() {
        Ok(_) => Response::builder()
            .status(StatusCode::PERMANENT_REDIRECT)
            .header(header::LOCATION, target)
            .body(Body::empty())
            .unwrap_or_default(),
        Err(_) => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Body::from("bad host"))
            .unwrap_or_default(),
    }
}

/// `host:8080` -> `host`, `[::1]:8080` -> `[::1]`, `host` -> `host`.
fn strip_port(host: &str) -> &str {
    if let Some(end) = host.rfind(']') {
        return &host[..=end];
    }
    match host.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => h,
        _ => host,
    }
}

/// The self-signed certificate in `dir`, made on first use.
fn self_signed(dir: &Path, addr: SocketAddr, extra: &[String]) -> Result<(PathBuf, PathBuf)> {
    let cert = dir.join(SELF_SIGNED);
    let key = dir.join("self-signed.key");
    if cert.exists() && key.exists() {
        return Ok((cert, key));
    }
    std::fs::create_dir_all(dir)
        .with_context(|| format!("cannot create TLS directory {}", dir.display()))?;
    let names = cert_names(addr, extra);
    let mut params = rcgen::CertificateParams::new(names.clone())?;
    let host = hostname();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, format!("Skipper {host}"));
    params
        .distinguished_name
        .push(rcgen::DnType::OrganizationName, "Skipper SCADA");
    let now = time_now();
    params.not_before = now;
    params.not_after = now + time::Duration::days(SELF_SIGNED_DAYS);
    let key_pair = rcgen::KeyPair::generate()?;
    let c = params.self_signed(&key_pair)?;
    write_private(&key, key_pair.serialize_pem().as_bytes())?;
    std::fs::write(&cert, c.pem())?;
    info!(cert = %cert.display(), names = ?names, "self-signed TLS certificate created");
    Ok((cert, key))
}

fn time_now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_utc()
}

/// Names the certificate is valid for: host name, `localhost`, loopback, the bind address, extras.
fn cert_names(addr: SocketAddr, extra: &[String]) -> Vec<String> {
    let mut v = vec![hostname(), "localhost".into(), "127.0.0.1".into()];
    if !addr.ip().is_unspecified() {
        v.push(addr.ip().to_string());
    }
    v.extend(
        extra
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    );
    let mut seen = std::collections::HashSet::new();
    v.retain(|n| seen.insert(n.to_ascii_lowercase()));
    v
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "skipper".into())
}

/// Write a file only the owner can read.
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    let mut f = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?
    };
    #[cfg(not(unix))]
    let mut f = std::fs::File::create(path)?;
    f.write_all(data)?;
    Ok(())
}

/// Log the SHA-256 fingerprint of the (first) certificate, as browsers show it.
fn log_fingerprint(cert: &Path) {
    let Ok(pem) = std::fs::read_to_string(cert) else {
        return;
    };
    if let Some(der) = first_pem_block(&pem) {
        let fp = Sha256::digest(&der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        info!(sha256 = %fp, cert = %cert.display(), "TLS certificate fingerprint");
    }
}

pub fn first_pem_block(pem: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let start = pem.find("-----BEGIN CERTIFICATE-----")? + "-----BEGIN CERTIFICATE-----".len();
    let end = pem[start..].find("-----END CERTIFICATE-----")? + start;
    let b64: String = pem[start..end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}

/// Reload certificate and key when either file changes.
fn spawn_reload(config: RustlsConfig, cert: PathBuf, key: PathBuf) {
    tokio::spawn(async move {
        let stamp = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let mut last: (Option<SystemTime>, Option<SystemTime>) = (stamp(&cert), stamp(&key));
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            let now = (stamp(&cert), stamp(&key));
            if now == last {
                continue;
            }
            match config.reload_from_pem_file(&cert, &key).await {
                Ok(()) => {
                    info!(cert = %cert.display(), "TLS certificate reloaded");
                    log_fingerprint(&cert);
                    last = now;
                }
                // Keep serving with the old certificate; try again next minute
                // (the key and certificate may be replaced one after the other).
                Err(e) => warn!(error = %e, "new TLS certificate not loaded yet"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ports() {
        assert_eq!(strip_port("scada:8080"), "scada");
        assert_eq!(strip_port("scada"), "scada");
        assert_eq!(strip_port("[::1]:8080"), "[::1]");
        assert_eq!(strip_port("10.0.0.5:80"), "10.0.0.5");
    }

    #[test]
    fn redirect_keeps_path_and_query() {
        let req = Request::builder()
            .uri("/trend?tag=TT101")
            .header(header::HOST, "scada-a:8080")
            .body(Body::empty())
            .unwrap_or_default();
        let r = redirect_to_https(&req, 8443);
        assert_eq!(r.status(), StatusCode::PERMANENT_REDIRECT);
        assert_eq!(
            r.headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("https://scada-a:8443/trend?tag=TT101")
        );
        let r = redirect_to_https(&req, 443);
        assert_eq!(
            r.headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("https://scada-a/trend?tag=TT101")
        );
    }

    #[test]
    fn self_signed_is_made_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("skipper-tls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let addr: SocketAddr = "0.0.0.0:8443".parse().unwrap_or_else(|_| unreachable!());
        let (c, k) = self_signed(&dir, addr, &["scada.fabriek.local".into()])
            .unwrap_or_else(|e| panic!("{e}"));
        let first = std::fs::read(&c).unwrap_or_default();
        assert!(String::from_utf8_lossy(&first).contains("BEGIN CERTIFICATE"));
        assert!(first_pem_block(&String::from_utf8_lossy(&first)).is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&k)
                .map(|m| m.permissions().mode())
                .unwrap_or(0);
            assert_eq!(mode & 0o777, 0o600);
        }
        let (c2, _) = self_signed(&dir, addr, &[]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            std::fs::read(&c2).unwrap_or_default(),
            first,
            "kept, not remade"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_include_extras_once() {
        let addr: SocketAddr = "10.1.2.3:8443".parse().unwrap_or_else(|_| unreachable!());
        let n = cert_names(addr, &["LOCALHOST".into(), "scada-b".into()]);
        assert!(n.contains(&"10.1.2.3".to_string()));
        assert!(n.contains(&"scada-b".to_string()));
        assert_eq!(
            n.iter()
                .filter(|x| x.eq_ignore_ascii_case("localhost"))
                .count(),
            1
        );
    }
}
