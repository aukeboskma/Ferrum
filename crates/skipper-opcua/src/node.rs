//! Addresses of nodes.
//!
//! | Example                            | Meaning                                        |
//! |------------------------------------|------------------------------------------------|
//! | `"DB_Motor"."Speed"`               | Symbol in an S7-1500, as TIA Portal shows it   |
//! | `ns=3;s="DB_Motor"."Speed"`        | The same, with the number of the namespace     |
//! | `nsu=http://example.org/;s=Pump1`  | With the name of the namespace, looked up      |
//! | `i=2258`, `ns=2;i=5`, `g=`, `b=`   | The other kinds of node id                     |
//!
//! The number of a namespace may change when a server is changed, its name does not.

use opcua::types::NodeId;
use thiserror::Error;

/// Namespace of the blocks and tags in an S7-1200/1500.
pub const S7_NAMESPACE: &str = "http://www.siemens.com/simatic-s7-opcua";
/// Where that is in every S7-1500, for a server that does not show its list.
const S7_INDEX: u16 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NodeError {
    #[error("invalid OPC UA address `{0}`")]
    Syntax(String),
    #[error("the server has no namespace `{0}`")]
    Namespace(String),
}

/// The node behind an address on a server with these namespaces.
pub fn resolve(text: &str, namespaces: &[String]) -> Result<NodeId, NodeError> {
    let text = text.trim();
    let syntax = || NodeError::Syntax(text.to_string());
    let index = |uri: &str| {
        let at = namespaces.iter().position(|n| n == uri);
        at.and_then(|i| u16::try_from(i).ok())
    };
    if text.starts_with('"') {
        if text.len() < 3 || text.matches('"').count() % 2 != 0 {
            return Err(syntax());
        }
        return Ok(NodeId::new(index(S7_NAMESPACE).unwrap_or(S7_INDEX), text));
    }
    let (namespace, id) = if let Some(rest) = text.strip_prefix("nsu=") {
        let (uri, id) = rest.split_once(';').ok_or_else(syntax)?;
        let n = index(uri).ok_or_else(|| NodeError::Namespace(uri.to_string()))?;
        (n, id)
    } else if let Some(rest) = text.strip_prefix("ns=") {
        let (n, id) = rest.split_once(';').ok_or_else(syntax)?;
        (n.parse().map_err(|_| syntax())?, id)
    } else {
        (0, text)
    };
    if !["i=", "s=", "g=", "b="].iter().any(|k| id.starts_with(k)) {
        return Err(syntax());
    }
    let id: NodeId = id.parse().map_err(|_| syntax())?;
    Ok(NodeId::new(namespace, id.identifier))
}

/// The address to store for a node: symbols of an S7-1500 as in TIA Portal, others with the
/// name of their namespace, so that they survive a renumbering.
pub fn address(node: &NodeId, namespaces: &[String]) -> String {
    let id = node.identifier.to_string();
    match namespaces.get(usize::from(node.namespace)) {
        Some(n) if n == S7_NAMESPACE && id.starts_with("s=\"") => id[2..].to_string(),
        Some(n) if node.namespace > 0 && !n.is_empty() && !n.contains(';') => {
            format!("nsu={n};{id}")
        }
        _ => node.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spaces() -> Vec<String> {
        [
            "http://opcfoundation.org/UA/",
            "urn:plc",
            "x",
            "y",
            S7_NAMESPACE,
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn symbols_go_to_the_namespace_of_the_plc() {
        let a = "\"DB_Motor\".\"M[1]\".\"Speed: x\"";
        assert_eq!(resolve(a, &spaces()), Ok(NodeId::new(4, a)));
        assert_eq!(resolve(a, &[]), Ok(NodeId::new(3, a)));
    }

    #[test]
    fn node_ids_and_back() {
        let s = spaces();
        for a in [
            "\"DB_Motor\".\"Speed\"",
            "\"DB\".\"List\"[3]",
            "i=2258",
            "nsu=urn:plc;s=Line 1;Pump.2",
            "nsu=urn:plc;i=7",
        ] {
            let n = resolve(a, &s).expect(a);
            assert_eq!(address(&n, &s), a);
        }
        assert_eq!(resolve("ns=2;s=a", &s), Ok(NodeId::new(2, "a")));
        assert_eq!(resolve("ns=9;i=1", &s), Ok(NodeId::new(9, 1u32)));
    }

    #[test]
    fn refuses_nonsense() {
        for a in [
            "",
            "\"",
            "\"a",
            "ns=3",
            "ns=x;i=1",
            "i=abc",
            "DB10.DBD4",
            "é=1",
            "ns=1;é",
        ] {
            assert!(matches!(resolve(a, &[]), Err(NodeError::Syntax(_))), "{a}");
        }
        assert!(matches!(
            resolve("nsu=urn:other;i=1", &spaces()),
            Err(NodeError::Namespace(_))
        ));
    }
}
