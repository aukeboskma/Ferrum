//! CIP circuits (`TP_CIP`): a request goes into the queue of the CIP station, the station
//! takes one circuit at a time, runs through its activities, and the circuit then drains.
//!
//! The steps of the circuit and the queue are those of the PLC block. The activities and all
//! times are not: every program runs the same list here.

use super::{active, command, state, take_command, Attrs, Machine, Memory, Timer, SELECT};
use skipper_s7::S7Address;
use std::collections::BTreeMap;

/// Activity and temperature setpoint.
const ACTIVITIES: [(f64, f64); 5] = [
    (100.0, 45.0),
    (102.0, 75.0),
    (101.0, 45.0),
    (103.0, 65.0),
    (106.0, 20.0),
];
/// Seconds per activity.
const ACTIVITY: f64 = 15.0;
/// Steps of the station within an activity: fill, front mix zone, circulate, rear mix zone.
const STATION_STEPS: [(f64, f64); 4] = [(0.0, 7.0), (2.0, 8.0), (4.0, 10.0), (13.0, 12.0)];
/// Draining takes three steps.
const DRAIN: [f64; 3] = [60.0, 61.0, 62.0];
const DRAIN_STEP: f64 = 5.0;
const CLEANING: f64 = 30.0;
const COMPLETE: f64 = 80.0;
/// Programs 1 to 8, for a simulated PLC that offers none.
const PROGRAMS: f64 = 255.0;

pub(super) struct Circuit {
    a: Attrs,
    command: String,
    /// What the station reports; the same address for all its circuits.
    station: Option<S7Address>,
    machine: Machine,
    selecting: Timer,
    ticket: Option<u64>,
    /// Seconds in the running step or activity series.
    t: f64,
}

impl Circuit {
    pub(super) fn is_one(a: &Attrs) -> bool {
        a.has("Queued") && a.has("Selected") && a.has("Program") && a.has("State")
    }

    pub(super) fn new(a: Attrs, command: &str, m: &Memory) -> Circuit {
        if a.int(m, "Programs") == 0 {
            a.set(m, "Programs", PROGRAMS);
        }
        Circuit {
            command: command.to_string(),
            station: a.0.get("Activity").cloned(),
            machine: Machine::default(),
            selecting: Timer::default(),
            ticket: None,
            t: 0.0,
            a,
        }
    }

    /// `turn`: no other circuit has the station, and none was requested earlier.
    fn step(&mut self, m: &Memory, dt: f64, turn: bool, tickets: &mut u64) {
        let a = &self.a;
        let mut id = take_command(a, m, &self.command);
        let now = a.int(m, "State");
        let (il, rf) = (a.bit(m, "IL"), a.bit(m, "RF"));
        let (mut queued, mut selected) = (a.bit(m, "Queued"), a.bit(m, "Selected"));
        if !active(now) {
            if id == command::START || id == command::ACQUIRE {
                // Starting is requesting; once more gives the request back.
                let free = !(queued || selected) && a.int(m, "Program") != 0;
                (queued, selected) = (free && !il && !rf && now == state::IDLE, false);
                id = 0;
            }
            if il {
                (queued, selected) = (false, false);
            }
            if self.selecting.after(queued && turn, dt, SELECT) {
                (queued, selected) = (false, true);
                id = command::START;
            }
        }
        let mut new = self.machine.next(now, id, il, rf, dt);
        if new == state::RUNNING {
            if now == state::RUNNING || now == state::HELD {
                self.t += dt;
            } else {
                self.t = 0.0;
                a.set(m, "StepNo", CLEANING);
                a.set(m, "ProgramActive", a.num(m, "Program"));
                a.set(m, "ProgramLast", a.num(m, "Program"));
                a.set(m, "ProgramClean", 0.0);
            }
            if sequence(a, m, &mut self.t, &mut selected) {
                new = state::COMPLETE;
                a.set(m, "ProgramClean", a.num(m, "Program"));
            }
        }
        if active(now) && !active(new) {
            (queued, selected) = (false, false);
            a.set(m, "Program", 0.0);
            a.set(m, "ProgramActive", 0.0);
            a.set(m, "RemTime", 0.0);
        }
        if new == state::IDLE && now != new {
            a.set(m, "StepNo", 0.0);
        }
        if new != now {
            a.set(m, "State", f64::from(new));
        }
        a.set_bit(m, "Queued", queued);
        a.set_bit(m, "Selected", selected);
        self.machines(m, new == state::IDLE && now != new, new == state::IDLE);
        if !(queued || selected || active(new)) {
            self.ticket = None;
        } else if self.ticket.is_none() {
            *tickets += 1;
            self.ticket = Some(*tickets);
        }
    }

