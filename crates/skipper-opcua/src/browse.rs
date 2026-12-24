//! Walking through the nodes of a server, to pick addresses from.

use crate::connect::{connect, ConnectError, Connection, UaLink};
use crate::convert::{suggest, to_value, Wire};
use crate::node;
use opcua::types::{
    AttributeId, BrowseDescription, BrowseDirection, BrowseResultMask, ByteString, NodeClass,
    NodeId, ObjectId, ReferenceTypeId, StatusCode, Variant,
};
use serde::Serialize;
use skipper_core::DataType;

/// Most children of one node to return; an array of a thousand elements has as many.
const MAX_CHILDREN: usize = 5000;

/// One node below the one that was asked for.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Child {
    /// To store as the address, and to browse further.
    pub address: String,
    pub name: String,
    /// It has a value (otherwise it is a folder).
    pub variable: bool,
    /// Proposal for the type of the tag; `None`: Skipper cannot read it.
    #[serde(serialize_with = "type_text")]
    pub data_type: Option<DataType>,
    /// Value at this moment.
    pub value: Option<String>,
    pub writable: bool,
}

fn type_text<S: serde::Serializer>(t: &Option<DataType>, s: S) -> Result<S::Ok, S::Error> {
    t.map(|t| t.to_string()).serialize(s)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    pub children: Vec<Child>,
    /// There are more than fit in one answer.
    pub more: bool,
}

/// A session for browsing; close it when done.
pub struct Browser(Connection);

impl Browser {
    pub async fn open(link: &UaLink) -> Result<Browser, ConnectError> {
        connect(link).await.map(Browser)
    }

    pub async fn close(&self) {
        self.0.close().await;
    }

    /// What is below `address`; `None` starts at the top.
    pub async fn children(&self, address: Option<&str>) -> Result<Page, String> {
        let c = &self.0;
        let start: NodeId = match address {
            Some(a) => node::resolve(a, &c.namespaces).map_err(|e| e.to_string())?,
            None => ObjectId::ObjectsFolder.into(),
        };
        let (refs, more) = references(c, start).await?;
        let nodes: Vec<NodeId> = refs.iter().map(|r| r.0.clone()).collect();
        let variables: Vec<NodeId> = refs.iter().filter(|r| r.2).map(|r| r.0.clone()).collect();
        let mut values = Vec::with_capacity(variables.len());
        let mut access = Vec::with_capacity(variables.len());
        // Small steps: the values may be whole structures.
        for part in variables.chunks(c.limits.read.min(100)) {
            let text = |e: opcua::types::Error| e.to_string();
            values.extend(c.read_values(part).await.map_err(text)?);
            let a = c.read_attributes(part, AttributeId::UserAccessLevel).await;
            access.extend(a.map_err(text)?);
        }
        let mut read = values.into_iter().zip(access);
        let children = refs.iter().zip(nodes).map(|((_, name, variable), id)| {
            let (value, access) = if *variable { read.next() } else { None }.unzip();
            let value = value.and_then(|v| v.value);
            let data_type = value.as_ref().and_then(Wire::of).and_then(suggest);
            let bit = matches!(access.and_then(|a| a.value), Some(Variant::Byte(b)) if b & 2 != 0);
            Child {
                address: node::address(&id, &c.namespaces),
                name: name.clone(),
                variable: *variable,
                value: value
                    .zip(data_type)
                    .and_then(|(v, t)| to_value(&v, t).ok())
                    .map(|v| v.to_string()),
                data_type,
                writable: bit,
            }
        });
        Ok(Page {
            children: children.collect(),
            more,
        })
    }
}

type Reference = (NodeId, String, bool);

async fn references(c: &Connection, start: NodeId) -> Result<(Vec<Reference>, bool), String> {
    let ask = BrowseDescription {
        node_id: start,
        browse_direction: BrowseDirection::Forward,
        reference_type_id: ReferenceTypeId::HierarchicalReferences.into(),
        include_subtypes: true,
        // Objects and variables; no methods and types.
        node_class_mask: NodeClass::Object as u32 | NodeClass::Variable as u32,
        result_mask: BrowseResultMask::All as u32,
    };
    let text = |e: opcua::types::Error| e.to_string();
    let asks = [ask];
    let mut answer = c
        .wait(c.session.browse(&asks, 0, None))
        .await
        .map_err(text)?;
    let mut out: Vec<Reference> = Vec::new();
    loop {
        let r = answer.pop().ok_or("no answer from the server")?;
        if r.status_code != StatusCode::Good {
            return Err(r.status_code.to_string());
        }
        for x in r.references.unwrap_or_default() {
            let id = x.node_id.node_id;
            // The same node can be there twice, under two kinds of reference.
            if !out.iter().any(|o| o.0 == id) {
                let shown = x.display_name.text.as_ref();
                let name = if shown.is_empty() {
                    x.browse_name.name.as_ref()
                } else {
                    shown
                };
                out.push((id, name.to_string(), x.node_class == NodeClass::Variable));
            }
        }
        let next: ByteString = r.continuation_point;
        if next.is_null_or_empty() {
            return Ok((out, false));
        }
        let full = out.len() >= MAX_CHILDREN;
        let points = [next];
        answer = c
            .wait(c.session.browse_next(full, &points))
            .await
            .map_err(text)?;
        if full {
            return Ok((out, true));
        }
    }
}
