//! A simulated S7 PLC for `deploy/examples/hmi-demo.json`: three tanks, two pumps,
//! four valves, a temperature transmitter, three lines and the transfers (xfers)
//! between tanks and lines, with a simple ISA-88 phase per tank and per line.
//! For trying out the process displays without hardware:
//!
//! ```text
//! cargo run -p skipper-runtime --example hmi_demo_plc            # listens on 127.0.0.1:10102
//! cargo run -p skipper-runtime --example hmi_demo_plc -- 0.0.0.0:10102
//! ```
//!
//! Behaviour: valves reach their end position one second after the command, pumps
//! run when `Start` is set, P101 fills T101 through XV101, P102 pumps T101 to T102
//! through XV102/XV103. Phase commands (FaseCommando, DBW32) move FaseStatus (DBW30)
//! through Idle/Running/Paused/Held/Stopped/Aborted with the default numbers of the
//! faceplate editor; the PLC clears the command once handled.
//!
//! Lines L201 (fills the tanks), L202 and L203 (take from the tanks) live in DB50..52;
//! the xfers in DB60, four bytes each: `Gevraagd` (requested, written by the operator)
//! in byte 0, `Actief`/`Storing`/`Vrij` in byte 1, `Volgorde` (order of selection) in
//! the word at byte 2. An xfer is active when it is requested and its line runs the
//! production phase; production only starts when all interlocks of the line are met.
//! L203 has `KleppenOk` false to show a blocked start, T102_L203_Xfer is not free.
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

/// Line `n` (0..3): DB of the line.
const LINES: [u16; 3] = [50, 51, 52];
/// Tank `n` (0..3): DB of the tank.
const TANKS: [u16; 3] = [20, 21, 22];
const XFER_DB: u16 = 60;

/// Byte offset of the xfer between tank `t` and line `l` in DB60, if it exists.
fn xfer(t: usize, l: usize) -> Option<u32> {
    if (t, l) == (2, 2) {
        return None; // T103_L203_Xfer does not exist
    }
    u32::try_from((t * 3 + l) * 4).ok()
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
    set_real(&s, 21, 0, 64.0);
    set_real(&s, 21, 4, 4.0);
    set_string(&s, 21, 8, 20, "Rauwe melk");
    for v in 0..4 {
        set_bit(&s, 30, v * 4 + 2, 1, true); // valves start closed
    }
    set_real(&s, 22, 0, 77.0);
    set_real(&s, 22, 4, 3.8);
    set_string(&s, 22, 8, 20, "Room");
    set_real(&s, 40, 0, 6.5);
    for (l, (db, product)) in LINES
        .iter()
        .zip(["Rauwe melk", "Rauwe melk", "Room"])
        .enumerate()
    {
        set_string(&s, *db, 10, 20, product);
        set_bit(&s, *db, 44, 0, true); // NoodstopOk
        set_bit(&s, *db, 44, 1, l != 2); // KleppenOk: false on L203
        set_real(&s, *db, 32, 4.0);
    }
    for t in 0..3 {
        for l in 0..3 {
            if let Some(b) = xfer(t, l) {
                set_bit(&s, XFER_DB, b + 1, 2, (t, l) != (1, 2)); // Vrij
            }
        }
    }
    // Start the demo with T101 receiving from L201 and L202 taking from T102.
    for (t, l) in [(0usize, 0usize), (1, 1)] {
        if let Some(b) = xfer(t, l) {
            set_bit(&s, XFER_DB, b, 0, true);
        }
        set_int(&s, LINES[l], 36, 1);
    }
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
        lines(&s, dt);
        for db in TANKS {
            set_real(&s, db, 34, real(&s, db, 0) * 300.0); // 30 m3 of milk ≈ 30 t
        }
        // Phases and temperature.
        for db in TANKS {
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

/// Lines, their phases and interlocks, and the xfers to and from the tanks.
fn lines(s: &DataStore, dt: f32) {
    for (l, &db) in LINES.iter().enumerate() {
        // Requested xfers of this line, with their tanks.
        let requested: Vec<(usize, u32)> = (0..3)
            .filter_map(|t| xfer(t, l).map(|b| (t, b)))
            .filter(|&(_, b)| bit(s, XFER_DB, b, 0))
            .collect();
        let tank_side = !requested.is_empty();
        set_bit(s, db, 44, 2, l != 0 || tank_side); // BronOk: L201 comes from the trucks
        set_bit(s, db, 44, 3, l == 0 && tank_side || l != 0); // BestemmingOk
        let ok = (0..4).all(|b| bit(s, db, 44, b));
        // Production phase (DBW36/38) and CIP phase (DBW40/42).
        for at in [36u32, 40] {
            let state = int(s, db, at);
            let cmd = int(s, db, at + 2);
            if cmd != 0 {
                let blocked = at == 36 && cmd == 1 && !ok;
                if let Some(n) = phase(state, cmd).filter(|_| !blocked) {
                    set_int(s, db, at, n);
                }
                set_int(s, db, at + 2, 0);
            }
        }
        let running = int(s, db, 36) == 1;
        let cip = int(s, db, 40) == 1;
        // Xfers: active when requested and the line produces; order of selection.
        let mut order = 0i16;
        for t in 0..3 {
            let Some(b) = xfer(t, l) else { continue };
            let req = bit(s, XFER_DB, b, 0);
            let free = bit(s, XFER_DB, b + 1, 2);
            set_bit(s, XFER_DB, b + 1, 0, req && running && free);
            if req {
                order += 1;
            }
            set_int(s, XFER_DB, b + 2, if req { order } else { 0 });
        }
        let active = requested
            .iter()
            .filter(|&&(_, b)| bit(s, XFER_DB, b + 1, 0))
            .count();
        let target = if running && active > 0 { 20.0 } else { 0.0 };
        let flow = real(s, db, 2);
        let flow = flow + (target - flow) * 0.2;
        let flow = if flow < 0.05 { 0.0 } else { flow };
        set_real(s, db, 2, flow);
        set_real(s, db, 6, real(s, db, 6) + flow * 1000.0 / 3600.0 * dt);
        let temp = real(s, db, 32);
        set_real(
            s,
            db,
            32,
            temp + ((if cip { 75.0 } else { 4.0 }) - temp) * 0.02,
        );
        // Step number: 0 idle, 10 waiting for a route, 20 production, 100 CIP.
        let step = match (cip, running, active > 0) {
            (true, _, _) => 100,
            (false, true, true) => 20,
            (false, true, false) => 10,
            _ => 0,
        };
        set_int(s, db, 0, step);
        // Level: the flow goes to (L201) or comes from (L202/L203) the active tanks.
        if active > 0 {
            let per_tank = flow / f32::from(u8::try_from(active).unwrap_or(1)) * dt / 3600.0 / 30.0
                * 100.0
                * 4.0;
            for &(t, b) in &requested {
                if bit(s, XFER_DB, b + 1, 0) {
                    let level = real(s, TANKS[t], 0);
                    let next = if l == 0 {
                        level + per_tank
                    } else {
                        level - per_tank
                    };
                    set_real(s, TANKS[t], 0, next.clamp(0.0, 100.0));
                }
            }
        }
    }
}
