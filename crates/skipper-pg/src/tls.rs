//! Encrypted connections.
//!
//! `sslmode=verify-full sslrootcert=/etc/skipper-tls/ca.crt` in the connection string, as for
//! `psql`: the server must show a certificate of that authority, with the name or address that
//! is in the connection string. `require` and `verify-ca` do the same here. There is no way to
//! encrypt without checking the certificate: that would not stop somebody in between.
//!
//! Without `sslmode` (or with `disable` or `prefer`) nothing is encrypted, for a database on
//! the same server.

use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::{ChannelBinding, MakeTlsConnect, TlsConnect};
use tokio_postgres::Socket;

/// What the connection string says about encryption.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tls {
    on: bool,
    ca: Option<String>,
}

impl Tls {
    pub(crate) fn mode(&self) -> SslMode {
        if self.on {
            SslMode::Require
        } else {
            SslMode::Disable
        }
    }

    /// Reads the certificate every time, so a new one counts without a restart.
    fn client(&self) -> io::Result<Arc<ClientConfig>> {
        let ca = self.ca.as_ref().ok_or_else(|| {
            io::Error::other("sslmode needs sslrootcert: the certificate of the authority")
        })?;
        let wrong = |e: String| io::Error::other(format!("sslrootcert {ca}: {e}"));
        let mut roots = RootCertStore::empty();
        for cert in CertificateDer::pem_file_iter(ca).map_err(|e| wrong(e.to_string()))? {
            let cert = cert.map_err(|e| wrong(e.to_string()))?;
            roots.add(cert).map_err(|e| wrong(e.to_string()))?;
        }
        if roots.is_empty() {
            return Err(wrong("no certificate in this file".into()));
        }
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Arc::new(config))
    }
}

/// Takes the words about encryption out of a connection string; the parser of
/// `tokio_postgres` does not know them all.
pub(crate) fn take(conn: &str) -> (String, Tls) {
    let mut found = Vec::new();
    let mut keep = |key: &str, value: String| {
        let ours = matches!(key, "sslmode" | "sslrootcert");
        if ours {
            found.push((key.to_string(), value));
        }
        !ours
    };
    let url = conn.starts_with("postgres://") || conn.starts_with("postgresql://");
    let rest = if url {
        match conn.split_once('?') {
            Some((base, query)) => {
                let left: Vec<&str> = query
                    .split('&')
                    .filter(|p| {
                        let (k, v) = p.split_once('=').unwrap_or((p, ""));
                        keep(k, v.replace("%2F", "/").replace("%2f", "/"))
                    })
                    .collect();
                if left.is_empty() {
                    base.to_string()
                } else {
                    format!("{base}?{}", left.join("&"))
                }
            }
            None => conn.to_string(),
        }
    } else {
        let mut rest = String::with_capacity(conn.len());
        for (text, key, value) in words(conn) {
            if keep(key, value) {
                rest.push_str(text);
                rest.push(' ');
            }
        }
        rest.trim_end().to_string()
    };
    let last = |name| found.iter().rev().find(|(k, _)| k == name);
    let on = last("sslmode")
        .is_some_and(|(_, v)| !matches!(v.as_str(), "disable" | "allow" | "prefer" | ""));
    let ca = last("sslrootcert").map(|(_, v)| v.clone());
    (rest, Tls { on, ca })
}

