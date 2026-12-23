//! How the devices of a simulated PLC react to commands: a valve that gets an open command
//! loses its closed feedback, travels, and reports open; a phase goes from idle to running.
//!
//! What a device is, follows from its attributes, so this works for every template that
//! derives from the ones `skipper step7` makes:
//!
//! | Device   | Attributes                         | Reaction                                 |
//! |----------|------------------------------------|------------------------------------------|
//! | valve    | `ManMode`, `ManMain1`              | manual/automatic, feedback after 1 s      |
//! | motor    | `ManMode`, `ManRun`                | the same, with run feedback               |
//! | phase    | a command with function `phase.command` | states of ISA-88 as in the PLC blocks |
//! | transfer | a command with function `xfer.command`  | queue, selection, then as a phase     |
//! | CIP      | a phase with `Queued` and `Program` | queue, station, draining: see [`cip`] |
//! | tank     | `Level`, `Fill_State`/`Empt_State` | level moves while a phase runs            |
//!
//! The command words, state words and the toggles are those of the PLC blocks. Times, steps
//! and amounts are not: this shows that a command arrives and what the operator then sees,
//! it does not replace a test with the PLC program. There are no interlocks between devices,
//! and no phase drives a valve.

mod cip;

use super::Memory;
use crate::api::TagInfo;
use skipper_core::{DataType, Value};
use skipper_s7::S7Address;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Travel time of a valve, and run-up time of a motor.
const TRAVEL: f64 = 1.0;
/// How long a finished phase shows its end state before it is idle again. The PLC does this
/// at once; an operator would never see it on the screen.
const SHOW_END: f64 = 2.0;
/// From finalize to complete.
const FINALIZE: f64 = 3.0;
/// From requested to selected.
const SELECT: f64 = 2.0;
/// Tank level per second while filling or emptying, in %.
const LEVEL_RATE: f64 = 0.2;
/// Volume of every simulated tank at 100 %.
const TANK_VOLUME: f64 = 50_000.0;
/// Amount per second of a running transfer.
const FLOW: f64 = 5.0;

/// State words of a phase (`_STD_PLI_Stat` read as INT).
mod state {
    pub const IDLE: i32 = 512;
    pub const RUNNING: i32 = 1152;
    pub const COMPLETE: i32 = 2048;
    pub const HELD: i32 = 4224;
    pub const ABORTED: i32 = 8192;
    pub const STOPPED: i32 = 16384;
}

/// Command ids: the high word of the command DINT.
mod command {
    pub const START: i32 = 1;
    pub const RESET: i32 = 2;
    pub const HOLD: i32 = 4;
    pub const RESTART: i32 = 8;
    pub const ABORT: i32 = 16;
    pub const FINALIZE: i32 = 32;
    pub const STOP: i32 = 64;
    pub const ACQUIRE: i32 = 16384;
}

/// The attributes of one object with their addresses. One that the object does not have
/// (or that is not connected) reads as false/0 and is not written.
#[derive(Default)]
struct Attrs(HashMap<String, S7Address>);

impl Attrs {
    fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    fn num(&self, m: &Memory, name: &str) -> f64 {
        self.0
            .get(name)
            .and_then(|a| m.value(a))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    }

    #[allow(clippy::cast_possible_truncation)]
    fn int(&self, m: &Memory, name: &str) -> i32 {
        self.num(m, name) as i32
    }

    fn bit(&self, m: &Memory, name: &str) -> bool {
        self.0.get(name).and_then(|a| m.value(a)) == Some(Value::Bool(true))
    }

