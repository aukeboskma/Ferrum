//! The demo plant of `deploy/examples/demo-plant`: valves, pumps and measurements that follow
//! the phases of the tanks and the pasteuriser, so that its P&ID displays tell one story.
//!
//! * A tank that fills opens its inlet, one that empties its outlet; the pumps run along. With
//!   the valve closed or the pump stopped (by hand, or a fault) the level stands still.
//! * The pasteuriser runs while its phase does. Below 71.5 °C the diversion valve sends the
//!   product back to the balance tank, with an alarm; the setpoint of `TIC150160` can be changed.
//! * Batches: see `batches.rs`.
//! * Every quarter of an hour one device fails for a minute and a half, or until its reset.
//! * Commands work as on the control modules of a real program: `ManMode`, `SimMode` and
//!   `AlarmSupressMode` toggle, `ManMain1` and `ManRun` count in manual mode.
//!
//! With two PLCs there are two of these programs, that do not see each other's commands.

use super::batches::Batches;
use super::{hash, Phase, Plc, COMPLETE, HELD, IDLE, RUNNING};
use skipper_model::Instance;
use std::collections::HashMap;

const LINE: &str = "WW150100";
const RAW: [&str; 3] = ["TA100100", "TA100200", "TA100300"];
const STORAGE: [&str; 3] = ["TA200100", "TA200200", "TA200300"];
/// Flow of one filling or emptying tank: 0.08 % of 30 m³ per second, in m³/h.
const FLOW: f64 = 86.4;
const DIVERT_BELOW: f64 = 71.5;

struct Device {
    valve: bool,
    /// Seconds until the end position is reached.
    travel: f64,
    fault: f64,
}

pub struct Plant {
    devices: HashMap<String, Device>,
    names: Vec<String>,
    batches: Batches,
    next_fault: f64,
}

/// `PV100101` and the like: device `n` of a tank.
fn part(letters: &str, tank: &str, n: u8) -> String {
    format!("{letters}{}{n:02}", &tank[2..6])
}

/// The plant if the import file has it.
pub fn start(p: &Plc, instances: &[Instance], phases: &mut Vec<Phase>) -> Option<Plant> {
    p.addr(LINE, "Prod_State")?;
    let state = |t: &str, fill: i16, empt: i16, level: f64| {
        p.set(t, "Fill_State", f64::from(fill));
        p.set(t, "Empt_State", f64::from(empt));
        p.set(t, "Level", level);
        p.set(t, "WorkID", 1.0); // the numbers come from `batches.rs`
    };
    state(RAW[0], RUNNING, IDLE, 35.0);
    state(RAW[1], IDLE, RUNNING, 75.0);
    state(RAW[2], IDLE, IDLE, 62.0);
    state(STORAGE[0], RUNNING, IDLE, 25.0);
    state(STORAGE[1], IDLE, RUNNING, 80.0);
    state(STORAGE[2], IDLE, IDLE, 48.0);
    phases.push(Phase {
        unit: LINE.into(),
        prefix: "Prod",
        t: 0.0,
        steps: Vec::new(),
    });
    p.set(LINE, "Prod_State", f64::from(RUNNING));
    for (tag, v) in [
        ("LT150110", 60.0),
        ("TT150150", 62.0),
        ("TT150160", 72.5),
        ("TT150170", 4.6),
    ] {
        p.set(tag, "PV", v);
    }
    p.set("TIC150160", "SP", 72.5);
    let mut devices = HashMap::new();
    let mut names = Vec::new();
    for i in instances {
        let valve = match i.template.as_str() {
            "Demo_Valve" => true,
            "Demo_Motor" => false,
            _ => continue,
        };
        if valve {
            p.flag(&i.name, "IsDicht", true);
        }
        names.push(i.name.clone());
        devices.insert(
            i.name.clone(),
            Device {
                valve,
                travel: -1.0,
                fault: -1.0,
            },
        );
    }
    Some(Plant {
        devices,
        names,
        batches: Batches::new(LINE, &[RAW, STORAGE].concat()),
        next_fault: 300.0,
    })
}

