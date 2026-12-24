//! OPC UA server that looks like an S7-1500, for the tests and the demo.

use opcua::crypto::SecurityPolicy;
use opcua::nodes::{AccessLevel, VariableBuilder};
use opcua::server::address_space::AddressSpace;
use opcua::server::diagnostics::NamespaceMetadata;
use opcua::server::node_manager::memory::{simple_node_manager, SimpleNodeManager};
use opcua::server::{ServerBuilder, ServerHandle, ServerUserToken, ANONYMOUS_USER_TOKEN_ID};
use opcua::types::{
    Array, DataTypeId, DataValue, MessageSecurityMode, NodeId, NumericRange, ObjectId, Variant,
    VariantScalarTypeId,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::task::JoinHandle;

pub const NAMESPACE: &str = "http://www.siemens.com/simatic-s7-opcua";
pub const USER: &str = "skipper";
pub const PASSWORD: &str = "Made-up-1";

pub struct TestServer {
    pub addr: SocketAddr,
    pub nodes: Arc<SimpleNodeManager>,
    pub handle: ServerHandle,
    task: JoinHandle<()>,
    /// Where the server keeps the certificates.
    pub pki: PathBuf,
}

/// How strict the server is.
#[derive(Clone, Copy, Default)]
pub struct Options {
    /// Accept the certificate of any client.
    pub trust_all: bool,
    /// No more nodes than this in one read; 0 = the default.
    pub max_read: usize,
    pub port: u16,
}

pub fn id(symbol: &str) -> String {
    symbol.replace('\'', "\"")
}

fn variable(
    space: &mut AddressSpace,
    parent: &NodeId,
    ns: u16,
    text: &str,
    v: Variant,
    write: bool,
) {
    let text = id(text);
    let name = text
        .rsplit("\".")
        .next()
        .unwrap_or(&text)
        .trim_matches('"')
        .to_string();
    let ty = match &v {
        Variant::Array(a) => a.value_type,
        v => v.scalar_type_id().expect("scalar"),
    };
    let node = NodeId::new(ns, text);
    let mut b = VariableBuilder::new(&node, name.as_str(), name.as_str())
        .data_type(NodeId::new(0, ty as u32))
        .value(v)
        .organized_by(parent.clone());
    if write {
        b = b.writable();
    } else {
        b = b
            .access_level(AccessLevel::CURRENT_READ)
            .user_access_level(AccessLevel::CURRENT_READ);
    }
    assert!(b.insert(space));
}

fn fill(space: &mut AddressSpace, ns: u16) {
    let root: NodeId = ObjectId::ObjectsFolder.into();
    let folder = |space: &mut AddressSpace, id_: &str, name: &str, parent: &NodeId| {
        let n = NodeId::new(ns, id(id_));
        assert!(space.add_folder(&n, name, name, parent));
        n
    };
    let plc = folder(space, "PLC", "PLC_1", &root);
    let blocks = folder(space, "DataBlocksGlobal", "DataBlocksGlobal", &plc);
    let motor = folder(space, "'DB_Motor'", "DB_Motor", &blocks);
    for (n, v, w) in [
        ("Running", Variant::Boolean(true), false),
        ("Start", Variant::Boolean(false), true),
        ("Speed", Variant::Float(1450.5), true),
        ("Hours", Variant::Double(12.25), true),
        ("Mode", Variant::Int16(-3), true),
        ("Status", Variant::UInt16(0xBEEF), true),
        ("Count", Variant::Int32(100_000), true),
        ("Name", Variant::from("Pump 1"), true),
        ("Delay", Variant::Int32(2500), true),
    ] {
        variable(space, &motor, ns, &format!("'DB_Motor'.'{n}'"), v, w);
    }
    let bcd = [0x26, 0x12, 0x24, 0x04, 0x30, 0x15, 0x00, 0x05].map(Variant::Byte);
    let dt = Array::new(VariantScalarTypeId::Byte, bcd.to_vec()).expect("array");
    variable(
        space,
        &motor,
        ns,
        "'DB_Motor'.'Started'",
        Variant::Array(Box::new(dt)),
        true,
    );
    let many = folder(space, "'DB_Many'", "DB_Many", &blocks);
    for i in 0..250 {
        variable(
            space,
            &many,
            ns,
            &format!("'DB_Many'.'V'[{i}]"),
            Variant::Int32(i),
            true,
        );
    }
    let _ = DataTypeId::Boolean;
}

fn builder(o: Options, pki: &PathBuf) -> ServerBuilder {
    let users = [ANONYMOUS_USER_TOKEN_ID, "user"];
    let mut b = ServerBuilder::new()
        .application_name("PLC_1 of the test")
        .application_uri("urn:test:plc")
        .product_uri("urn:test")
        .create_sample_keypair(true)
        .pki_dir(pki)
        .host("127.0.0.1")
        .discovery_urls(vec!["/".into()])
        .trust_client_certs(o.trust_all)
        .add_user_token("user", ServerUserToken::user_pass(USER, PASSWORD));
    for (n, p, m) in [
        ("none", SecurityPolicy::None, MessageSecurityMode::None),
        (
            "old",
            SecurityPolicy::Basic128Rsa15,
            MessageSecurityMode::SignAndEncrypt,
        ),
        (
            "sign",
            SecurityPolicy::Basic256Sha256,
            MessageSecurityMode::Sign,
        ),
        (
            "both",
            SecurityPolicy::Basic256Sha256,
            MessageSecurityMode::SignAndEncrypt,
        ),
        (
            "aes",
            SecurityPolicy::Aes256Sha256RsaPss,
            MessageSecurityMode::SignAndEncrypt,
        ),
    ] {
        b = b.add_endpoint(n, ("/", p, m, &users as &[&str]));
    }
    if o.max_read > 0 {
        b.limits_mut().operational.max_nodes_per_read = o.max_read;
    }
    b
}

impl TestServer {
    pub async fn start(o: Options) -> TestServer {
        let dir = format!(
            "skipper-ua-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        );
        let pki = std::env::temp_dir().join(dir.replace(['(', ')'], ""));
        Self::start_in(o, pki).await
    }

    /// With the certificates of an earlier server.
    pub async fn start_in(o: Options, pki: PathBuf) -> TestServer {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", o.port))
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("address");
        let space = NamespaceMetadata {
            namespace_uri: NAMESPACE.into(),
            ..Default::default()
        };
        let (server, handle) = builder(o, &pki)
            .port(addr.port())
            .with_node_manager(simple_node_manager(space, "plc"))
            .build()
            .expect("server");
        let nodes = handle
            .node_managers()
            .get_of_type::<SimpleNodeManager>()
            .expect("nodes");
        let ns = handle.get_namespace_index(NAMESPACE).expect("namespace");
        fill(&mut nodes.address_space().write(), ns);
        let task = tokio::spawn(async move {
            let _ = server.run_with(listener).await;
        });
        TestServer {
            addr,
            nodes,
            handle,
            task,
            pki,
        }
    }

    fn node(&self, symbol: &str) -> NodeId {
        let ns = self
            .handle
            .get_namespace_index(NAMESPACE)
            .expect("namespace");
        NodeId::new(ns, id(symbol))
    }

    pub fn set(&self, symbol: &str, v: impl Into<Variant>) {
        self.set_data(symbol, DataValue::new_now(v));
    }

    pub fn set_data(&self, symbol: &str, v: DataValue) {
        let n = self.node(symbol);
        self.nodes
            .set_value(self.handle.subscriptions(), &n, None::<&NumericRange>, v)
            .expect("set");
    }

    /// Stop at once, as when the power goes.
    pub async fn kill(self) -> PathBuf {
        self.handle.cancel();
        self.task.abort();
        let _ = self.task.await;
        self.pki
    }
}