    fn set_bit(&self, m: &Memory, name: &str, on: bool) {
        if let Some(a) = self.0.get(name) {
            m.set(a, &Value::Bool(on));
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn set(&self, m: &Memory, name: &str, v: f64) {
        if let Some(a) = self.0.get(name) {
            let v = match a.data_type {
                DataType::Real => Value::Real(v as f32),
                DataType::Int => Value::Int(v as i16),
                _ => Value::DInt(v as i32),
            };
            m.set(a, &v);
        }
    }

    /// Take a pulse command: true once, and the bit is reset as the PLC block does.
    fn take(&self, m: &Memory, name: &str) -> bool {
        let on = self.bit(m, name);
        if on {
            self.set_bit(m, name, false);
        }
        on
    }

    fn toggle(&self, m: &Memory, command: &str, status: &str) {
        if self.take(m, command) {
            self.set_bit(m, status, !self.bit(m, status));
        }
    }

    /// Mode and fault commands that valves and motors share.
    fn module(&self, m: &Memory, faults: &[&str]) {
        self.toggle(m, "ManMode", "Hand");
        self.toggle(m, "SimMode", "Simulatie");
        self.toggle(m, "AlarmSupressMode", "Onderdrukt");
        if self.take(m, "AlarmReset") {
            for f in ["Storing", "HW_Fault", "UnAck_Fault", "Ack_Fault"]
                .iter()
                .chain(faults)
            {
                self.set_bit(m, f, false);
            }
        }
    }
}

/// Counts the time that something has been going on.
#[derive(Default)]
struct Timer(f64);

impl Timer {
    /// True once `on` has held for `limit` seconds.
    fn after(&mut self, on: bool, dt: f64, limit: f64) -> bool {
        self.0 = if on { self.0 + dt } else { 0.0 };
        on && self.0 >= limit
    }
}

/// Feedback bits that follow a command after the travel time; false on the way.
struct Travel {
    target: Vec<bool>,
    time: f64,
}

impl Travel {
    /// Start in the position that belongs to `target`.
    fn there(target: Vec<bool>) -> Travel {
        Travel {
            target,
            time: TRAVEL,
        }
    }

    fn step(&mut self, a: &Attrs, m: &Memory, dt: f64, bits: &[(&str, bool)]) {
        let target: Vec<bool> = bits.iter().map(|b| b.1).collect();
        if target == self.target {
            self.time += dt;
        } else {
            self.target = target;
            self.time = 0.0;
        }
        for (name, on) in bits {
            a.set_bit(m, name, *on && self.time >= TRAVEL);
        }
    }
}

struct Valve {
    a: Attrs,
    main: Travel,
    seats: Travel,
}

impl Valve {
    fn step(&mut self, m: &Memory, dt: f64) {
        let a = &self.a;
        a.module(m, &["Main_Fault", "UppSeat_Fault", "LowSeat_Fault"]);
        let hand = a.bit(m, "Hand");
        let open = a.bit(m, if hand { "ManMain1" } else { "Main1Auto" });
        // The seats only lift while the main valve is closed.
        let upper = hand && !open && a.bit(m, "ManMain2UppSeat");
        let lower = hand && !open && a.bit(m, "ManLowSeat");
        if !hand {
            // Bumpless: manual starts from where automatic was.
            a.set_bit(m, "ManMain1", open);
        }
        a.set_bit(m, "ManMain2UppSeat", upper);
        a.set_bit(m, "ManLowSeat", lower);
        a.set_bit(m, "Open", open);
        a.set_bit(m, "UppSeat", upper);
        a.set_bit(m, "LowSeat", lower);
        self.main
            .step(a, m, dt, &[("IsOpen", open), ("IsDicht", !open)]);
        self.seats
            .step(a, m, dt, &[("UppSeat_FB", upper), ("LowSeat_FB", lower)]);
    }
}

struct Motor {
    a: Attrs,
    feedback: Travel,
}

impl Motor {
    fn step(&mut self, m: &Memory, dt: f64) {
        let a = &self.a;
        a.module(m, &["Fwd_Fault", "Rev_Fault"]);
        let hand = a.bit(m, "Hand");
        let run = a.bit(m, if hand { "ManRun" } else { "RunAuto" });
        let low = run && hand && a.bit(m, "ManLow");
        let reverse = run && hand && a.bit(m, "ManRev");
        if !hand {
            a.set_bit(m, "ManRun", run);
            a.set_bit(m, "ManLow", false);
            a.set_bit(m, "ManRev", false);
        }
        a.set_bit(m, "Draait", run);
        a.set_bit(m, "Low", low);
        a.set_bit(m, "Rev", reverse);
        self.feedback.step(
            a,
            m,
            dt,
            &[
                ("Fwd_FB", run && !reverse),
                ("Rev_FB", reverse),
                ("LowSpeed_FB", low),
                ("HighSpeed_FB", run && !low),
            ],
        );
    }
}

/// State machine of a phase; a transfer has the same one.
#[derive(Default)]
struct Machine {
    finalizing: bool,
    finalize: Timer,
    end: Timer,
}

impl Machine {
    /// The state after `dt` seconds, with command `id` (0 = none) just received.
    fn next(&mut self, now: i32, id: i32, interlock: bool, fault: bool, dt: f64) -> i32 {
        use {command as c, state as s};
        let mut new = match (now, id) {
            (s::IDLE, c::START) if !interlock && !fault => s::RUNNING,
            (s::RUNNING, c::HOLD) => s::HELD,
            (s::RUNNING, c::FINALIZE) => {
                self.finalizing = true;
                s::RUNNING
            }
            (s::HELD, c::RESTART) if !fault => s::RUNNING,
            (s::HELD, c::FINALIZE) if !fault => {
                self.finalizing = true;
                s::RUNNING
            }
            (s::RUNNING | s::HELD, c::ABORT) => s::ABORTED,
            (s::RUNNING | s::HELD, c::STOP) => s::STOPPED,
            (s::COMPLETE | s::ABORTED | s::STOPPED, c::RESET) => s::IDLE,
            (s::IDLE | s::RUNNING | s::HELD | s::COMPLETE | s::ABORTED | s::STOPPED, _) => now,
            // Memory that was never written.
            _ => s::IDLE,
        };
        if new == s::RUNNING && fault {
            new = s::HELD;
        }
        if self
            .finalize
            .after(new == s::RUNNING && self.finalizing, dt, FINALIZE)
        {
            new = s::COMPLETE;
        }
        let ended = matches!(new, s::COMPLETE | s::ABORTED | s::STOPPED);
        if ended || new == s::IDLE {
            self.finalizing = false;
        }
        if self.end.after(ended && new == now, dt, SHOW_END) {
            new = s::IDLE;
        }
        new
    }
}

fn active(state: i32) -> bool {
    matches!(state, state::RUNNING | state::HELD)
}

/// Read a command DINT and reset it, as `_STD_CMD_Phase` does in the same scan.
fn take_command(a: &Attrs, m: &Memory, name: &str) -> i32 {
    let v = a.int(m, name);
    if v != 0 {
        a.set(m, name, 0.0);
    }
    v >> 16
}

struct Phase {
    /// Attribute names: command, state, step, interlock, running fault.
    names: [String; 5],
    machine: Machine,
}

/// A unit with its phases, and its level if it is a tank.
struct Unit {
    a: Attrs,
    phases: Vec<Phase>,
}

impl Unit {
    fn step(&mut self, m: &Memory, dt: f64) {
        let a = &self.a;
        let (mut running, mut held) = (false, false);
        for p in &mut self.phases {
            let [c, st, step, il, rf] = &p.names;
            let id = take_command(a, m, c);
            let now = a.int(m, st);
            let new = p.machine.next(now, id, a.bit(m, il), a.bit(m, rf), dt);
            if new != now {
                a.set(m, st, f64::from(new));
                a.set(m, step, if active(new) { 1.0 } else { 0.0 });
            }
            running |= new == state::RUNNING;
            held |= new == state::HELD;
        }
        a.set_bit(m, "AnyPhaseRunning", running);
        a.set_bit(m, "AnyPhaseHeld", held);
        if self.is_tank() {
            self.level(m, dt);
        }
    }

    fn is_tank(&self) -> bool {
        self.a.has("Level") && (self.a.has("Fill_State") || self.a.has("Empt_State"))
    }

    fn level(&self, m: &Memory, dt: f64) {
        let a = &self.a;
        let mut level = a.num(m, "Level");
        for (st, rate, end) in [
            ("Fill_State", LEVEL_RATE, level >= 95.0),
            ("Empt_State", -LEVEL_RATE, level <= 1.0),
        ] {
            if a.int(m, st) == state::RUNNING {
                if end {
                    a.set(m, st, f64::from(state::COMPLETE));
                } else {
                    level += rate * dt;
                }
            }
        }
        self.set_level(m, level);
    }

    fn set_level(&self, m: &Memory, level: f64) {
        self.a.set(m, "Level", level);
        self.a.set(m, "Volume", level / 100.0 * TANK_VOLUME);
        self.a.set(m, "Weight", level / 100.0 * TANK_VOLUME);
    }
}

struct Transfer {
    a: Attrs,
    /// Command attribute and state attribute.
    command: String,
    state: String,
    /// `Prod_State` of the lines in its name `<from>_<to>_Xfer`.
    lines: Vec<S7Address>,
    machine: Machine,
    selecting: Timer,
    /// Place in the queue: lower was requested earlier.
    ticket: Option<u64>,
    /// The line ran during this transfer, so the transfer ends with it.
    follows: bool,
}

impl Transfer {
    fn step(&mut self, m: &Memory, dt: f64, tickets: &mut u64) {
        let a = &self.a;
        let mut id = take_command(a, m, &self.command);
        let now = a.int(m, &self.state);
        let (il, rf) = (a.bit(m, "Interlock"), a.bit(m, "RF"));
        let mut queued = a.bit(m, "Gevraagd");
        let mut selected = a.bit(m, "Geselecteerd");
        if !active(now) {
            if id == command::ACQUIRE {
                (queued, selected) = (!(queued || selected) && !il && !rf, false);
            }
            if il {
                (queued, selected) = (false, false);
            }
            if self.selecting.after(queued, dt, SELECT) {
                (queued, selected) = (false, true);
            }
        }
        let line = self
            .lines
            .iter()
            .any(|l| m.value(l).and_then(|v| v.as_f64()) == Some(f64::from(state::RUNNING)));
        if id == command::START && !selected {
            id = 0;
        } else if id == 0 && now == state::IDLE && selected && line {
            id = command::START;
        }
        let mut new = self.machine.next(now, id, il, rf, dt);
        if active(new) && !active(now) {
            a.set(m, "Hoeveelheid", 0.0);
            self.follows = false;
        }
        self.follows |= line && active(new);
        if new == state::RUNNING {
            a.set(m, "Hoeveelheid", a.num(m, "Hoeveelheid") + FLOW * dt);
            if self.follows && !line {
                new = state::COMPLETE;
            }
        }
        if active(now) && !active(new) {
            // The transfer is given back; the next one has to be requested again.
            (queued, selected) = (false, false);
        }
        if new != now {
            a.set(m, &self.state, f64::from(new));
            a.set(m, "Acquired", if active(new) { 1.0 } else { 0.0 });
        }
        a.set_bit(m, "Gevraagd", queued);
        a.set_bit(m, "Geselecteerd", selected);
        if !(queued || selected || active(new)) {
            self.ticket = None;
        } else if self.ticket.is_none() {
            *tickets += 1;
            self.ticket = Some(*tickets);
        }
    }
}

/// Everything in one simulated PLC that reacts.
#[derive(Default)]
pub(super) struct Behaviour {
    valves: Vec<Valve>,
    motors: Vec<Motor>,
    units: Vec<Unit>,
    transfers: Vec<Transfer>,
    circuits: Vec<cip::Circuit>,
    tickets: u64,
}

impl Behaviour {
    /// Find the devices among the tags. Also returns the tags that must not move by
    /// themselves, because their device moves them.
    pub fn new(tags: &[(&TagInfo, &S7Address)], m: &Memory) -> (Behaviour, HashSet<String>) {
        let mut objects: BTreeMap<&str, Attrs> = BTreeMap::new();
        // Object -> (command attribute, state attribute, function).
        let mut commands: BTreeMap<&str, Vec<(&str, &str, &str)>> = BTreeMap::new();
        for (t, address) in tags {
            let Some((object, attr)) = t.name.rsplit_once('.') else {
                continue;
            };
            let attrs = objects.entry(object).or_default();
            attrs.0.insert(attr.to_string(), (*address).clone());
            if let Some((o, status)) = t
                .operate
                .as_ref()
                .and_then(|o| Some((o, o.status.as_deref()?)))
            {
                commands
                    .entry(object)
                    .or_default()
                    .push((attr, status, &o.function));
            }
        }
        let lines: HashMap<String, S7Address> = objects
            .iter()
            .filter_map(|(n, a)| Some((n.to_string(), a.0.get("Prod_State")?.clone())))
            .collect();
        let mut b = Behaviour::default();
        let mut own = HashSet::new();
        // A phase can also have an object of its own (`<unit>_<phase>`) on the same addresses.
        // The unit sorts first and moves it; the state may not be worked out twice.
        let mut handled: Vec<S7Address> = Vec::new();
        for (name, a) in objects {
            let of = |function: &str| -> Vec<(&str, &str)> {
                commands
                    .get(name)
                    .into_iter()
                    .flatten()
                    .filter(|c| c.2 == function && a.has(c.1))
                    .map(|c| (c.0, c.1))
                    .collect()
            };
            if a.has("ManMode") && a.has("ManMain1") {
                let open = a.bit(m, "IsOpen");
                b.valves.push(Valve {
                    main: Travel::there(vec![open, !open]),
                    seats: Travel::there(vec![false, false]),
                    a,
                });
                continue;
            }
            if a.has("ManMode") && a.has("ManRun") {
                b.motors.push(Motor {
                    feedback: Travel::there(vec![false; 4]),
                    a,
                });
                continue;
            }
            if let Some((c, st)) = of("xfer.command").first() {
                own.extend(["Hoeveelheid", "Doel"].map(|x| format!("{name}.{x}")));
                b.transfers.push(Transfer {
                    command: c.to_string(),
                    state: st.to_string(),
                    lines: name
                        .split('_')
                        .filter_map(|p| lines.get(p).cloned())
                        .collect(),
                    machine: Machine::default(),
                    selecting: Timer::default(),
                    ticket: None,
                    follows: false,
                    a,
                });
                continue;
            }
            if let (true, Some((c, _))) = (cip::Circuit::is_one(&a), of("phase.command").first()) {
                own.insert(format!("{name}.TempSP"));
                b.circuits.push(cip::Circuit::new(a, c, m));
                continue;
            }
            let phases: Vec<Phase> = of("phase.command")
                .into_iter()
                .filter(|(c, _)| match a.0.get(*c) {
                    Some(at) if !handled.contains(at) => {
                        handled.push(at.clone());
                        true
                    }
                    _ => false,
                })
                .map(|(c, st)| {
                    // `Fill_State` with `Fill_StepNo`, or `State` with `StepNo`.
                    let p = st.strip_suffix("State").unwrap_or(st);
                    Phase {
                        names: [
                            c.to_string(),
                            st.to_string(),
                            format!("{p}StepNo"),
                            format!("{p}IL"),
                            format!("{p}RF"),
                        ],
                        machine: Machine::default(),
                    }
                })
                .collect();
            if phases.is_empty() {
                continue;
            }
            let u = Unit { a, phases };
            if u.is_tank() {
                own.extend(["Level", "Volume", "Weight"].map(|x| format!("{name}.{x}")));
                if u.a.num(m, "Level") == 0.0 {
                    // Tanks that differ, but the same after every restart.
                    #[allow(clippy::cast_precision_loss)]
                    u.set_level(m, 20.0 + (super::seed(name) % 50) as f64);
                }
            }
            b.units.push(u);
        }
        (b, own)
    }

    /// Let `dt` seconds pass.
    #[allow(clippy::cast_precision_loss)]
    pub fn step(&mut self, m: &Memory, dt: f64) {
        for v in &mut self.valves {
            v.step(m, dt);
        }
        for x in &mut self.motors {
            x.step(m, dt);
        }
        for u in &mut self.units {
            u.step(m, dt);
        }
        for t in &mut self.transfers {
            t.step(m, dt, &mut self.tickets);
        }
        cip::step(&mut self.circuits, m, dt, &mut self.tickets);
        for t in &self.transfers {
            // Place in the queue of the same line.
            let place = t.ticket.map_or(0, |n| {
                1 + self
                    .transfers
                    .iter()
                    .filter(|o| o.ticket.is_some_and(|x| x < n))
                    .filter(|o| o.lines.iter().any(|l| t.lines.contains(l)))
                    .count()
            });
            t.a.set(m, "Volgorde", place as f64);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_model::{Confirm, Operate};

    /// Tags as (name, address, function and status of the command).
    type Def = (
        &'static str,
        &'static str,
        Option<(&'static str, &'static str)>,
    );

    struct Bench {
        b: Behaviour,
        m: Memory,
        a: HashMap<String, S7Address>,
        own: HashSet<String>,
    }

    impl Bench {
        fn new(defs: &[Def]) -> Bench {
            let list: Vec<(TagInfo, S7Address)> = defs
                .iter()
                .map(|(name, address, command)| {
                    let (_, info) = super::super::tests::tag(name, address, command.is_some());
                    let info = TagInfo {
                        operate: command.map(|(f, s)| Operate::new(f, Confirm::None).status(s)),
                        ..info
                    };
                    let a = address.parse().unwrap_or_else(|e| panic!("{e}"));
                    (info, a)
                })
                .collect();
            let refs: Vec<_> = list.iter().map(|(t, a)| (t, a)).collect();
            let m = Memory::default();
            let (b, own) = Behaviour::new(&refs, &m);
            let a = list.iter().map(|(t, a)| (t.name.clone(), a.clone()));
            Bench {
                a: a.collect(),
                b,
                m,
                own,
            }
        }

        fn write(&self, tag: &str, v: Value) {
            self.m.set(&self.a[tag], &v);
        }

        fn command(&self, tag: &str, id: i32) {
            // With an operator number in the low word, as from the panels.
            self.write(tag, Value::DInt((id << 16) | 7));
        }

        fn wait(&mut self, secs: f64) {
            for _ in 0..(secs / 0.2).round() as usize {
                self.b.step(&self.m, 0.2);
            }
        }

        fn num(&self, tag: &str) -> f64 {
            self.m
                .value(&self.a[tag])
                .and_then(|v| v.as_f64())
                .unwrap_or(f64::NAN)
        }

        fn on(&self, tag: &str) -> bool {
            self.m.value(&self.a[tag]) == Some(Value::Bool(true))
        }
    }

    #[test]
    fn valve_opens_in_manual_and_reports_it() {
        let mut p = Bench::new(&[
            ("V.Hand", "DB1.DBX0.0", None),
            ("V.Open", "DB1.DBX0.1", None),
            ("V.IsOpen", "DB1.DBX0.2", None),
            ("V.IsDicht", "DB1.DBX0.3", None),
            ("V.UppSeat_FB", "DB1.DBX0.4", None),
            ("V.ManMode", "DB2.DBX1.2", Some(("mode.manual", "Hand"))),
            ("V.ManMain1", "DB2.DBX1.3", Some(("valve.operate", "Open"))),
            (
                "V.ManMain2UppSeat",
                "DB2.DBX1.4",
                Some(("valve.operate", "UppSeat")),
            ),
        ]);
        p.wait(0.2);
        assert!(p.on("V.IsDicht") && !p.on("V.IsOpen"), "starts closed");
        // In automatic mode the manual command does nothing.
        p.write("V.ManMain1", Value::Bool(true));
        p.wait(2.0);
        assert!(p.on("V.IsDicht") && !p.on("V.ManMain1"));
        // Manual is a toggle that the PLC resets.
        p.write("V.ManMode", Value::Bool(true));
        p.wait(0.2);
        assert!(p.on("V.Hand") && !p.on("V.ManMode"));
        p.write("V.ManMain1", Value::Bool(true));
        p.wait(0.4);
        assert!(p.on("V.Open") && !p.on("V.IsOpen") && !p.on("V.IsDicht"));
        p.wait(1.2);
        assert!(p.on("V.IsOpen") && !p.on("V.IsDicht"));
        // No seat lift while open.
        p.write("V.ManMain2UppSeat", Value::Bool(true));
        p.wait(2.0);
        assert!(!p.on("V.UppSeat_FB"));
        // Back to automatic: closes again.
        p.write("V.ManMode", Value::Bool(true));
        p.wait(2.0);
        assert!(!p.on("V.Hand") && p.on("V.IsDicht"));
    }

    #[test]
    fn motor_runs_with_feedback() {
        let mut p = Bench::new(&[
            ("M.Hand", "DB1.DBX0.0", None),
            ("M.Draait", "DB1.DBX0.1", None),
            ("M.Fwd_FB", "DB1.DBX0.2", None),
            ("M.Rev_FB", "DB1.DBX0.3", None),
            ("M.ManMode", "DB2.DBX1.2", Some(("mode.manual", "Hand"))),
            ("M.ManRun", "DB2.DBX1.3", Some(("motor.operate", "Draait"))),
            ("M.ManRev", "DB2.DBX1.5", Some(("motor.operate", "Rev"))),
        ]);
        p.write("M.ManMode", Value::Bool(true));
        p.wait(0.2);
        p.write("M.ManRun", Value::Bool(true));
        p.wait(0.4);
        assert!(p.on("M.Draait") && !p.on("M.Fwd_FB"));
        p.wait(1.2);
        assert!(p.on("M.Fwd_FB"));
        p.write("M.ManRev", Value::Bool(true));
        p.wait(2.0);
        assert!(p.on("M.Rev_FB") && !p.on("M.Fwd_FB"));
        p.write("M.ManRun", Value::Bool(false));
        p.wait(0.2);
        assert!(!p.on("M.Draait") && !p.on("M.Rev_FB"));
    }

    const TANK: &[Def] = &[
        ("TA100100.Level", "DB1.DBD0:REAL", None),
        (
            "TA100100.Fill_C",
            "DB1.DBD4:DINT",
            Some(("phase.command", "Fill_State")),
        ),
        ("TA100100.Fill_State", "DB1.DBW8:INT", None),
        ("TA100100.Fill_StepNo", "DB1.DBW10:INT", None),
        ("TA100100.Fill_RF", "DB1.DBX12.0", None),
        ("TA100100.Fill_IL", "DB1.DBX12.1", None),
    ];

    #[test]
    fn phase_objects_move_too() {
        let mut p = Bench::new(&[
            (
                "WW100100.Prod_C",
                "DB1.DBD0:DINT",
                Some(("phase.command", "Prod_State")),
            ),
            ("WW100100.Prod_State", "DB1.DBW4:INT", None),
            // The same phase as an object, and one that only has an object.
            (
                "WW100100_Prod.C",
                "DB1.DBD0:DINT",
                Some(("phase.command", "State")),
            ),
            ("WW100100_Prod.State", "DB1.DBW4:INT", None),
            (
                "WW100100_Ster.C",
                "DB1.DBD8:DINT",
                Some(("phase.command", "State")),
            ),
            ("WW100100_Ster.State", "DB1.DBW12:INT", None),
            ("WW100100_Ster.StepNo", "DB1.DBW14:INT", None),
            ("WW100100_Ster.IL", "DB1.DBX16.0", None),
        ]);
        assert_eq!(p.b.units.iter().map(|u| u.phases.len()).sum::<usize>(), 2);
        p.wait(0.2);
        p.command("WW100100_Prod.C", command::START);
        p.command("WW100100_Ster.C", command::START);
        p.wait(0.2);
        assert_eq!(p.num("WW100100.Prod_State") as i32, state::RUNNING);
        assert_eq!(p.num("WW100100_Ster.State") as i32, state::RUNNING);
        assert_eq!(p.num("WW100100_Ster.StepNo"), 1.0);
    }

    /// Two circuits of one station, which reports in the first bytes of the DB.
    const CIRCUITS: &[Def] = &[
        (
            "A_CIP.C",
            "DB1.DBD20:DINT",
            Some(("phase.command", "State")),
        ),
        ("A_CIP.State", "DB1.DBW24:INT", None),
        ("A_CIP.Queued", "DB1.DBX26.1", None),
        ("A_CIP.Selected", "DB1.DBX26.2", None),
        ("A_CIP.IL", "DB1.DBX26.3", None),
        ("A_CIP.StepNo", "DB1.DBW28:INT", None),
        ("A_CIP.Program", "DB1.DBW30:INT", None),
        ("A_CIP.Programs", "DB1.DBW32:INT", None),
        ("A_CIP.QueuePlace", "DB1.DBW34:INT", None),
        ("A_CIP.ProgramClean", "DB1.DBW36:INT", None),
        ("A_CIP.With1", "DB1.DBX38.0", None),
        ("A_CIP.With1_En", "DB1.DBX38.1", None),
        ("A_CIP.Activity", "DB1.DBW2:INT", None),
        (
            "B_CIP.C",
            "DB1.DBD40:DINT",
            Some(("phase.command", "State")),
        ),
        ("B_CIP.State", "DB1.DBW44:INT", None),
        ("B_CIP.Queued", "DB1.DBX46.1", None),
        ("B_CIP.Selected", "DB1.DBX46.2", None),
        ("B_CIP.Program", "DB1.DBW50:INT", None),
        ("B_CIP.QueuePlace", "DB1.DBW54:INT", None),
        ("B_CIP.Activity", "DB1.DBW2:INT", None),
    ];

    #[test]
    fn a_cip_station_cleans_one_circuit_at_a_time() {
        let mut p = Bench::new(CIRCUITS);
        p.wait(0.2);
        assert!(p.num("A_CIP.Programs") > 0.0 && p.on("A_CIP.With1_En"));
        // Not without a program.
        p.command("A_CIP.C", command::START);
        p.wait(0.2);
        assert!(!p.on("A_CIP.Queued"));
        p.write("A_CIP.Program", Value::Int(3));
        p.write("A_CIP.With1", Value::Bool(true));
        p.write("B_CIP.Program", Value::Int(4));
        p.command("A_CIP.C", command::START);
        p.wait(0.2);
        p.command("B_CIP.C", command::START);
        p.wait(0.2);
        assert!(p.on("A_CIP.Queued") && p.on("B_CIP.Queued"));
        p.wait(5.0);
        assert!(p.on("A_CIP.Selected") && p.on("B_CIP.Queued"));
        assert_eq!(p.num("A_CIP.State") as i32, state::RUNNING);
        assert_eq!(p.num("B_CIP.State") as i32, state::IDLE);
        assert_eq!(p.num("B_CIP.QueuePlace"), 2.0);
        assert_eq!(p.num("A_CIP.StepNo"), 30.0);
        assert_eq!(p.num("A_CIP.Activity"), 100.0);
        // Draining is done by the circuit itself, so the other one gets the station.
        p.wait(80.0);
        assert!(!p.on("A_CIP.Selected") && p.on("B_CIP.Selected"));
        p.wait(20.0);
        assert_eq!(p.num("A_CIP.State") as i32, state::IDLE);
        assert_eq!(p.num("A_CIP.Program"), 0.0);
        assert_eq!(p.num("A_CIP.ProgramClean"), 3.0);
        assert!(!p.on("A_CIP.With1"));
        // Aborting gives the station back.
        p.command("B_CIP.C", command::ABORT);
        p.wait(0.4);
        assert_eq!(p.num("B_CIP.State") as i32, state::ABORTED);
        assert!(!p.on("B_CIP.Selected"));
    }

    #[test]
    fn a_cip_request_can_be_taken_back() {
        let mut p = Bench::new(CIRCUITS);
        p.wait(0.2);
        p.write("A_CIP.Program", Value::Int(1));
        p.command("A_CIP.C", command::START);
        p.wait(0.4);
        assert!(p.on("A_CIP.Queued"));
        p.command("A_CIP.C", command::ACQUIRE);
        p.wait(5.0);
        assert!(!p.on("A_CIP.Queued") && !p.on("A_CIP.Selected"));
        assert_eq!(p.num("A_CIP.State") as i32, state::IDLE);
        p.write("A_CIP.IL", Value::Bool(true));
        p.command("A_CIP.C", command::START);
        p.wait(0.4);
        assert!(!p.on("A_CIP.Queued"), "interlocked");
    }

    #[test]
    fn phase_follows_the_state_model() {
        let mut p = Bench::new(TANK);
        let state = |p: &Bench| p.num("TA100100.Fill_State") as i32;
        p.wait(0.2);
        assert_eq!(state(&p), state::IDLE);
        // Not from idle, and not with an interlock.
        p.command("TA100100.Fill_C", command::HOLD);
        p.wait(0.2);
        assert_eq!(state(&p), state::IDLE);
        p.write("TA100100.Fill_IL", Value::Bool(true));
        p.command("TA100100.Fill_C", command::START);
        p.wait(0.2);
        assert_eq!(state(&p), state::IDLE);
        assert_eq!(p.num("TA100100.Fill_C"), 0.0, "the command is reset");
        p.write("TA100100.Fill_IL", Value::Bool(false));

        let level = p.num("TA100100.Level");
        assert!(p.own.contains("TA100100.Level"));
        p.command("TA100100.Fill_C", command::START);
        p.wait(5.0);
        assert_eq!(state(&p), state::RUNNING);
        assert_eq!(p.num("TA100100.Fill_StepNo"), 1.0);
        assert!(p.num("TA100100.Level") > level + 0.5);
        // A running fault holds the phase, and it does not restart while that lasts.
        p.write("TA100100.Fill_RF", Value::Bool(true));
        p.wait(0.2);
        assert_eq!(state(&p), state::HELD);
        p.command("TA100100.Fill_C", command::RESTART);
        p.wait(0.2);
        assert_eq!(state(&p), state::HELD);
        p.write("TA100100.Fill_RF", Value::Bool(false));
        p.command("TA100100.Fill_C", command::RESTART);
        p.wait(0.2);
        assert_eq!(state(&p), state::RUNNING);
        p.command("TA100100.Fill_C", command::FINALIZE);
        p.wait(FINALIZE + 0.4);
        assert_eq!(state(&p), state::COMPLETE);
        p.wait(SHOW_END + 0.4);
        assert_eq!(state(&p), state::IDLE);
        for (id, end) in [
            (command::STOP, state::STOPPED),
            (command::ABORT, state::ABORTED),
        ] {
            p.command("TA100100.Fill_C", command::START);
            p.wait(0.4);
            p.command("TA100100.Fill_C", id);
            p.wait(0.2);
            assert_eq!(state(&p), end);
            p.wait(SHOW_END + 0.4);
            assert_eq!(state(&p), state::IDLE);
        }
    }

    #[test]
    fn transfer_is_requested_selected_and_follows_the_line() {
        const X: &str = "TA100100_PL100100_Xfer";
        let mut p = Bench::new(&[
            (
                "PL100100.Prod_C",
                "DB3.DBD0:DINT",
                Some(("phase.command", "Prod_State")),
            ),
            ("PL100100.Prod_State", "DB3.DBW4:INT", None),
            (
                "TA100100_PL100100_Xfer.Commando",
                "DB1.DBD0:DINT",
                Some(("xfer.command", "Status")),
            ),
            ("TA100100_PL100100_Xfer.Status", "DB1.DBW4:INT", None),
            ("TA100100_PL100100_Xfer.Actief", "DB1.DBX4.2", None),
            ("TA100100_PL100100_Xfer.Gevraagd", "DB1.DBX6.1", None),
            ("TA100100_PL100100_Xfer.Geselecteerd", "DB1.DBX6.2", None),
            ("TA100100_PL100100_Xfer.Volgorde", "DB1.DBW12:INT", None),
            ("TA100100_PL100100_Xfer.Hoeveelheid", "DB1.DBD20:REAL", None),
            ("TA100100_PL100100_Xfer.Acquired", "DB1.DBD32:DINT", None),
            (
                "TA100200_PL100100_Xfer.Commando",
                "DB2.DBD0:DINT",
                Some(("xfer.command", "Status")),
            ),
            ("TA100200_PL100100_Xfer.Status", "DB2.DBW4:INT", None),
            ("TA100200_PL100100_Xfer.Volgorde", "DB2.DBW12:INT", None),
        ]);
        let t = |a: &str| format!("{X}.{a}");
        p.wait(0.2);
        // Start without a request does nothing.
        p.command(&t("Commando"), command::START);
        p.wait(0.2);
        assert!(!p.on(&t("Actief")));
        // Request, release, request again.
        p.command(&t("Commando"), command::ACQUIRE);
        p.wait(0.2);
        assert!(p.on(&t("Gevraagd")));
        p.command(&t("Commando"), command::ACQUIRE);
        p.wait(0.2);
        assert!(!p.on(&t("Gevraagd")) && p.num(&t("Volgorde")) == 0.0);
        p.command(&t("Commando"), command::ACQUIRE);
        p.wait(SELECT + 0.4);
        assert!(p.on(&t("Geselecteerd")) && !p.on(&t("Gevraagd")));
        assert_eq!(p.num(&t("Volgorde")), 1.0);
        // The line starts, so the transfer starts.
        p.command("PL100100.Prod_C", command::START);
        p.wait(2.0);
        assert!(p.on(&t("Actief")) && p.num(&t("Hoeveelheid")) > 5.0);
        assert_eq!(p.num(&t("Acquired")), 1.0);
        // It cannot be released while it runs.
        p.command(&t("Commando"), command::ACQUIRE);
        p.wait(0.4);
        assert!(p.on(&t("Actief")) && p.on(&t("Geselecteerd")));
        p.command("PL100100.Prod_C", command::STOP);
        p.wait(0.4);
        assert_eq!(p.num(&t("Status")) as i32, state::COMPLETE);
        assert!(!p.on(&t("Geselecteerd")) && p.num(&t("Acquired")) == 0.0);
        p.wait(SHOW_END + 0.4);
        assert_eq!(p.num(&t("Status")) as i32, state::IDLE);
    }
}
