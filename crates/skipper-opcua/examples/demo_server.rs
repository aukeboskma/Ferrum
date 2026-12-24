//! An OPC UA server that looks like an S7-1500, to try Skipper without a PLC.
//!
//! `cargo run -p skipper-opcua --example demo_server -- [port]`
//!
//! It accepts the certificate of any client, so use it for trying only.

#[path = "../tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use common::{Options, TestServer, PASSWORD, USER};
use std::time::Duration;

#[tokio::main]
async fn main() {
    let port = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(4840);
    let pki = std::env::temp_dir().join("skipper-opcua-demo");
    let o = Options {
        trust_all: true,
        max_read: 0,
        port,
    };
    let s = TestServer::start_in(o, pki).await;
    println!(
        "opc.tcp://{} (user {USER}, password {PASSWORD}, or no user)",
        s.addr
    );
    let mut t = 0u32;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        t += 1;
        s.set(
            "'DB_Motor'.'Speed'",
            1450.0 + 50.0 * (f64::from(t) / 20.0).sin() as f32,
        );
    }
}
