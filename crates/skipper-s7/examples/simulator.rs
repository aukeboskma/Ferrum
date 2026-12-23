//! A simulated PLC for trying Skipper without hardware.
//!
//! ```text
//! cargo run -p skipper-s7 --example simulator -- 127.0.0.1:10102
//! cargo run -p skipper-s7-cli -- --host 127.0.0.1:10102 poll DB1.DBD0:REAL DB1.DBX4.0
//! ```
//!
//! DB1.DBD0 is a REAL that follows a sine wave, DB1.DBX4.0 toggles every second,
//! DB1.DBW6 counts up.

use snap7_server::{DataStore, S7Server, ServerConfig};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bind = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:10102".into());
    let store = DataStore::new();
    let server = S7Server::bind(ServerConfig {
        bind_addr: bind.parse()?,
        max_connections: 16,
    })
    .await?;
    println!("simulated PLC on {}", server.local_addr()?);
    let s = store.clone();
    tokio::spawn(async move {
        let mut t: u32 = 0;
        loop {
            let pv = 50.0 + 25.0 * ((t as f32) / 50.0).sin();
            s.write_bytes(1, 0, &pv.to_be_bytes());
            s.write_bytes(1, 4, &[u8::from((t / 10) % 2 == 0)]);
            s.write_bytes(1, 6, &((t / 10) as u16).to_be_bytes());
            t = t.wrapping_add(1);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    server.serve(store).await?;
    Ok(())
}
