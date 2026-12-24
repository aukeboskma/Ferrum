//! A switch and a UPS to try Skipper with.
//!
//! ```text
//! cargo run -p skipper-snmp --example demo_devices -- 1610
//! ```
//!
//! The switch listens on that port, the UPS on the next one, both on this machine with
//! community `demo`. Type `mains`, `port <number>`, `fault` or `silent` and Enter to switch
//! something off and on again.

#[path = "../tests/common/mod.rs"]
mod common;

use common::{Agent, V};
use std::collections::HashSet;
use std::io::BufRead;

#[tokio::main]
async fn main() {
    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(1610);
    let switch = Agent::start(&format!("127.0.0.1:{port}"), "demo").await;
    switch.switch("sw-control-1", 24);
    for (i, name) in [
        (1, "PLC1"),
        (3, "PLC2"),
        (5, "Server A"),
        (7, "Server B"),
        (23, "Uplink"),
    ] {
        switch.set(&format!("ifAlias.{i}"), V::Text(name));
    }
    let ups = Agent::start(&format!("127.0.0.1:{}", port + 1), "demo").await;
    ups.ups("ups-control-1");
    println!(
        "switch at {}, UPS at {}, community demo",
        switch.addr, ups.addr
    );

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let mut off: HashSet<String> = HashSet::new();
    loop {
        let Some(line) = rx.recv().await else {
            // Without a keyboard: keep running.
            std::future::pending::<()>().await;
            return;
        };
        let line = line.trim().to_string();
        let on = off.remove(&line);
        if !on {
            off.insert(line.clone());
        }
        match line.split_once(' ').unwrap_or((&line, "")) {
            ("mains", _) => ups.mains(on),
            ("silent", _) => switch.silent(!on),
            ("port", n) if n.parse::<u32>().is_ok() => {
                switch.set(&format!("ifOperStatus.{n}"), V::Int(if on { 1 } else { 2 }));
            }
            ("fault", _) if on => ups.remove("upsAlarmDescr.1"),
            ("fault", _) => ups.set("upsAlarmDescr.1", V::Oid("1.3.6.1.2.1.33.1.6.3.1")),
            _ => println!("mains, port <number>, fault or silent"),
        }
        println!("{line}: {}", if on { "on again" } else { "off" });
    }
}
