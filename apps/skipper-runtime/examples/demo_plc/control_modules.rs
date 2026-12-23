//! Simulated control modules (templates `TP_Klep`, `TP_Motor`, `TP_AI`, `TP_AO`, `TP_DI`,
//! `TP_DO`, `TP_PID`, `TP_FQ`) for the demo PLC.
//!
//! * Valves switch now and then; the end-position feedback follows after a second. A few
//!   valves are in manual mode, simulation or fault.
//! * Now and then a valve, motor or measurement fails for a minute or so, for the alarm list.
//! * Motors run or stand still; a few have a fault.
//! * Analog values and PID process values drift around a value per object; the PID output
//!   follows the difference with its setpoint.
//! * Digital signals change now and then; totalisers count up.

use super::{hash, Plc};
use skipper_model::Instance;

pub struct Cm {
    name: String,
    kind: Kind,
    /// Seconds to the next change.
    next: f64,
    /// Centre of the analog value.
    mid: f64,
    /// Feedback follows the command after this many seconds.
    travel: f64,
    /// A temporary fault is over after this many seconds.
    fault: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Valve,
    Motor,
    Analog,
    Digital,
    Pid,
    Totaliser,
}

/// The control modules among `instances`, with their start values.
pub fn start(p: &Plc, instances: &[Instance]) -> Vec<Cm> {
    let mut out = Vec::new();
    for i in instances {
        let kind = match i.template.as_str() {
            "TP_Klep" => Kind::Valve,
            "TP_Motor" => Kind::Motor,
            "TP_AI" | "TP_AO" => Kind::Analog,
            "TP_DI" | "TP_DO" => Kind::Digital,
            "TP_PID" => Kind::Pid,
            "TP_FQ" => Kind::Totaliser,
            _ => continue,
        };
        let n = &i.name;
        let h = hash(n);
        let mid = match &n.get(..2) {
            Some("TT" | "TE") => 4.0 + (h % 800) as f64 / 10.0,
            Some("PT") => (h % 60) as f64 / 10.0,
            Some("LT") => (h % 100) as f64,
            _ => (h % 1000) as f64 / 10.0,
        };
        let on = h % 3 == 0;
        match kind {
            Kind::Valve => {
                p.flag(n, "Open", on);
                p.flag(n, "IsOpen", on);
                p.flag(n, "IsDicht", !on);
                p.flag(n, "Main1Auto", on);
                p.flag(n, "Hand", h % 41 == 0);
                p.flag(n, "Simulatie", h % 97 == 0);
                p.flag(n, "Onderdrukt", h % 89 == 0);
                if h % 53 == 0 {
                    for a in ["Storing", "UnAck_Fault", "Main_Fault"] {
                        p.flag(n, a, true);
                    }
                }
            }
            Kind::Motor => {
                p.flag(n, "Draait", on);
                p.flag(n, "Fwd_FB", on);
                p.flag(n, "RunAuto", on);
                p.flag(n, "Hand", h % 17 == 0);
                if h % 19 == 0 {
                    for a in ["Storing", "UnAck_Fault", "Fwd_Fault"] {
                        p.flag(n, a, true);
                    }
                }
            }
            Kind::Analog => {
                p.set(n, "PV", mid);
                p.set(n, "AutoEUValue", mid);
                p.flag(n, "Hand", h % 31 == 0);
                if h % 61 == 0 {
                    p.flag(n, "Storing", true);
                    p.flag(n, "OutOfRange", true);
                }
            }
            Kind::Digital => {
                p.flag(n, "Signaal", on);
                p.flag(n, "IOValue", on);
                p.flag(n, "AutoValue", on);
            }
            Kind::Pid => {
                p.flag(n, "Actief", h % 4 != 0);
                p.set(n, "SP", mid);
                p.set(n, "PV", mid);
                p.set(n, "CV", 40.0);
                p.set(n, "Proportional", 1.0 + (h % 30) as f64 / 10.0);
                p.set(n, "Integral", 5.0 + (h % 60) as f64);
            }
            Kind::Totaliser => p.set(n, "Totaal", (h % 100_000) as f64),
        }
        out.push(Cm {
            name: n.clone(),
            kind,
            next: 5.0 + (h % 120) as f64,
            mid,
            travel: -1.0,
            fault: -1.0,
        });
    }
    out
}

