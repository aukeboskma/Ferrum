//! A simulated S7 PLC for an import file made by
//! `skipper step7 --units` (templates `TP_Tank`, `TP_Lijn`, `TP_Unit`, `TP_Fase`, `TP_Xfer`). It serves
//! every address of that file, so the process displays and faceplates can be tried with
//! the real PLC layout but without the PLC:
//!
//! ```text
//! cargo run -p skipper-runtime --example units_demo_plc -- plc1.json
//! cargo run -p skipper-runtime --example units_demo_plc -- plc1.json 0.0.0.0:10103
//! ```
//!
//! Point the device of the import file at this address (`skipper step7 --units ...
//! --address 127.0.0.1:10103 --slot 2`). All values are simulated:
//!
//! * Phases (`<phase>_State`, `_C`, `_StepNo`) follow the phase commands
//!   (`CtrlID << 16`): Start, Reset, Hold, Restart, Abort, Finalize and Stop. The PLC
//!   clears the command once handled, like the real phase logic.
//! * Tanks fill while their fill phase or an incoming transfer runs and empty while the
//!   empty phase or an outgoing transfer runs; a fill phase completes at 95 %, an empty
//!   phase at 5 %, and the tank then starts the other phase after a pause.
//! * Transfers: the request/release command (1073741824) toggles `Acquired`. An acquired
//!   transfer is queued (`Gevraagd`) until its line runs production, then active, and
//!   counts up its amount. A few transfers are interlocked.
//! * Production units (`TP_Unit`): recipe, material and amounts of the running and queued
//!   batch, and interlocks and running faults of phases, see `demo_plc/unit_phases.rs`.
//! * Unit timers: the cleaned time left counts down (hours), the product time counts
//!   up in minutes while the tank holds product.
//! * Control modules (valves, motors, I/O, controllers): see `demo_plc/control_modules.rs`.
//! * The demo plant with its P&ID displays: see `demo_plc/plant.rs`.

use std::collections::HashMap;
use std::time::Duration;

use skipper_core::DataType;
use skipper_model::{Instance, Resolver, Template};
use skipper_s7::S7Address;
use snap7_server::{DataStore, S7Server, ServerConfig};

#[path = "demo_plc/batches.rs"]
mod batches;
#[path = "demo_plc/control_modules.rs"]
mod control_modules;
#[path = "demo_plc/plant.rs"]
mod plant;
#[path = "demo_plc/unit_phases.rs"]
mod unit_phases;

const ACQUIRE: i32 = 1_073_741_824;
const IDLE: i16 = 512;
const RUNNING: i16 = 1152;
const COMPLETE: i16 = 2048;
const HELD: i16 = 4224;
const ABORTED: i16 = 8192;
const STOPPED: i16 = 16384;

/// Deterministic pseudo-random number from a name (FNV-1a).
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

struct Plc {
    s: DataStore,
    tags: HashMap<(String, String), S7Address>,
}

