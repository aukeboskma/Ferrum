//! Hands mails to the mail server of the plant (SMTP).

use super::{Security, Server};
use lettre::message::header::ContentType;
use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, Tls, TlsParameters};
use lettre::transport::smtp::AsyncSmtpTransport;
use lettre::{AsyncTransport, Message, Tokio1Executor};
use std::error::Error;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

/// An error with its causes: the outer one alone often says only "Connection error".
fn chain(e: &dyn Error) -> String {
    let mut out = e.to_string();
    let mut next = e.source();
    while let Some(e) = next {
        let s = e.to_string();
        if !out.contains(&s) {
            out = format!("{out}: {s}");
        }
        next = e.source();
    }
    out
}

pub struct Failure {
    pub error: String,
    /// The mail server answered, so another mail can still go well.
    pub answered: bool,
}

/// A file that goes with a mail.
pub struct Attachment {
    pub name: String,
    pub kind: &'static str,
    pub data: Vec<u8>,
}

pub struct Sender {
    smtp: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

pub fn address(s: &str) -> Result<Mailbox, String> {
    s.parse()
        .map_err(|_| format!("`{s}` is not an e-mail address"))
}

impl Sender {
    pub fn new(s: &Server, password: &str) -> Result<Sender, String> {
        let from = address(&s.from)?;
        let tls = || -> Result<TlsParameters, String> {
            let mut p = TlsParameters::builder(s.host.clone());
            if !s.ca_pem.trim().is_empty() {
                let c = Certificate::from_pem(s.ca_pem.as_bytes())
                    .map_err(|e| format!("certificate: {}", chain(&e)))?;
                p = p.add_root_certificate(c);
            }
            p.build().map_err(|e| chain(&e))
        };
        let tls = match s.security {
            Security::None => Tls::None,
            Security::StartTls => Tls::Required(tls()?),
            Security::Tls => Tls::Wrapper(tls()?),
        };
        let mut b = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&s.host)
            .port(s.port)
            .timeout(Some(WAIT))
            .tls(tls);
        if !s.user.is_empty() {
            b = b.credentials(Credentials::new(s.user.clone(), password.to_string()));
        }
        Ok(Sender {
            smtp: b.build(),
            from,
        })
    }

    pub async fn send(
        &self,
        to: &str,
        subject: &str,
        text: &str,
        html: &str,
    ) -> Result<(), Failure> {
        self.send_with(to, subject, text, html, None).await
    }

    pub async fn send_with(
        &self,
        to: &str,
        subject: &str,
        text: &str,
        html: &str,
        file: Option<&Attachment>,
    ) -> Result<(), Failure> {
        let own = |error: String| Failure {
            error,
            answered: true,
        };
        let body = MultiPart::alternative_plain_html(text.to_string(), html.to_string());
        let body = match file {
            None => body,
            Some(f) => {
                let kind = ContentType::parse(f.kind).map_err(|e| own(chain(&e)))?;
                MultiPart::mixed().multipart(body).singlepart(
                    lettre::message::Attachment::new(f.name.clone()).body(f.data.clone(), kind),
                )
            }
        };
        let m = Message::builder()
            .from(self.from.clone())
            .to(address(to).map_err(own)?)
            .subject(subject)
            .multipart(body)
            .map_err(|e| own(chain(&e)))?;
        match tokio::time::timeout(WAIT * 2, self.smtp.send(m)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(Failure {
                answered: e.is_permanent() || e.is_transient(),
                error: chain(&e),
            }),
            Err(_) => Err(Failure {
                error: "the mail server does not answer".into(),
                answered: false,
            }),
        }
    }
}