impl Device {
    /// Handle the commands; returns whether the valve is open or the motor runs.
    fn tick(&mut self, p: &Plc, n: &str, auto: bool, dt: f64) -> bool {
        let (out, manual) = if self.valve {
            ("Open", "ManMain1")
        } else {
            ("Draait", "ManRun")
        };
        let on = |a: &str| p.get(n, a) != 0.0;
        for (cmd, mode) in [
            ("ManMode", "Hand"),
            ("AlarmSupressMode", "Onderdrukt"),
            ("SimMode", "Simulatie"),
        ] {
            if on(cmd) {
                p.flag(n, mode, !on(mode));
                p.flag(n, cmd, false);
            }
        }
        if on("AlarmReset") {
            p.flag(n, "AlarmReset", false);
            self.fault = self.fault.min(0.0);
        }
        let cause = if self.valve {
            "Main_Fault"
        } else {
            "Fwd_Fault"
        };
        if self.fault >= 0.0 {
            let failed = self.fault > 0.0;
            for a in ["Storing", "UnAck_Fault", cause] {
                p.flag(n, a, failed);
            }
            self.fault = if failed {
                (self.fault - dt).max(0.0)
            } else {
                -1.0
            };
        }
        // In automatic the manual command follows, so switching to manual changes nothing.
        let wanted = if on("Hand") {
            on(manual)
        } else {
            p.flag(n, manual, auto);
            auto
        };
        let wanted = wanted && self.fault <= 0.0;
        if self.valve {
            if wanted != on(out) {
                p.flag(n, out, wanted);
                p.flag(n, "IsOpen", false);
                p.flag(n, "IsDicht", false);
                self.travel = 1.0;
            }
            if self.travel >= 0.0 {
                self.travel -= dt;
                if self.travel < 0.0 {
                    p.flag(n, "IsOpen", wanted);
                    p.flag(n, "IsDicht", !wanted);
                }
            }
            on("IsOpen")
        } else {
            p.flag(n, out, wanted);
            p.flag(n, "Fwd_FB", wanted);
            wanted
        }
    }
}

impl Plant {
    fn device(&mut self, p: &Plc, n: &str, auto: bool, dt: f64) -> bool {
        self.devices
            .get_mut(n)
            .is_some_and(|d| d.tick(p, n, auto, dt))
    }