/// Advance every control module by `dt` seconds; `t` is the time since start.
pub fn tick(p: &Plc, cms: &mut [Cm], dt: f64, t: f64) {
    for c in cms {
        let n = c.name.as_str();
        let h = hash(n);
        let wave = ((t / 20.0) + (h % 628) as f64 / 100.0).sin();
        c.next -= dt;
        let change = c.next <= 0.0;
        if change {
            c.next = 20.0 + ((h ^ t as u64) % 160) as f64;
        }
        let cause = match c.kind {
            Kind::Valve => "Main_Fault",
            Kind::Motor => "Fwd_Fault",
            Kind::Analog => "OutOfRange",
            _ => "",
        };
        if c.fault >= 0.0 {
            c.fault -= dt;
            if c.fault < 0.0 {
                p.flag(n, "Storing", false);
                p.flag(n, cause, false);
            }
        } else if change && !cause.is_empty() && p.get(n, "Storing") == 0.0 {
            // One in 60 changes, different ones every time.
            let r = hash(&format!("{n}{}", t as u64));
            if r % 60 == 0 {
                p.flag(n, "Storing", true);
                p.flag(n, cause, true);
                c.fault = 30.0 + (r % 90) as f64;
            }
        }
        match c.kind {
            Kind::Valve => {
                let manual = p.get(n, "Hand") != 0.0 || p.get(n, "Storing") != 0.0;
                if change && !manual {
                    let open = p.get(n, "Open") == 0.0;
                    p.flag(n, "Open", open);
                    p.flag(n, "Main1Auto", open);
                    p.flag(n, "IsOpen", false);
                    p.flag(n, "IsDicht", false);
                    c.travel = 1.0;
                }
                if c.travel >= 0.0 {
                    c.travel -= dt;
                    if c.travel < 0.0 {
                        let open = p.get(n, "Open") != 0.0;
                        p.flag(n, "IsOpen", open);
                        p.flag(n, "IsDicht", !open);
                    }
                }
            }
            Kind::Motor => {
                if change && p.get(n, "Storing") == 0.0 && p.get(n, "Hand") == 0.0 {
                    let run = p.get(n, "Draait") == 0.0;
                    p.flag(n, "Draait", run);
                    p.flag(n, "RunAuto", run);
                    p.flag(n, "Fwd_FB", run);
                }
            }
            Kind::Analog => {
                let v = c.mid + c.mid.abs().max(1.0) * 0.05 * wave;
                p.set(n, "PV", v);
                p.set(n, "AutoEUValue", v);
            }
            Kind::Digital => {
                if change {
                    let on = p.get(n, "Signaal") == 0.0;
                    p.flag(n, "Signaal", on);
                    p.flag(n, "IOValue", on);
                    p.flag(n, "AutoValue", on);
                }
            }
            Kind::Pid => {
                if p.get(n, "Actief") != 0.0 {
                    let pv = c.mid + c.mid.abs().max(1.0) * 0.02 * wave;
                    let cv =
                        (40.0 + (c.mid - pv) * p.get(n, "Proportional") * 10.0).clamp(0.0, 100.0);
                    p.set(n, "PV", pv);
                    p.set(n, "CV", cv);
                }
            }
            Kind::Totaliser => {
                if p.get(n, "Storing") == 0.0 && h % 2 == 0 {
                    p.set(
                        n,
                        "Totaal",
                        p.get(n, "Totaal") + dt * (h % 50) as f64 / 10.0,
                    );
                }
            }
        }
    }
}
