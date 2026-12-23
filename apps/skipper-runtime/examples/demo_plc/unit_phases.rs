//! Simulated phases (`TP_Fase`) and batch data (`TP_Unit`) of production units.
//!
//! * Production runs through the step numbers of the PLC program and counts up the produced
//!   amount; at the target the queued batch takes over, unless it is paused.
//! * CIP circuits (`TP_CIP`) offer programs, and of every station one circuit is cleaning.
//! * Some phases that do not run have an interlock and refuse to start.

use super::{hash, Phase, Plc, HELD, IDLE, RUNNING};
use skipper_model::Instance;

pub struct Unit {
    name: String,
    phases: Vec<String>,
}

/// Position of the last condition of this kind on an object.
fn count(i: &Instance, kind: &str) -> usize {
    i.overrides
        .keys()
        .filter(|k| {
            k.strip_prefix(kind)
                .is_some_and(|n| n.parse::<u32>().is_ok())
        })
        .count()
}

/// Switch one condition on, chosen by the name; returns its position (0 = none).
fn condition(p: &Plc, i: &Instance, kind: &str) -> usize {
    let n = count(i, kind);
    if n == 0 {
        return 0;
    }
    let pick = usize::try_from(hash(&i.name) % 97).unwrap_or(0) % n + 1;
    p.flag(&i.name, &format!("{kind}{pick}"), true);
    pick
}

/// The first circuit of a station cleans, the others are idle.
fn circuit(p: &Plc, n: &str) {
    let first = p.get(n, "StationState") == 0.0;
    p.set(n, "State", f64::from(if first { RUNNING } else { IDLE }));
    p.set(n, "Programs", f64::from(0x14C));
    p.set(n, "ProgramLast", 7.0);
    p.set(n, "ProgramClean", if first { 0.0 } else { 7.0 });
    if first {
        for (a, v) in [
            ("StationState", f64::from(RUNNING)),
            ("Program", 7.0),
            ("ProgramActive", 7.0),
            ("StepNo", 30.0),
            ("Activity", 102.0),
            ("StationStep", 10.0),
            ("Elapsed", 312.0),
            ("TempSP", 75.0),
        ] {
            p.set(n, a, v);
        }
        p.flag(n, "Selected", true);
    }
}

pub(super) fn start(
    p: &Plc,
    instances: &[Instance],
    step_texts: &serde_json::Value,
    phases: &mut Vec<Phase>,
) -> Vec<Unit> {
    let steps_of = |scope: &str| -> Vec<f64> {
        let list = step_texts.as_array().map_or(&[][..], Vec::as_slice);
        let mut v: Vec<f64> = list
            .iter()
            .filter(|s| s["scope"] == scope)
            .filter_map(|s| s["step_no"].as_f64())
            .filter(|n| *n > 0.0)
            .collect();
        v.sort_by(f64::total_cmp);
        v
    };
    // Production runs on every unit.
    for i in instances.iter().filter(|i| i.template == "TP_Unit") {
        p.set(&i.name, "Prod_State", f64::from(RUNNING));
        p.set(
            &i.name,
            "BatchID",
            210_000.0 + (hash(&i.name) % 9000) as f64,
        );
    }
    for i in instances {
        let h = hash(&i.name);
        if i.template == "TP_Fase" {
            phases.push(Phase {
                unit: i.name.clone(),
                prefix: "",
                t: (h % 60) as f64,
                steps: steps_of(&i.name),
            });
            if p.get(&i.name, "State") == 0.0 {
                p.set(&i.name, "State", f64::from(IDLE));
            }
            if p.get(&i.name, "State") == f64::from(IDLE) && h % 3 == 0 {
                p.flag(&i.name, "IL", condition(p, i, "IL") > 0);
            }
        }
        if i.template == "TP_CIP" {
            circuit(p, &i.name);
        }
        if i.template == "TP_Xfer" && p.get(&i.name, "Interlock") != 0.0 {
            condition(p, i, "IL");
        }
    }
    instances
        .iter()
        .filter(|i| i.template == "TP_Unit")
        .map(|i| {
            let (n, h) = (&i.name, hash(&i.name));
            for (k, suffix) in ["", "Que", "Que2"].iter().enumerate() {
                let r = ((h >> (k * 8)) % 12) as f64;
                p.set(n, &format!("Recipe{suffix}"), 1.0 + r);
                p.set(n, &format!("Material{suffix}"), 1000.0 + r);
                p.set(n, &format!("Material2{suffix}"), 1200.0 + r);
            }
            p.set(n, "BatchIDQue", p.get(n, "BatchID") + 1.0);
            p.flag(n, "BatchQueued", true);
            for (a, v) in [
                ("Target", 80_000.0),
                ("TargetQue", 60_000.0),
                ("Target2", 9_000.0),
                ("Target2Que", 7_000.0),
                ("Actual", 21_000.0),
                ("FillRatio", 96.0),
                ("RemainTimeCleaned", 9.5),
                ("ActualProductTime", 134.0),
                ("SourceTank", 1.0),
                ("DestTank", 1.0),
                ("SourceTankQue", 2.0),
                ("DestTankQue", 2.0),
                ("Estat", 1.0),
                ("Cstat", 1.0),
            ] {
                p.set(n, a, v);
            }
            Unit {
                name: n.clone(),
                phases: instances
                    .iter()
                    .filter(|f| f.template == "TP_Fase" && f.parent.as_ref() == Some(n))
                    .map(|f| f.name.clone())
                    .collect(),
            }
        })
        .collect()
}

pub(super) fn tick(p: &Plc, units: &mut [Unit], dt: f64, clock: f64) {
    for u in units {
        let n = &u.name;
        let any = |s: i16| u.phases.iter().any(|f| p.get(f, "State") == f64::from(s));
        p.flag(n, "AnyPhaseRunning", any(RUNNING));
        p.flag(n, "AnyPhaseHeld", any(HELD));
        for f in &u.phases {
            let running = p.get(f, "State") == f64::from(RUNNING);
            let left = if running { 20.0 - clock % 20.0 } else { 0.0 };
            p.set(f, "RemTime", left);
        }
        if p.get(n, "Prod_State") != f64::from(RUNNING) {
            continue;
        }
        // 25 000 l/h, speeded up ten times.
        let actual = p.get(n, "Actual") + 25_000.0 / 360.0 * dt;
        p.set(n, "Actual", actual);
        p.set(n, "Actual2", actual * 0.1);
        let target = p.get(n, "Target");
        p.set(
            &format!("{n}_Prod"),
            "RemAmount",
            (target - actual).max(0.0),
        );
        if actual >= target && p.get(n, "BatchPause") == 0.0 {
            for a in ["Recipe", "Material", "Material2", "Target", "Target2"] {
                p.set(n, a, p.get(n, &format!("{a}Que")));
            }
            let id = p.get(n, "BatchIDQue");
            p.set(n, "BatchID", id);
            p.set(n, "BatchIDQue", id + 1.0);
            p.set(n, "Actual", 0.0);
        }
    }
}
