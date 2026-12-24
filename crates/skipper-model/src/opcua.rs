//! Settings and addresses of a PLC that is read over OPC UA.

use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use std::fmt;

/// Protection of the traffic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpcUaSecurity {
    /// Signed and encrypted.
    #[default]
    Encrypt,
    Sign,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OpcUaSettings {
    /// `192.168.0.10`, `plc:4840` or `opc.tcp://plc:4840/path`.
    pub address: String,
    #[serde(default)]
    pub security: OpcUaSecurity,
    /// Empty: log in without a user name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    /// The runtime stores it encrypted, for this address and user only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    /// Thumbprint (SHA-256) of the server certificate that an engineer approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_certificate: Option<String>,
}

/// A node: the symbol of an S7-1500 (`"DB_Motor"."Speed"`) or a node id
/// (`ns=3;s=...`). Upper and lower case matter, and colons and spaces may be part of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpcUaAddress {
    pub node: String,
    pub data_type: DataType,
}

const IDS: [&str; 4] = ["i=", "s=", "g=", "b="];

pub(crate) fn is_address(text: &str) -> bool {
    text.starts_with('"') || namespaced(text) || IDS.iter().any(|p| text.starts_with(p))
}

fn namespaced(text: &str) -> bool {
    text.starts_with("ns=") || text.starts_with("nsu=")
}

impl OpcUaAddress {
    pub fn new(node: &str, data_type: Option<DataType>) -> Result<OpcUaAddress, String> {
        let data_type = data_type.ok_or_else(|| format!("`{node}`: the data type is missing"))?;
        let id = match node.split_once(';') {
            Some((_, id)) if namespaced(node) => id,
            None if namespaced(node) => "",
            _ => node,
        };
        let complete = match id.strip_prefix('"') {
            Some(rest) => id == node && rest.contains('"') && !rest.starts_with('"'),
            None => IDS.iter().any(|p| id.len() > 2 && id.starts_with(p)),
        };
        if !complete {
            return Err(format!(
                "`{node}` is not an OPC UA address, such as \"DB1\".\"Speed\" or ns=3;i=1001"
            ));
        }
        Ok(OpcUaAddress {
            node: node.to_string(),
            data_type,
        })
    }
}

impl fmt::Display for OpcUaAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.node, self.data_type)
    }
}

impl Serialize for OpcUaAddress {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AddressKind, DeviceKind, TagAddress};

    #[test]
    fn addresses_keep_their_spelling() {
        for (text, node) in [
            ("\"DB_Motor\".\"Speed\"", "\"DB_Motor\".\"Speed\""),
            (" ns=3;s=\"A b\".c:d ", "ns=3;s=\"A b\".c:d"),
            ("ns=2;s=Line:INT:REAL", "ns=2;s=Line:INT"),
            ("nsu=urn:plc;i=12", "nsu=urn:plc;i=12"),
        ] {
            assert_eq!(AddressKind::of(text), AddressKind::OpcUa);
            let a = TagAddress::parse(text, Some(DataType::Real)).expect(text);
            assert_eq!(a.text(), node);
            assert_eq!(a.to_string(), format!("{node}:REAL"));
            // What is shown can be read back.
            assert_eq!(TagAddress::parse(&a.to_string(), None), Ok(a));
        }
        for text in ["ns=3", "ns=3;x=1", "ns=3;s=", "\"DB", "\"\"", "s="] {
            assert!(
                TagAddress::parse(text, Some(DataType::Int)).is_err(),
                "{text}"
            );
        }
        assert!(TagAddress::parse("ns=3;i=1", None).is_err(), "no type");
        assert_eq!(AddressKind::of("DB10.DBD4"), AddressKind::S7);
        assert_eq!(AddressKind::of("I0.0"), AddressKind::S7);
    }

    #[test]
    fn a_device_is_stored_flat() {
        let json = r#"{"kind":"opcua","address":"plc1","user":"a"}"#;
        let k: DeviceKind = serde_json::from_str(json).expect("device");
        let DeviceKind::OpcUa(s) = &k else {
            panic!("{k:?}")
        };
        assert_eq!((s.security, s.user.as_str()), (OpcUaSecurity::Encrypt, "a"));
        let text = serde_json::to_string(&k).expect("json");
        assert_eq!(
            text,
            r#"{"kind":"opcua","address":"plc1","security":"encrypt","user":"a"}"#
        );
    }
}
