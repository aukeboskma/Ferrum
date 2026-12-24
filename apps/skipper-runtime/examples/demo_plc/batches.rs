//! The batches of the demo plant: what a unit says about the batch it runs, for the batch
//! overview and the batch report.
//!
//! * The pasteuriser makes a batch in a quarter of an hour: start-up, production, pushing out,
//!   rinsing. A minute after the last step it starts the next one. Hold makes a batch wait, stop
//!   ends it, and after a reset it runs again when somebody starts it.
//! * A tank has one batch from the start of filling until it is empty.
//!
//! The numbers follow from the clock, so they are not used again after a restart, and both
//! simulated PLCs give the same number to the work order of these two hours.

use super::{Plc, COMPLETE, HELD, RUNNING};
use std::time::{SystemTime, UNIX_EPOCH};

/// Step number and seconds of the steps of the pasteuriser.
const STEPS: [(f64, f64); 4] = [(10.0, 60.0), (20.0, 660.0), (30.0, 60.0), (40.0, 60.0)];
const PAUSE: f64 = 60.0;
const PRODUCTS: [&str; 3] = ["Whole milk", "Semi-skimmed milk", "Skimmed milk"];
/// 1 January 2026.
const EPOCH_MIN: u64 = 1_767_225_600 / 60;

pub struct Batches {
    line: &'static str,
    /// Seconds in the batch of the line, or in the pause after it.
    t: f64,
    tanks: Vec<&'static str>,
}

/// Batch number of unit `i` and the work order, `min` minutes after 1 January 2026.
#[allow(clippy::cast_precision_loss)]
fn numbers(min: u64, i: usize) -> (f64, u64) {
    ((min * 10) as f64 + i as f64, 50_000 + min / 120)
}

/// Step of the pasteuriser after `t` seconds, `None` at the end.
fn step(mut t: f64) -> Option<f64> {
    for (no, time) in STEPS {
        if t < time {
            return Some(no);
        }
        t -= time;
    }
    None
}

impl Batches {
    pub fn new(line: &'static str, tanks: &[&'static str]) -> Self {
        Self {
            line,
            t: 0.0,
            tanks: tanks.to_vec(),
        }
    }

    /// Product and recipe go first and the batch number last: that is what starts a batch.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn begin(p: &Plc, unit: &str, i: usize, step: f64) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let min = (now.map_or(0, |d| d.as_secs()) / 60).saturating_sub(EPOCH_MIN);
        let (batch, work) = numbers(min, i);
        let product = PRODUCTS[(work % 3) as usize];
        let (product, recipe) = match i {
            0 => (product, "PAST-72"),
            1..=3 => ("Raw milk", "INTAKE-1"),
            _ => (product, "STORE-1"),
        };
        p.text(unit, "Product", product);
        p.text(unit, "Recipe", recipe);
        p.set(unit, "WorkID", work as f64);
        p.set(unit, "StepNo", step);
        p.set(unit, "BatchID", batch);
    }

    fn end(p: &Plc, unit: &str) {
        p.set(unit, "BatchID", 0.0);
        p.set(unit, "StepNo", 0.0);
    }

    pub fn tick(&mut self, p: &Plc, dt: f64) {
        self.line(p, dt);
        for (i, t) in self.tanks.iter().enumerate() {
            let is = |phase: &str, states: &[i16]| {
                let s = p.get(t, phase);
                states.iter().any(|x| s == f64::from(*x))
            };
            let fills = is("Fill_State", &[RUNNING, HELD]);
            let empties = is("Empt_State", &[RUNNING, HELD]);
            let step = if fills {
                10.0
            } else if empties {
                30.0
            } else {
                20.0
            };
            if p.get(t, "BatchID") == 0.0 {
                if fills || empties {
                    Self::begin(p, t, i + 1, step);
                }
            } else if is("Empt_State", &[COMPLETE]) {
                Self::end(p, t);
            } else {
                p.set(t, "StepNo", step);
            }
        }
    }

    fn line(&mut self, p: &Plc, dt: f64) {
        let l = self.line;
        let state = p.get(l, "Prod_State");
        let active = p.get(l, "BatchID") != 0.0;
        if state == f64::from(RUNNING) {
            if !active {
                self.t = 0.0;
                p.set(l, "Total", 0.0);
                Self::begin(p, l, 0, STEPS[0].0);
                return;
            }
            self.t += dt;
            if let Some(no) = step(self.t) {
                p.set(l, "StepNo", no);
            } else {
                self.t = 0.0;
                Self::end(p, l);
                p.set(l, "Prod_State", f64::from(COMPLETE));
            }
        } else if state == f64::from(COMPLETE) && !active {
            self.t += dt;
            if self.t >= PAUSE {
                p.set(l, "Prod_State", f64::from(RUNNING));
            }
        } else if active && state != f64::from(HELD) {
            // Stopped, aborted or finalized by the operator.
            self.t = 0.0;
            Self::end(p, l);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_numbers() {
        assert_eq!(step(0.0), Some(10.0));
        assert_eq!(step(60.0), Some(20.0));
        assert_eq!(step(839.0), Some(40.0));
        assert_eq!(step(840.0), None);
        assert_eq!(numbers(240, 3), (2403.0, 50_002));
        // Fits a DINT until far after 2100.
        assert!(numbers(100 * 366 * 1440, 6).0 < f64::from(i32::MAX));
    }
}