impl Plc {
    fn addr(&self, obj: &str, attr: &str) -> Option<&S7Address> {
        self.tags.get(&(obj.to_string(), attr.to_string()))
    }
    fn get(&self, obj: &str, attr: &str) -> f64 {
        let Some(a) = self.addr(obj, attr) else {
            return 0.0;
        };
        let b = self.s.read_bytes(a.db, a.start, a.byte_len());
        match a.data_type {
            DataType::Bool => f64::from(u8::from(b[0] & (1 << a.bit) != 0)),
            DataType::Word | DataType::Int => f64::from(i16::from_be_bytes([b[0], b[1]])),
            DataType::DInt | DataType::DWord => {
                f64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
            }
            DataType::Real => f64::from(f32::from_be_bytes([b[0], b[1], b[2], b[3]])),
            _ => 0.0,
        }
    }
    #[allow(clippy::cast_possible_truncation)]
    fn set(&self, obj: &str, attr: &str, v: f64) {
        let Some(a) = self.addr(obj, attr) else {
            return;
        };
        match a.data_type {
            DataType::Bool => {
                let old = self.s.read_bytes(a.db, a.start, 1)[0];
                let new = if v != 0.0 {
                    old | (1 << a.bit)
                } else {
                    old & !(1 << a.bit)
                };
                if new != old {
                    self.s.write_bytes(a.db, a.start, &[new]);
                }
            }
            DataType::Word | DataType::Int => {
                self.s.write_bytes(a.db, a.start, &(v as i16).to_be_bytes());
            }
            DataType::DInt | DataType::DWord => {
                self.s.write_bytes(a.db, a.start, &(v as i32).to_be_bytes());
            }
            DataType::Real => {
                self.s.write_bytes(a.db, a.start, &(v as f32).to_be_bytes());
            }
            _ => {}
        }
    }
    /// A STRING: its size, the length and the characters.
    fn text(&self, obj: &str, attr: &str, v: &str) {
        let Some(a) = self.addr(obj, attr) else {
            return;
        };
        if let DataType::String(size) = a.data_type {
            let n = v.len().min(usize::from(size));
            let mut b = vec![size, u8::try_from(n).unwrap_or(size)];
            b.extend(&v.as_bytes()[..n]);
            self.s.write_bytes(a.db, a.start, &b);
        }
    }
    fn flag(&self, obj: &str, attr: &str, on: bool) {
        self.set(obj, attr, f64::from(u8::from(on)));
    }
}

/// One phase of a unit: `<prefix>_State`, `_C`, `_StepNo`. The prefix is empty for a phase
/// that is an object of its own (`TP_Fase`).
struct Phase {
    unit: String,
    prefix: &'static str,
    /// Seconds in the current state.
    t: f64,
    /// Step numbers of the phase in the PLC program; empty = 10, 20, 30, ...
    steps: Vec<f64>,
}

impl Phase {
    fn attr(&self, a: &str) -> String {
        if self.prefix.is_empty() {
            return a.to_string();
        }
        format!("{}_{a}", self.prefix)
    }
    #[allow(clippy::cast_possible_truncation)]
    fn state(&self, p: &Plc) -> i16 {
        p.get(&self.unit, &self.attr("State")) as i16
    }
    fn go(&mut self, p: &Plc, state: i16) {
        p.set(&self.unit, &self.attr("State"), f64::from(state));
        self.t = 0.0;
    }
    /// Handle a command in `<phase>_C`, then advance the step number.
    #[allow(clippy::cast_possible_truncation)]
    fn tick(&mut self, p: &Plc, dt: f64) {
        self.t += dt;
        let c = p.get(&self.unit, &self.attr("C")) as i32;
        if c != 0 {
            let s = self.state(p);
            let next = match (c >> 16, s) {
                // An interlocked phase does not start.
                (1, IDLE) if p.get(&self.unit, &self.attr("IL")) == 0.0 => Some(RUNNING),
                (2, COMPLETE | ABORTED | STOPPED) => Some(IDLE),
                (4, RUNNING) => Some(HELD),
                (8, HELD) => Some(RUNNING),
                (16, RUNNING | HELD | STOPPED) => Some(ABORTED),
                (32, RUNNING) => Some(COMPLETE),
                (64, RUNNING | HELD) => Some(STOPPED),
                _ => None,
            };
            if let Some(n) = next {
                self.go(p, n);
            }
            p.set(&self.unit, &self.attr("C"), 0.0);
        }
        let step = match self.state(p) {
            RUNNING | HELD if !self.steps.is_empty() => {
                #[allow(clippy::cast_sign_loss)]
                let i = (self.t / 20.0) as usize;
                self.steps[i % self.steps.len()]
            }
            RUNNING | HELD => 10.0 * (1.0 + (self.t / 20.0).floor().min(8.0)),
            COMPLETE => 99.0,
            _ => 0.0,
        };
        if self.state(p) != HELD {
            p.set(&self.unit, &self.attr("StepNo"), step);
        }
    }
}

