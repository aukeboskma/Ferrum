//! The certificate with which Skipper makes itself known to a server.

use base64::{engine::general_purpose::STANDARD, Engine};
use opcua::crypto::{PrivateKey, X509Data, X509};
use sha2::{Digest, Sha256};
use std::fmt;

/// Name of the application in the certificate and in every session; they must be the same.
pub const APPLICATION_URI: &str = "urn:skipper:opcua-client";
/// A certificate that expires stops the connection to a PLC, so make it last.
const DAYS: u32 = 20 * 365;

/// Certificate and private key.
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    /// DER, as TIA Portal imports it.
    pub certificate: Vec<u8>,
    /// PKCS#8 DER.
    pub key: Vec<u8>,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({})", thumbprint(&self.certificate))
    }
}

impl Identity {
    /// Make a new one. Takes a moment.
    pub fn make() -> Result<Identity, String> {
        let host = Some(vec!["skipper".to_string()]);
        let names = X509Data::alt_host_names(APPLICATION_URI, host, false, false, false);
        let (cert, key) = X509::cert_and_pkey(&X509Data {
            key_size: 2048,
            common_name: "Skipper OPC UA client".into(),
            organization: "Skipper".into(),
            organizational_unit: String::new(),
            country: String::new(),
            state: String::new(),
            alt_host_names: names,
            certificate_duration_days: DAYS,
        })?;
        let key = key.to_der().map_err(|e| e.to_string())?;
        Ok(Identity {
            certificate: cert.to_der().map_err(|e| e.to_string())?,
            key: key.as_bytes().to_vec(),
        })
    }

    pub(crate) fn pair(&self) -> Result<(X509, PrivateKey), String> {
        let cert = X509::from_der(&self.certificate).map_err(|e| e.to_string())?;
        let key = STANDARD.encode(&self.key);
        let lines: Vec<&str> = key
            .as_bytes()
            .chunks(64)
            .filter_map(|c| std::str::from_utf8(c).ok())
            .collect();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            lines.join("\n")
        );
        let key = PrivateKey::from_pem(pem.as_bytes()).map_err(|_| "unusable private key")?;
        Ok((cert, key))
    }
}

/// SHA-256 of a certificate, as hexadecimal text.
pub fn thumbprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
