//! Asks a server something without a page in between: whether it still works, and the program
//! of an update. A page may run scripts, and an update is started as a program: that comes
//! only over HTTPS, and only with a certificate that the
//! monitors accept too: trusted by Windows, or approved by the user.

use crate::config::host_port;
use anyhow::{bail, Context, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{aws_lc_rs, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 16 * 1024;

/// SHA-256 of a certificate, as the server logs it and browsers show it.
pub fn fingerprint(der: &[u8]) -> String {
    let hex: Vec<String> = Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    hex.join(":")
}

#[derive(Debug)]
struct Approved {
    /// The certificate that the user approved for this server.
    fingerprint: Option<String>,
    windows: rustls_platform_verifier::Verifier,
    crypto: Arc<CryptoProvider>,
    /// Fingerprint of a certificate that was not accepted.
    refused: Refused,
}

type Refused = Arc<Mutex<Option<String>>>;

impl ServerCertVerifier for Approved {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        others: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let print = fingerprint(cert);
        if self.fingerprint.as_deref() == Some(&print) {
            return Ok(ServerCertVerified::assertion());
        }
        let ok = self
            .windows
            .verify_server_cert(cert, others, name, ocsp, now);
        if ok.is_err() {
            if let Ok(mut r) = self.refused.lock() {
                *r = Some(print);
            }
        }
        ok
    }

    // The signatures prove that the server has the key of the certificate: always checked.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = &self.crypto.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, known)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = &self.crypto.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, known)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.crypto
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// `path` of `server`, at most `max` bytes. `approved` is the fingerprint the user approved.
pub fn get(server: &str, path: &str, approved: Option<&str>, max: usize) -> Result<Vec<u8>> {
    if !server.starts_with("https://") {
        bail!("updates only come from a server with https");
    }
    read(
        &mut ask(server, path, approved, TIMEOUT, &Refused::default())?,
        max,
    )
}

/// What a server looks like from here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seen {
    /// It answers a question, not only the connection: a server that hangs does not.
    pub answers: bool,
    /// Fingerprint of its certificate, when neither Windows nor the user approved it.
    pub refused: Option<String>,
}

/// Ask something small. Any answer will do.
pub fn look(server: &str, approved: Option<&str>, timeout: Duration) -> Seen {
    let refused = Refused::default();
    let answers = ask(server, "/api/environment", approved, timeout, &refused)
        .and_then(|mut s| Ok(s.read_exact(&mut [0u8; 5])?))
        .is_ok();
    let refused = refused.lock().ok().and_then(|mut r| r.take());
    Seen {
        // The monitors tell about the certificate.
        answers: answers || refused.is_some(),
        refused,
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

/// Connect and send the question.
fn ask(
    server: &str,
    path: &str,
    approved: Option<&str>,
    timeout: Duration,
    refused: &Refused,
) -> Result<Box<dyn Stream>> {
    let (host, port) = host_port(server).context("not a server address")?;
    let tcp = (host.as_str(), port)
        .to_socket_addrs()?
        .take(4)
        .find_map(|a| TcpStream::connect_timeout(&a, timeout).ok())
        .context("the server does not answer")?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let mut s: Box<dyn Stream> = if server.starts_with("https://") {
        let crypto = Arc::new(aws_lc_rs::default_provider());
        let verifier = Approved {
            fingerprint: approved.map(str::to_string),
            windows: rustls_platform_verifier::Verifier::new(crypto.clone())?,
            crypto: crypto.clone(),
            refused: refused.clone(),
        };
        let config = ClientConfig::builder_with_provider(crypto)
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        let tls = ClientConnection::new(Arc::new(config), ServerName::try_from(host)?)?;
        Box::new(StreamOwned::new(tls, tcp))
    } else {
        Box::new(tcp)
    };
    let host = server.split_once("://").map_or(server, |(_, h)| h);
    // HTTP/1.0: the answer comes in one piece and then the connection closes.
    write!(
        s,
        "GET {path} HTTP/1.0\r\nHost: {host}\r\nAccept: */*\r\n\r\n"
    )?;
    s.flush()?;
    Ok(s)
}

/// The body of an answer with status 200.
fn read(s: &mut impl Read, max: usize) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut body: Option<(usize, usize)> = None;
    loop {
        if body.is_some_and(|(at, len)| all.len() >= at + len) {
            break;
        }
        let n = match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("the connection broke off"),
        };
        all.extend_from_slice(&buf[..n]);
        if body.is_none() {
            let Some(i) = all.windows(4).position(|w| w == b"\r\n\r\n") else {
                if all.len() > MAX_HEAD {
                    bail!("this is not an answer of a Skipper server");
                }
                continue;
            };
            let len = length(&String::from_utf8_lossy(&all[..i]))?;
            if len > max {
                bail!("the answer is too large");
            }
            body = Some((i + 4, len));
        }
    }
    match body {
        Some((at, len)) if all.len() == at + len => Ok(all.split_off(at)),
        _ => bail!("the connection broke off"),
    }
}

fn length(head: &str) -> Result<usize> {
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split(' ').nth(1));
    if status != Some("200") {
        bail!("the server answers with status {}", status.unwrap_or("?"));
    }
    lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .context("the server does not tell the size")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_a_whole_answer() {
        let get = |s: &str| read(&mut s.as_bytes(), 5).ok();
        let ok = "HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\n";
        assert_eq!(get(&format!("{ok}hello")).as_deref(), Some(&b"hello"[..]));
        assert_eq!(get(&format!("{ok}hell")), None, "broke off");
        assert_eq!(get(&format!("{ok}hello!")), None, "more than it said");
        for bad in [
            "",
            "HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\nhello!",
            "HTTP/1.1 404 No\r\ncontent-length: 2\r\n\r\nno",
            "HTTP/1.1 200 OK\r\n\r\nhello",
            "nonsense",
        ] {
            assert_eq!(get(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_https() {
        assert!(get("http://127.0.0.1:1", "/", None, 5).is_err());
    }

    #[test]
    fn a_server_that_hangs_does_not_answer() {
        let answer = |reply: &'static str| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let server = format!("http://{}", l.local_addr().expect("address"));
            let t = std::thread::spawn(move || {
                let (mut s, _) = l.accept().expect("accept");
                let _ = s.read(&mut [0u8; 1000]);
                let _ = s.write_all(reply.as_bytes());
                std::thread::sleep(Duration::from_millis(300));
            });
            let seen = look(&server, None, Duration::from_millis(150));
            t.join().expect("server");
            seen.answers
        };
        assert!(answer("HTTP/1.0 401 Unauthorized\r\n\r\n"));
        assert!(!answer(""));
        assert!(!look("http://127.0.0.1:1", None, Duration::from_millis(150)).answers);
    }

    /// With a runtime: `SKIPPER_TEST=https://127.0.0.1:8443 SKIPPER_PIN=AA:BB:…`.
    #[test]
    #[ignore = "needs a running server"]
    fn gets_from_a_running_server() {
        let server = std::env::var("SKIPPER_TEST").expect("SKIPPER_TEST");
        let pin = std::env::var("SKIPPER_PIN").expect("SKIPPER_PIN");
        let get = |pin: Option<&str>| get(&server, "/api/client", pin, 10_000);
        let ok = get(Some(&pin)).expect("approved");
        println!("{}", String::from_utf8_lossy(&ok));
        println!("{:#}", get(None).expect_err("not approved"));
        let seen = |pin| look(&server, pin, TIMEOUT);
        assert_eq!(seen(Some(&pin)).refused, None);
        let new = seen(None);
        assert_eq!((new.answers, new.refused.as_deref()), (true, Some(&*pin)));
        assert!(get(Some(&pin.replace('A', "B"))).is_err());
    }
}