struct Xfer {
    name: String,
    /// Unit whose DB holds the struct (the tank, or a WW unit).
    holder: String,
    line: String,
    /// True when the product flows into `holder`.
    into_holder: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let file = args
        .next()
        .ok_or("usage: units_demo_plc <import.json> [bind address]")?;
    let bind = args.next().unwrap_or_else(|| "127.0.0.1:10103".into());
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    let templates: Vec<Template> = serde_json::from_value(v["templates"].clone())?;
    let instances: Vec<Instance> = serde_json::from_value(v["instances"].clone())?;
    let resolver = Resolver::new(&templates, &instances)?;
    let mut tags = HashMap::new();
    for t in resolver.all_tags()? {
        if let Some(a) = t.address.as_ref().and_then(|a| a.s7()) {
            tags.insert((t.instance, t.attribute), a.clone());
        }
    }
    let p = Plc {
        s: DataStore::new(),
        tags,
    };
    let of =
        |tpl: &str| -> Vec<&Instance> { instances.iter().filter(|i| i.template == tpl).collect() };
    let tanks: Vec<String> = of("TP_Tank").iter().map(|i| i.name.clone()).collect();
    let lines: Vec<String> = [of("TP_Lijn"), of("TP_Unit")]
        .concat()
        .iter()
        .map(|i| i.name.clone())
        .collect();
    let xfers: Vec<Xfer> = of("TP_Xfer")
        .iter()
        .filter_map(|i| {
            let holder = i.parent.clone()?;
            let base = i.name.strip_suffix("_Xfer")?;
            let (from, to) = base.split_once('_')?;
            let into_holder = to == holder;
            let line = if into_holder { from } else { to }.to_string();
            Some(Xfer {
                name: i.name.clone(),
                holder,
                line,
                into_holder,
            })
        })
        .collect();

    // Start values.
    let mut phases = Vec::new();
    for t in &tanks {
        let h = hash(t);
        let level = 5.0 + (h % 90) as f64;
        p.set(t, "Level", level);
        p.set(t, "Temp", 4.0 + (h % 30) as f64 / 10.0);
        p.set(t, "MaterialID", 1000.0 + (h % 40) as f64);
        p.set(t, "Estat", 1.0);
        p.set(t, "Cstat", 1.0);
        p.set(t, "RemainTimeCleaned", 4.0 + (h % 68) as f64);
        p.set(t, "ActualProductTime", (h % 3000) as f64);
        for prefix in ["Fill", "Empt", "Agit"] {
            phases.push(Phase {
                unit: t.clone(),
                prefix,
                t: (h % 60) as f64,
                steps: Vec::new(),
            });
            p.set(t, &format!("{prefix}_State"), f64::from(IDLE));
        }
        match h % 4 {
            0 => p.set(t, "Fill_State", f64::from(RUNNING)),
            1 => p.set(t, "Empt_State", f64::from(RUNNING)),
            _ => {}
        }
        if h % 3 == 0 {
            p.set(t, "Agit_State", f64::from(RUNNING));
        }
    }
    for l in &lines {
        let h = hash(l);
        // With phase objects the production phase is one of those, at the same address.
        if p.addr(&format!("{l}_Prod"), "C").is_none() {
            phases.push(Phase {
                unit: l.clone(),
                prefix: "Prod",
                t: (h % 60) as f64,
                steps: Vec::new(),
            });
        }
        let running = h % 3 != 0;
        p.set(
            l,
            "Prod_State",
            f64::from(if running { RUNNING } else { IDLE }),
        );
        p.set(l, "MaterialID", 1000.0 + (h % 40) as f64);
        if running {
            p.set(l, "WorkID", 50_000.0 + (h % 9000) as f64);
            p.set(l, "BatchID", 200_000.0 + (h % 90_000) as f64);
        }
    }
    // Per line the first free transfer is acquired at start.
    let mut taken: HashMap<&str, i32> = HashMap::new();
    for x in &xfers {
        let interlocked = hash(&x.name) % 7 == 0;
        p.flag(&x.name, "Interlock", interlocked);
        if !interlocked && !taken.contains_key(x.line.as_str()) {
            taken.insert(&x.line, 1);
            p.set(&x.name, "Acquired", 1.0);
            p.set(&x.name, "Volgorde", 1.0);
            p.set(
                &x.name,
                "Doel",
                10_000.0 + (hash(&x.name) % 20) as f64 * 1000.0,
            );
        }
    }

