//! A simulated S7 PLC for `deploy/examples/hmi-demo.json`: two tanks, two pumps,
//! four valves and a temperature transmitter, with a simple ISA-88 phase per tank.
//! For trying out the process displays without hardware:
//!
//! ```text
//! cargo run -p ferrum-runtime --example hmi_demo_plc            # listens on 127.0.0.1:10102
//! cargo run -p ferrum-runtime --example hmi_demo_plc -- 0.0.0.0:10102
//! ```
//!
//! Behaviour: valves reach their end position one second after the command, pumps
//! run when `Start` is set, P101 fills T101 through XV101, P102 pumps T101 to T102
//! through XV102/XV103. Phase commands (FaseCommando, DBW32) move FaseStatus (DBW30)
//! through Idle/Running/Paused/Held/Stopped/Aborted with the default numbers of the
//! faceplate editor; the PLC clears the command once handled.
//!
//! Every writable bit sits alone in its byte (bit 0): the snap7-server simulator
//! writes a bit as a whole byte, a real S7 CPU does not.

use snap7_server::{DataStore, S7Server, ServerConfig};
use std::time::{Duration, Instant};

fn real(s: &DataStore, db: u16, at: u32) -> f32 {
    let b = s.read_bytes(db, at, 4);
    f32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
fn set_real(s: &DataStore, db: u16, at: u32, v: f32) {
    s.write_bytes(db, at, &v.to_be_bytes());
}
fn int(s: &DataStore, db: u16, at: u32) -> i16 {
    let b = s.read_bytes(db, at, 2);
    i16::from_be_bytes([b[0], b[1]])
}
fn set_int(s: &DataStore, db: u16, at: u32, v: i16) {
    s.write_bytes(db, at, &v.to_be_bytes());
}
fn bit(s: &DataStore, db: u16, byte: u32, b: u8) -> bool {
    s.read_bytes(db, byte, 1)[0] & (1 << b) != 0
}
fn set_bit(s: &DataStore, db: u16, byte: u32, b: u8, on: bool) {
    let v = s.read_bytes(db, byte, 1)[0];
    let n = if on { v | (1 << b) } else { v & !(1 << b) };
    if n != v {
        s.write_bytes(db, byte, &[n]);
    }
}
fn set_string(s: &DataStore, db: u16, at: u32, max: u8, text: &str) {
    let mut b = vec![max, u8::try_from(text.len()).unwrap_or(max)];
    b.extend_from_slice(text.as_bytes());
    s.write_bytes(db, at, &b);
}

/// ISA-88 phase per tank: (state, command) -> new state.
fn phase(state: i16, cmd: i16) -> Option<i16> {
    Some(match (state, cmd) {
        (0, 1) => 1,                              // Idle --Start--> Running
        (1, 3) => 4,                              // Running --Pause--> Paused
        (4, 4) => 1,                              // Paused --Resume--> Running
        (1 | 4, 5) => 6,                          // --Hold--> Held
        (6, 6) => 1,                              // Held --Restart--> Running
        (1 | 4 | 6, 2) => 9,                      // --Stop--> Stopped
        (1 | 3 | 4 | 5 | 6 | 7 | 8 | 9, 7) => 11, // --Abort--> Aborted
        (2 | 9 | 11, 8) => 0,                     // --Reset--> Idle
        _ => return None,
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bind = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:10102".into());
    let s = DataStore::new();
    set_real(&s, 20, 0, 42.0);
    set_real(&s, 20, 4, 4.2);
    set_string(&s, 20, 8, 20, "Rauwe melk");
    set_real(&s, 21, 0, 18.0);
    set_real(&s, 21, 4, 4.0);
    set_string(&s, 21, 8, 20, "Rauwe melk");
    for v in 0..4 {
        set_bit(&s, 30, v * 4 + 2, 1, true); // valves start closed
    }
    set_real(&s, 40, 0, 6.5);
    let server = S7Server::bind(ServerConfig {
        bind_addr: bind.parse()?,
        max_connections: 16,
    })
    .await?;
    println!("demo PLC on {}", server.local_addr()?);
    tokio::spawn(server.serve(s.clone()));

    let mut since: [Option<Instant>; 4] = [None; 4];
    let mut last_cmd = [false; 4];
    let dt = 0.2f32;
    let mut t = 0f32;
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        t += dt;
        // Valves: end position one second after the command changes.
        // Valve n: Open = DBX(4n).0, Hand = DBX(4n+1).0, IsOpen/IsDicht = DBX(4n+2).0/.1.
        for i in 0..4usize {
            let at = u32::try_from(i).unwrap_or(0) * 4;
            let cmd = bit(&s, 30, at, 0);
            if cmd != last_cmd[i] {
                last_cmd[i] = cmd;
                since[i] = Some(Instant::now());
                set_bit(&s, 30, at + 2, 0, false);
                set_bit(&s, 30, at + 2, 1, false);
            }
            if since[i].is_some_and(|t| t.elapsed() > Duration::from_secs(1)) {
                since[i] = None;
                set_bit(&s, 30, at + 2, 0, cmd);
                set_bit(&s, 30, at + 2, 1, !cmd);
            }
        }
        let open = |n: u32| bit(&s, 30, n * 4 + 2, 0);
        // Pumps: run on Start, speed ramps.
        let mut flow = [0f32; 2];
        for (p, base) in [(0usize, 0u32), (1, 10)] {
            let start = bit(&s, 10, base + 1, 0) && !bit(&s, 10, base, 1);
            set_bit(&s, 10, base, 0, start);
            let rpm = real(&s, 10, base + 2);
            let target = if start { 1450.0 } else { 0.0 };
            let rpm = rpm + (target - rpm) * 0.3;
            set_real(&s, 10, base + 2, if rpm.abs() < 1.0 { 0.0 } else { rpm });
            let path_open = if p == 0 { open(0) } else { open(1) && open(2) };
            flow[p] = if path_open { rpm / 1450.0 * 25.0 } else { 0.0 };
            set_real(&s, 10, base + 6, flow[p]);
        }
        // Levels: 25 m3/h into a 30 m3 tank ≈ 0.023 %/s per m3/h.
        let k = dt / 3600.0 / 30.0 * 100.0;
        let l1 = (real(&s, 20, 0) + (flow[0] - flow[1]) * k * 20.0).clamp(0.0, 100.0);
        let l2 = (real(&s, 21, 0) + flow[1] * k * 20.0 - if open(3) { 0.05 } else { 0.0 })
            .clamp(0.0, 100.0);
        set_real(&s, 20, 0, l1);
        set_real(&s, 21, 0, l2);
        // Phases and temperature.
        for db in [20u16, 21] {
            let state = int(&s, db, 30);
            let cmd = int(&s, db, 32);
            if cmd != 0 {
                if let Some(n) = phase(state, cmd) {
                    set_int(&s, db, 30, n);
                }
                set_int(&s, db, 32, 0);
            }
            let running = int(&s, db, 30) == 1;
            let temp = real(&s, db, 4);
            let target = if running { 72.0 } else { 4.0 };
            set_real(&s, db, 4, temp + (target - temp) * 0.01);
        }
        set_real(&s, 40, 0, 6.5 + (t / 7.0).sin() * 0.4);
    }
}
