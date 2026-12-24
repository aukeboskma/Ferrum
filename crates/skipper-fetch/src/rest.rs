//! A web service that answers with JSON.

use crate::{chain, tls, Fault, FetchError};
use reqwest::header::{self, HeaderName, HeaderValue};
use reqwest::{redirect, Client, StatusCode};
use serde_json::Value as Json;
use skipper_model::fetch::{RestAuth, RestSettings};
use std::time::Duration;

/// Largest answer: 5 MB.
pub const MAX_BYTES: usize = 5_000_000;

pub struct Rest {
    settings: RestSettings,
    client: Option<Client>,
}

fn settings(text: impl std::fmt::Display) -> FetchError {
    FetchError::new(Fault::Settings, text)
}

impl Rest {
    pub(crate) fn new(settings: RestSettings) -> Rest {
        Rest {
            settings,
            client: None,
        }
    }

    fn client(&mut self) -> Result<Client, FetchError> {
        if let Some(c) = &self.client {
            return Ok(c.clone());
        }
        let s = &self.settings;
        let tls = tls::client(s.tls, &s.ca_pem).map_err(settings)?;
        let time = Duration::from_millis(s.timeout_ms.max(100));
        let c = Client::builder()
            .tls_backend_preconfigured(tls)
            .no_proxy()
            // The login is for this address; another one must not get it.
            .redirect(redirect::Policy::none())
            .user_agent("skipper")
            .connect_timeout(time.min(Duration::from_secs(5)))
            .timeout(time)
            .build()
            .map_err(|e| settings(chain(&e)))?;
        self.client = Some(c.clone());
        Ok(c)
    }

    /// The address of a request. Always below the address in the settings.
    fn url(&self, text: &str) -> String {
        let base = self.settings.address.trim().trim_end_matches('/');
        match text.trim() {
            "" => base.to_string(),
            t if t.starts_with('?') => format!("{base}{t}"),
            t => format!("{base}/{}", t.trim_start_matches('/')),
        }
    }

    pub(crate) async fn fetch(&mut self, text: &str) -> Result<Json, FetchError> {
        let url = self.url(text);
        let client = self.client()?;
        let s = &self.settings;
        let mut request = client.get(&url).header(header::ACCEPT, "application/json");
        request = match s.auth {
            RestAuth::None => request,
            RestAuth::Basic => request.basic_auth(&s.user, Some(&s.password)),
            RestAuth::Bearer => request.bearer_auth(&s.password),
            RestAuth::Header => {
                let name = HeaderName::from_bytes(s.user.trim().as_bytes())
                    .map_err(|_| settings(format!("`{}` is not a header", s.user)))?;
                let mut key = HeaderValue::from_str(&s.password)
                    .map_err(|_| settings("the key has characters that a header cannot have"))?;
                key.set_sensitive(true);
                request.header(name, key)
            }
        };
        let mut answer = request.send().await.map_err(fault)?;
        let status = answer.status();
        if status == StatusCode::UNAUTHORIZED {
            let text = "the web service does not accept the login (401)";
            return Err(FetchError::new(Fault::Login, text));
        }
        let wrong = |text: String| Err(FetchError::new(Fault::Answer, text));
        if status.is_redirection() {
            let to = answer.headers().get(header::LOCATION);
            let to = to.and_then(|v| v.to_str().ok()).unwrap_or("?");
            return wrong(format!("the web service refers to another address: {to}"));
        }
        let kind = answer.headers().get(header::CONTENT_TYPE);
        let kind = kind
            .and_then(|v| v.to_str().ok())
            .unwrap_or("?")
            .to_string();
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(fault)? {
            if body.len() + part.len() > MAX_BYTES {
                return wrong(format!(
                    "the answer is larger than {} MB",
                    MAX_BYTES / 1_000_000
                ));
            }
            body.extend_from_slice(&part);
        }
        if !status.is_success() {
            let text = String::from_utf8_lossy(&body);
            let text: String = text.trim().chars().take(200).collect();
            // A web page says nothing here.
            let text = if text.starts_with('<') { "" } else { &text };
            return wrong(
                format!("the web service answers {status} {text}")
                    .trim()
                    .into(),
            );
        }
        serde_json::from_slice(&body)
            .or_else(|e| wrong(format!("the answer is not JSON but {kind} ({e})")))
    }
}

fn fault(e: reqwest::Error) -> FetchError {
    // The address of a request can hold a key.
    let e = e.without_url();
    let text = chain(&e);
    let kind = if text.contains("certificate") || text.contains("tls") || text.contains("TLS") {
        Fault::Tls
    } else if e.is_connect() {
        Fault::Unreachable
    } else if e.is_timeout() {
        Fault::Timeout
    } else if e.is_builder() {
        Fault::Settings
    } else {
        Fault::Answer
    };
    match kind {
        Fault::Timeout => FetchError::new(kind, "no answer in time"),
        _ => FetchError::new(kind, text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_stays_at_its_server() {
        let r = Rest::new(RestSettings {
            address: "https://lab.example/api/".into(),
            ..Default::default()
        });
        for (text, url) in [
            ("", "https://lab.example/api"),
            ("/a?b=1", "https://lab.example/api/a?b=1"),
            ("a", "https://lab.example/api/a"),
            ("?b=1", "https://lab.example/api?b=1"),
            ("//other.example/", "https://lab.example/api/other.example/"),
            ("@other.example", "https://lab.example/api/@other.example"),
        ] {
            assert_eq!(r.url(text), url);
        }
    }
}