    let mut units = unit_phases::start(&p, &instances, &v["step_texts"], &mut phases);
    let mut cms = control_modules::start(&p, &instances);
    let mut plant = plant::start(&p, &instances, &mut phases);

    let server = S7Server::bind(ServerConfig {
        bind_addr: bind.parse()?,
        max_connections: 16,
    })
    .await?;
    println!(
        "simulated PLC on {}: {} tanks, {} lines, {} transfers, {} control modules, {} addresses",
        server.local_addr()?,
        tanks.len(),
        lines.len(),
        xfers.len(),
        cms.len(),
        p.tags.len()
    );
    tokio::spawn(server.serve(p.s.clone()));

    let dt = 0.5;
    let mut rest: HashMap<String, f64> = HashMap::new();
    // Seconds towards the next minute of product time, per tank.
    let mut product_s: HashMap<String, f64> = HashMap::new();
    let mut clock = 0.0;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        clock += dt;
        control_modules::tick(&p, &mut cms, dt, clock);
        unit_phases::tick(&p, &mut units, dt, clock);
        for ph in &mut phases {
            ph.tick(&p, dt);
        }
        // Transfers.
        let mut flow: HashMap<&str, f64> = HashMap::new();
        for x in &xfers {
            #[allow(clippy::cast_possible_truncation)]
            let cmd = p.get(&x.name, "Commando") as i32;
            if cmd & ACQUIRE != 0 {
                let on = p.get(&x.name, "Acquired") == 0.0;
                p.set(&x.name, "Acquired", f64::from(u8::from(on)));
                let n = taken.entry(&x.line).or_insert(0);
                if on {
                    *n += 1;
                    p.set(&x.name, "Volgorde", f64::from(*n));
                    p.set(&x.name, "Hoeveelheid", 0.0);
                    p.set(&x.name, "Doel", 15_000.0);
                } else {
                    *n = (*n - 1).max(0);
                    p.set(&x.name, "Volgorde", 0.0);
                }
                p.set(&x.name, "Commando", 0.0);
            }
            let acquired = p.get(&x.name, "Acquired") != 0.0;
            let line_runs = p.get(&x.line, "Prod_State") == f64::from(RUNNING);
            let active = acquired && line_runs && p.get(&x.name, "Interlock") == 0.0;
            p.set(
                &x.name,
                "Status",
                f64::from(if active { RUNNING } else { IDLE }),
            );
            p.flag(&x.name, "Actief", active);
            p.flag(&x.name, "Gevraagd", acquired && !active);
            p.flag(&x.name, "Geselecteerd", active);
            p.set(
                &x.name,
                "Gealloceerd",
                if acquired {
                    p.get(&x.line, "BatchID")
                } else {
                    0.0
                },
            );
            if active {
                let rate = 6.0; // l/s
                p.set(
                    &x.name,
                    "Hoeveelheid",
                    p.get(&x.name, "Hoeveelheid") + rate * dt,
                );
                *flow.entry(&x.holder).or_insert(0.0) +=
                    if x.into_holder { 0.15 } else { -0.15 } * dt;
            }
        }
        // Tanks.
        for t in &tanks {
            // Counts every half second, so a gap or a double reader shows up in the historian.
            p.set(t, "Counter", clock * 2.0);
            let fill = p.get(t, "Fill_State") == f64::from(RUNNING);
            let empt = p.get(t, "Empt_State") == f64::from(RUNNING);
            let mut level = p.get(t, "Level") + flow.get(t.as_str()).copied().unwrap_or(0.0);
            if fill {
                level += 0.08 * dt;
            }
            if empt {
                level -= 0.08 * dt;
            }
            let level = level.clamp(0.0, 100.0);
            p.set(t, "Level", level);
            let volume = level / 100.0 * 30_000.0;
            p.set(t, "Volume", volume);
            p.set(t, "Weight", volume * 1.03);
            let temp = p.get(t, "Temp");
            let target = 4.0 + (hash(t) % 30) as f64 / 10.0;
            p.set(
                t,
                "Temp",
                temp + (target - temp) * 0.05 + ((level * 7.0).sin() * 0.02),
            );
            // Unit timers: cleaned time counts down in hours, product time up in minutes
            // while there is product in the tank (reset when empty).
            let clean = (p.get(t, "RemainTimeCleaned") - dt / 3600.0).max(0.0);
            p.set(t, "RemainTimeCleaned", clean);
            p.flag(t, "CleanedTimeWarning", clean < 2.0);
            let minutes = product_s.entry(t.clone()).or_insert(0.0);
            *minutes += dt;
            if level < 2.0 {
                p.set(t, "ActualProductTime", 0.0);
                *minutes = 0.0;
            } else if *minutes >= 60.0 {
                *minutes -= 60.0;
                p.set(t, "ActualProductTime", p.get(t, "ActualProductTime") + 1.0);
            }
            let product = p.get(t, "ActualProductTime");
            p.flag(t, "ProductTimeWarning", product > 2400.0);
            p.flag(t, "ProductTimeFault", product > 2880.0);
            p.flag(t, "LowLevel", level < 10.0);
            p.flag(t, "HighLevel", level > 90.0);
            p.flag(t, "Empty", level < 2.0);
            p.flag(t, "Full", level > 98.0);
            let running = ["Fill", "Empt", "Agit"]
                .iter()
                .any(|ph| p.get(t, &format!("{ph}_State")) == f64::from(RUNNING));
            let held = ["Fill", "Empt", "Agit"]
                .iter()
                .any(|ph| p.get(t, &format!("{ph}_State")) == f64::from(HELD));
            p.flag(t, "AnyPhaseRunning", running);
            p.flag(t, "AnyPhaseHeld", held);
            if running && p.get(t, "WorkID") == 0.0 {
                p.set(t, "WorkID", 50_000.0 + (hash(t) % 9000) as f64);
                p.set(t, "BatchID", 200_000.0 + (hash(t) % 90_000) as f64);
                p.set(t, "Allocated", p.get(t, "BatchID"));
            }
            // Fill completes at 95 %, empty at 5 %; after a pause the other phase starts.
            if fill && level >= 95.0 {
                p.set(t, "Fill_State", f64::from(COMPLETE));
                rest.insert(t.clone(), 0.0);
            }
            if empt && level <= 5.0 {
                p.set(t, "Empt_State", f64::from(COMPLETE));
                rest.insert(t.clone(), 0.0);
            }
            if let Some(r) = rest.get_mut(t) {
                *r += dt;
                if *r > 30.0 {
                    rest.remove(t);
                    let filled = p.get(t, "Fill_State") == f64::from(COMPLETE);
                    p.set(
                        t,
                        "Fill_State",
                        f64::from(if filled { IDLE } else { RUNNING }),
                    );
                    p.set(
                        t,
                        "Empt_State",
                        f64::from(if filled { RUNNING } else { IDLE }),
                    );
                }
            }
        }
        if let Some(plant) = &mut plant {
            plant.tick(&p, dt, clock);
        }
    }
}