    /// Machines to clean along: possible while idle, and forgotten afterwards.
    fn machines(&self, m: &Memory, reset: bool, idle: bool) {
        for n in 1.. {
            let name = format!("With{n}");
            if !self.a.has(&name) {
                break;
            }
            self.a.set_bit(m, &format!("{name}_En"), idle);
            if reset {
                self.a.set_bit(m, &name, false);
            }
        }
    }

    fn has_station(&self, m: &Memory) -> bool {
        self.a.bit(m, "Selected")
    }
}

/// Cleaning by the station, then draining. True at the end.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn sequence(a: &Attrs, m: &Memory, time: &mut f64, selected: &mut bool) -> bool {
    if a.num(m, "StepNo") <= CLEANING {
        let n = (*time / ACTIVITY) as usize;
        if let Some((activity, temperature)) = ACTIVITIES.get(n) {
            let t = *time - n as f64 * ACTIVITY;
            a.set(m, "StationState", f64::from(state::RUNNING));
            a.set(m, "Activity", *activity);
            a.set(m, "TempSP", *temperature);
            a.set(m, "Elapsed", t);
            let step = STATION_STEPS
                .iter()
                .rfind(|s| s.0 <= t)
                .map_or(0.0, |s| s.1);
            a.set(m, "StationStep", step);
            return false;
        }
        // Clean: the station is free for the next circuit.
        for x in ["Activity", "TempSP", "Elapsed", "StationStep"] {
            a.set(m, x, 0.0);
        }
        a.set(m, "StationState", f64::from(state::IDLE));
        *selected = false;
        *time = 0.0;
    }
    let n = (*time / DRAIN_STEP) as usize;
    let step = DRAIN.get(n).copied();
    a.set(m, "StepNo", step.unwrap_or(COMPLETE));
    a.set(m, "RemTime", (n + 1) as f64 * DRAIN_STEP - *time);
    step.is_none()
}

/// Let `dt` seconds pass for all circuits.
#[allow(clippy::cast_precision_loss)]
pub(super) fn step(circuits: &mut [Circuit], m: &Memory, dt: f64, tickets: &mut u64) {
    // Per station: who has it, and who asked first.
    let key = |c: &Circuit| c.station.as_ref().map(ToString::to_string);
    let mut queue: BTreeMap<Option<String>, Vec<u64>> = BTreeMap::new();
    for c in circuits.iter() {
        let list = queue.entry(key(c)).or_default();
        match c.ticket {
            Some(_) if c.has_station(m) => list.push(0),
            Some(n) if c.a.bit(m, "Queued") => list.push(n),
            _ => {}
        }
    }
    for list in queue.values_mut() {
        list.sort_unstable();
    }
    for c in circuits.iter_mut() {
        let list = queue.get(&key(c)).map_or(&[][..], Vec::as_slice);
        let first = list.first().copied();
        let turn = first.is_none() || first == c.ticket;
        let had = c.has_station(m);
        c.step(m, dt, turn, tickets);
        if had && !c.has_station(m) {
            c.a.set(m, "StationState", f64::from(state::IDLE));
        }
        let place = match c.ticket {
            Some(n) if c.a.bit(m, "Queued") => 1 + list.iter().filter(|x| **x < n).count(),
            _ => 0,
        };
        c.a.set(m, "QueuePlace", place as f64);
    }
}