    /// Valves, agitators and pump of a group of tanks; returns the tanks that really fill and
    /// empty. The caller already moved the level, so what does not flow is put back.
    fn tanks(&mut self, p: &Plc, tanks: [&str; 3], io: [bool; 2], dt: f64, t: f64) -> [f64; 2] {
        let mut flows = [0.0, 0.0];
        for (i, tank) in tanks.iter().enumerate() {
            for (k, phase) in ["Fill_State", "Empt_State"].iter().enumerate() {
                let runs = p.get(tank, phase) == f64::from(RUNNING);
                let valve = part("PV", tank, if k == 0 { 1 } else { 2 });
                let open = self.device(p, &valve, runs, dt);
                if runs && open && io[k] {
                    flows[k] += 1.0;
                } else if runs {
                    let sign = if k == 0 { -1.0 } else { 1.0 };
                    p.set(tank, "Level", p.get(tank, "Level") + sign * 0.08 * dt);
                }
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let turn = (t / 240.0) as usize + i;
            let stir = p.get(tank, "Level") > 15.0 && turn % 3 != 0;
            self.device(p, &part("RW", tank, 3), stir, dt);
        }
        flows
    }

    /// `t` is the time since start.
    pub fn tick(&mut self, p: &Plc, dt: f64, t: f64) {
        if t >= self.next_fault {
            self.next_fault += 900.0;
            #[allow(clippy::cast_possible_truncation)]
            let i = hash(&format!("fault{t}")) as usize % self.names.len();
            if let Some(d) = self.devices.get_mut(&self.names[i]) {
                d.fault = 90.0;
            }
        }
        let any = |tanks: [&str; 3], phase: &str| {
            tanks.iter().any(|x| p.get(x, phase) == f64::from(RUNNING))
        };
        let near = |tag: &str, to: f64, tau: f64| {
            let v = p.get(tag, "PV");
            let v = v + (to - v) * (dt / tau).min(1.0);
            p.set(tag, "PV", v);
            v
        };
        let ripple = |tag: &str, size: f64| ((t / 7.0) + (hash(tag) % 100) as f64).sin() * size;
        let flow = |tag: &str, tanks: f64| {
            let to = if tanks > 0.0 {
                tanks * FLOW + ripple(tag, 0.8)
            } else {
                0.0
            };
            near(tag, to, 2.0)
        };

        self.batches.tick(p, dt);

        // Intake.
        let runs = p.get(LINE, "Prod_State") == f64::from(RUNNING);
        // Between two batches it circulates, so that the next one does not start cold.
        let warmed = runs || p.get(LINE, "Prod_State") == f64::from(COMPLETE);
        let intake = self.device(p, "PU100010", any(RAW, "Fill_State"), dt);
        let feed = self.device(p, "PU100050", runs && any(RAW, "Empt_State"), dt);
        let [filling, feeding] = self.tanks(p, RAW, [intake, feed], dt, t);
        flow("FT100020", filling);
        near("TT100030", 5.2 + ripple("TT100030", 0.2), 5.0);

        // Pasteuriser.
        let pump = self.device(p, "PU150120", warmed, dt);
        let heat = self.device(p, "PU150200", warmed, dt);
        flow("FT150130", f64::from(u8::from(pump)));
        let sp = p.get("TIC150160", "SP");
        let hot = if pump && heat {
            sp + ripple("TT150160", 0.12)
        } else {
            30.0
        };
        let temp = near("TT150160", hot, if hot > 30.0 { 15.0 } else { 120.0 });
        let back = if pump { 0.86 * temp } else { 25.0 };
        near("TT150150", back, 30.0);
        near(
            "TT150170",
            if pump {
                4.6 + ripple("TT150170", 0.15)
            } else {
                12.0
            },
            40.0,
        );
        near(
            "PT150210",
            if pump {
                3.2 + ripple("PT150210", 0.05)
            } else {
                0.2
            },
            2.0,
        );
        let valve = if heat {
            (42.0 + (sp - temp) * 8.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let valve = near("CV150180", valve, 3.0);
        p.set("TIC150160", "PV", temp);
        p.set("TIC150160", "CV", valve);
        p.flag("TIC150160", "Actief", heat);
        let warm = runs && pump && temp >= DIVERT_BELOW;
        let forward = self.device(p, "PV150190", warm, dt);
        p.flag(LINE, "Diverted", runs && temp < DIVERT_BELOW);
        p.flag(LINE, "AnyPhaseRunning", runs);
        p.flag(
            LINE,
            "AnyPhaseHeld",
            p.get(LINE, "Prod_State") == f64::from(HELD),
        );
        // In balance with the feed; without product it runs down to the low level.
        let level = if feeding > 0.0 || !forward {
            60.0
        } else {
            22.0
        };
        near("LT150110", level + ripple("LT150110", 1.5), 60.0);
        if forward && pump {
            p.set(LINE, "Total", p.get(LINE, "Total") + FLOW * dt / 3600.0);
        }

        // Storage.
        let deliver = self.device(p, "PU200010", any(STORAGE, "Empt_State"), dt);
        let [_, out] = self.tanks(p, STORAGE, [forward, deliver], dt, t);
        flow("FT200020", out);
        near("TT200030", 4.8 + ripple("TT200030", 0.1), 5.0);
    }
}
