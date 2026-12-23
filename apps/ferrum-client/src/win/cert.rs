//! Fingerprint of a certificate, written as the server logs it and browsers show it.

use base64::Engine;
use sha2::{Digest, Sha256};

/// SHA-256 of the first certificate in a PEM text.
pub fn fingerprint(pem: &str) -> Option<String> {
    let body = pem
        .split_once("-----BEGIN CERTIFICATE-----")?
        .1
        .split_once("-----END CERTIFICATE-----")?
        .0;
    let body: String = body.split_whitespace().collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .ok()?;
    let hex: Vec<String> = Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    Some(hex.join(":"))
}