/// `key=value` pairs: the text of each, its key, and its value without quotes.
fn words(conn: &str) -> Vec<(&str, &str, String)> {
    let mut out = Vec::new();
    let mut rest = conn.trim_start();
    while !rest.is_empty() {
        let mut value = String::new();
        let (mut quoted, mut escaped) = (false, false);
        let start = rest.find('=').map_or(rest.len(), |i| i + 1);
        // Spaces are allowed around the `=`.
        let start = start + rest[start..].len() - rest[start..].trim_start().len();
        let mut end = rest.len();
        for (i, c) in rest[start..].char_indices() {
            if escaped {
                value.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '\'' {
                quoted = !quoted;
            } else if c.is_whitespace() && !quoted {
                end = start + i;
                break;
            } else {
                value.push(c);
            }
        }
        let text = &rest[..end];
        let key = text.split('=').next().unwrap_or_default().trim();
        out.push((text, key, value));
        rest = rest[end..].trim_start();
    }
    out
}

impl MakeTlsConnect<Socket> for Tls {
    type Stream = TlsStream;
    type TlsConnect = Connector;
    type Error = io::Error;

    fn make_tls_connect(&mut self, host: &str) -> io::Result<Connector> {
        if !self.on {
            return Ok(Connector(None));
        }
        let name = ServerName::try_from(host.to_string()).map_err(io::Error::other)?;
        Ok(Connector(Some((self.client()?.into(), name))))
    }
}

/// `None`: no encryption asked for, so it is never used.
pub struct Connector(Option<(tokio_rustls::TlsConnector, ServerName<'static>)>);

impl TlsConnect<Socket> for Connector {
    type Stream = TlsStream;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<TlsStream>> + Send>>;

    fn connect(self, socket: Socket) -> Self::Future {
        Box::pin(async move {
            let (connector, name) = self
                .0
                .ok_or_else(|| io::Error::other("no encryption configured"))?;
            Ok(TlsStream(connector.connect(name, socket).await?))
        })
    }
}

pub struct TlsStream(tokio_rustls::client::TlsStream<Socket>);

impl tokio_postgres::tls::TlsStream for TlsStream {
    fn channel_binding(&self) -> ChannelBinding {
        // The certificate has been checked already.
        ChannelBinding::none()
    }
}

impl AsyncRead for TlsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for TlsStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tls(on: bool, ca: Option<&str>) -> Tls {
        Tls {
            on,
            ca: ca.map(Into::into),
        }
    }

    #[test]
    fn words_about_encryption_are_taken_out() {
        for (conn, rest, want) in [
            ("host=a user=u", "host=a user=u", tls(false, None)),
            (
                "host=a,b sslmode=verify-full sslrootcert=/etc/x/ca.crt dbname=d",
                "host=a,b dbname=d",
                tls(true, Some("/etc/x/ca.crt")),
            ),
            (
                r"host=a password='a b\' sslmode=x' sslrootcert = '/my dir/ca.crt' sslmode=require options='-c search_path=s'",
                r"host=a password='a b\' sslmode=x' options='-c search_path=s'",
                tls(true, Some("/my dir/ca.crt")),
            ),
            ("host=a sslmode=prefer", "host=a", tls(false, None)),
            (
                "postgres://u:p@a/d?sslmode=verify-full&sslrootcert=%2Fca.crt&connect_timeout=3",
                "postgres://u:p@a/d?connect_timeout=3",
                tls(true, Some("/ca.crt")),
            ),
            (
                "postgres://u:p@a/d?sslmode=disable",
                "postgres://u:p@a/d",
                tls(false, None),
            ),
        ] {
            let (left, found) = take(conn);
            assert_eq!((left.as_str(), found), (rest, want), "{conn}");
            left.parse::<tokio_postgres::Config>().expect(conn);
        }
    }

    #[test]
    fn never_encrypted_without_a_check() {
        let e = tls(true, None).client().expect_err("no authority");
        assert!(e.to_string().contains("sslrootcert"));
        let e = tls(true, Some("/nowhere.crt")).client().expect_err("file");
        assert!(e.to_string().contains("/nowhere.crt"));
    }

    /// Needs a server with a certificate for 127.0.0.1: SKIPPER_TEST_PG_TLS is its connection
    /// string, with `sslmode` and `sslrootcert`. Skipped otherwise.
    #[tokio::test]
    async fn only_the_right_certificate() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG_TLS") else {
            return;
        };
        let (client, connection) = crate::connect(&conn).await.expect("connect");
        tokio::spawn(connection);
        let sql = "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()";
        let row = client.query_one(sql, &[]).await.expect("query");
        assert!(row.get::<_, bool>(0));
        // The same server under an address that is not in the certificate.
        let other = conn.replacen("host=127.0.0.1", "host=127.0.0.2", 1);
        let e = crate::connect(&other).await.err().expect("other name");
        let cause = std::error::Error::source(&e).map(|c| c.to_string());
        assert!(format!("{e} {cause:?}").contains("certificate"), "{e}");
    }
}
