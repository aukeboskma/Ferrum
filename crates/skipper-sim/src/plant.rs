use crate::rng::Rng;
use chrono::{DateTime, Utc};
use skipper_core::{Sample, Value};
use skipper_events::tracker::{UnitContext, UnitTracker};
use skipper_events::BatchEvent;
use std::sync::Arc;

/// What a tag is, in data warehouse terms (feit of dimensie).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKind {
    /// Continuous measurement (temperature, level, pH): fact, averaged.
    Analog,
    /// Flow rate per hour: fact, averaged and integrated to a volume.
    Flow,
    /// Totaliser or running-hour counter: fact, increase per period.
    Counter,
    /// On/off signal: fact, on-time and switchings.
    Digital,
    /// Step number or state: dimension.
    State,
    /// Work id, batch id, product code: dimension.
    Identity,
}

impl TagKind {
    /// The name the data warehouse uses (`dim_tag.kind`).
    pub fn as_str(&self) -> &'static str {
        match self {
            TagKind::Analog => "analog",
            TagKind::Flow => "flow",
            TagKind::Counter => "counter",
            TagKind::Digital => "digital",
            TagKind::State => "state",
            TagKind::Identity => "identity",
        }
    }
}

/// A simulated tag.
#[derive(Debug, Clone)]
pub struct SimTag {
    pub name: Arc<str>,
    pub kind: TagKind,
    /// Engineering unit, e.g. `°C`.
    pub eng_unit: &'static str,
    /// Logging deadband in the tag's unit (0 = every change).
    pub deadband: f64,
}

#[derive(Debug, Clone)]
pub struct PlantConfig {
    pub seed: u64,
    /// Additional random-walk tags (`SIM.X0001.PV`, ...) to add load.
    pub extra_tags: usize,
    /// A value is logged at least this often, even inside its deadband
    /// (the runtime's `[historian] max_interval_s`).
    pub max_interval_s: i64,
}

impl Default for PlantConfig {
    fn default() -> Self {
        Self {
            seed: 1,
            extra_tags: 0,
            max_interval_s: 900,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitType {
    Fermenter,
    Pasteuriser,
}

#[derive(Debug, Clone)]
struct Order {
    work_id: String,
    product: &'static str,
    batches_left: u32,
}

#[derive(Debug, Clone)]
struct Run {
    batch_id: String,
    work_id: Option<String>,
    product: &'static str,
    steps: Vec<(i32, f64)>,
    index: usize,
    left: f64,
    hold_at: Option<f64>,
    held_left: f64,
}

#[derive(Debug, Clone)]
struct Unit {
    name: String,
    typ: UnitType,
    /// Index of the unit's first tag in `Plant::tags`.
    base: usize,
    order: Option<Order>,
    run: Option<Run>,
    idle_left: f64,
    temp: f64,
    level: f64,
    flow: f64,
    total: f64,
    ph: f64,
    xv_in: bool,
    xv_out: bool,
    agitator: bool,
}

// Tag offsets within a unit (pasteuriser uses a subset).
const TT: usize = 0;
const FT: usize = 1;
const FQ: usize = 2;
const XV_IN: usize = 3;
const STEP: usize = 4;
const BATCH: usize = 5;
const WORK: usize = 6;
const PRODUCT: usize = 7;
const HELD: usize = 8;
const LT: usize = 9;
const AT: usize = 10;
const XV_OUT: usize = 11;
const AG: usize = 12;

/// The simulated plant.
pub struct Plant {
    cfg: PlantConfig,
    rng: Rng,
    units: Vec<Unit>,
    trackers: Vec<UnitTracker>,
    tags: Vec<SimTag>,
    logged: Vec<Option<(Value, DateTime<Utc>)>>,
    extra: Vec<f64>,
    extra_base: usize,
    work_seq: u32,
    batch_seq: u32,
}

impl Plant {
    pub fn new(cfg: PlantConfig) -> Plant {
        let mut rng = Rng::new(cfg.seed);
        let mut tags = Vec::new();
        let mut units = Vec::new();
        for (name, typ) in [
            ("PA01", UnitType::Pasteuriser),
            ("FT01", UnitType::Fermenter),
            ("FT02", UnitType::Fermenter),
        ] {
            let base = tags.len();
            let mut add = |suffix: &str, kind, eng_unit, deadband| {
                tags.push(SimTag {
                    name: Arc::from(format!("{name}.{suffix}")),
                    kind,
                    eng_unit,
                    deadband,
                })
            };
            add("TT.PV", TagKind::Analog, "°C", 0.2);
            add("FT.PV", TagKind::Flow, "m³/h", 0.3);
            add("FQ.Total", TagKind::Counter, "m³", 0.1);
            add("XV_IN.Open", TagKind::Digital, "", 0.0);
            add("Step", TagKind::State, "", 0.0);
            add("BatchId", TagKind::Identity, "", 0.0);
            add("WorkId", TagKind::Identity, "", 0.0);
            add("Product", TagKind::Identity, "", 0.0);
            add("Held", TagKind::State, "", 0.0);
            if typ == UnitType::Fermenter {
                add("LT.PV", TagKind::Analog, "%", 0.5);
                add("AT.PV", TagKind::Analog, "pH", 0.02);
                add("XV_OUT.Open", TagKind::Digital, "", 0.0);
                add("AG.Run", TagKind::Digital, "", 0.0);
            }
            units.push(Unit {
                name: name.to_string(),
                typ,
                base,
                order: None,
                run: None,
                // Stagger the units.
                idle_left: rng.range(60.0, 1800.0),
                temp: 12.0,
                level: 0.0,
                flow: 0.0,
                total: rng.range(1000.0, 5000.0).round(),
                ph: 6.6,
                xv_in: false,
                xv_out: false,
                agitator: false,
            });
        }
        let extra_base = tags.len();
        for i in 0..cfg.extra_tags {
            tags.push(SimTag {
                name: Arc::from(format!("SIM.X{:05}.PV", i + 1)),
                kind: TagKind::Analog,
                eng_unit: "",
                deadband: 0.5,
            });
        }
        let extra = (0..cfg.extra_tags).map(|_| rng.range(0.0, 100.0)).collect();
        let trackers = units
            .iter()
            .map(|u| UnitTracker::new(u.name.clone(), "simulator"))
            .collect();
        let logged = vec![None; tags.len()];
        Plant {
            cfg,
            rng,
            units,
            trackers,
            tags,
            logged,
            extra,
            extra_base,
            work_seq: 0,
            batch_seq: 0,
        }
    }

    /// All tags the plant produces.
    pub fn tags(&self) -> &[SimTag] {
        &self.tags
    }

    /// Names of the simulated units.
    pub fn units(&self) -> Vec<String> {
        self.units.iter().map(|u| u.name.clone()).collect()
    }

    /// Advance the plant by `dt` seconds to `now`. Returns the samples that
    /// pass the deadband and the batch events that happened.
    pub fn tick(
        &mut self,
        now: DateTime<Utc>,
        dt: f64,
    ) -> (Vec<(Arc<str>, Sample)>, Vec<BatchEvent>) {
        let mut events = Vec::new();
        for i in 0..self.units.len() {
            self.sequence(i, dt);
            self.physics(i, dt);
            let ctx = self.context(i);
            events.extend(self.trackers[i].update(now, &ctx));
        }
        for x in &mut self.extra {
            *x = (*x + self.rng.noise(0.05)).clamp(0.0, 100.0);
        }
        let mut out = Vec::new();
        for i in 0..self.tags.len() {
            let v = self.value(i);
            if self.should_log(i, &v, now) {
                self.logged[i] = Some((v.clone(), now));
                out.push((self.tags[i].name.clone(), Sample::good(v, now)));
            }
        }
        (out, events)
    }

    fn context(&self, i: usize) -> UnitContext {
        let u = &self.units[i];
        match &u.run {
            None => UnitContext {
                batch_id: Some(String::new()),
                step_no: Some(0),
                held: Some(false),
                ..Default::default()
            },
            Some(r) => UnitContext {
                work_id: r.work_id.clone(),
                batch_id: Some(r.batch_id.clone()),
                product: Some(r.product.to_string()),
                step_no: r.steps.get(r.index).map(|s| s.0),
                held: Some(r.held_left > 0.0),
                ..Default::default()
            },
        }
    }

    /// Move a unit through its recipe.
    fn sequence(&mut self, i: usize, dt: f64) {
        let typ = self.units[i].typ;
        if self.units[i].run.is_none() {
            self.units[i].idle_left -= dt;
            if self.units[i].idle_left > 0.0 {
                return;
            }
            let run = self.next_run(i);
            self.units[i].run = Some(run);
            return;
        }
        let rng = &mut self.rng;
        let u = &mut self.units[i];
        let Some(run) = u.run.as_mut() else {
            return;
        };
        if run.held_left > 0.0 {
            run.held_left -= dt;
            return;
        }
        run.left -= dt;
        if let Some(at) = run.hold_at {
            if run.steps.get(run.index).map(|s| s.0) == Some(30) && run.left < at {
                run.hold_at = None;
                run.held_left = rng.range(300.0, 900.0);
            }
        }
        if run.left > 0.0 {
            return;
        }
        run.index += 1;
        if let Some(&(step, minutes)) = run.steps.get(run.index) {
            run.left = minutes * 60.0;
            if step == 10 {
                u.ph = 6.6;
            }
            return;
        }
        // Recipe done.
        let was_cip = run.product == "CIP";
        u.run = None;
        if !was_cip {
            // CIP right after the batch.
            self.batch_seq += 1;
            let minutes = if typ == UnitType::Fermenter {
                30.0
            } else {
                25.0
            };
            self.units[i].run = Some(Run {
                batch_id: format!("CIP{:05}", self.batch_seq),
                work_id: None,
                product: "CIP",
                steps: vec![(90, minutes * self.rng.range(0.9, 1.1))],
                index: 0,
                left: minutes * 60.0,
                hold_at: None,
                held_left: 0.0,
            });
        } else {
            self.units[i].idle_left = self.rng.range(300.0, 1800.0);
        }
    }

    fn next_run(&mut self, i: usize) -> Run {
        let typ = self.units[i].typ;
        let need_order = self.units[i]
            .order
            .as_ref()
            .is_none_or(|o| o.batches_left == 0);
        if need_order {
            self.work_seq += 1;
            let product = match typ {
                UnitType::Pasteuriser => "MELK",
                UnitType::Fermenter => {
                    if self.rng.chance(0.6) {
                        "YOG"
                    } else {
                        "KWARK"
                    }
                }
            };
            self.units[i].order = Some(Order {
                work_id: format!("W{:05}", self.work_seq),
                product,
                batches_left: 2 + (self.rng.next_u64() % 3) as u32,
            });
        }
        self.batch_seq += 1;
        let (work_id, product) = match self.units[i].order.as_mut() {
            Some(o) => {
                o.batches_left = o.batches_left.saturating_sub(1);
                (Some(o.work_id.clone()), o.product)
            }
            None => (None, "MELK"),
        };
        let mut steps: Vec<(i32, f64)> = match (typ, product) {
            (UnitType::Pasteuriser, _) => vec![(10, 15.0), (20, 120.0), (30, 10.0)],
            (_, "KWARK") => vec![(10, 20.0), (20, 25.0), (30, 60.0), (40, 25.0), (50, 20.0)],
            _ => vec![(10, 20.0), (20, 30.0), (30, 90.0), (40, 30.0), (50, 20.0)],
        };
        // Now and then the filler is not ready: a rarely used waiting step.
        if typ == UnitType::Fermenter && self.rng.chance(0.08) {
            steps.insert(4, (45, 15.0));
        }
        for s in &mut steps {
            s.1 *= self.rng.range(0.9, 1.1);
        }
        let first = steps[0].1 * 60.0;
        self.units[i].ph = 6.6;
        let hold_at = (typ == UnitType::Fermenter && self.rng.chance(0.1))
            .then(|| self.rng.range(600.0, 1800.0));
        Run {
            batch_id: format!("B{:06}", self.batch_seq),
            work_id,
            product,
            steps,
            index: 0,
            left: first,
            hold_at,
            held_left: 0.0,
        }
    }

    fn physics(&mut self, i: usize, dt: f64) {
        let u = &mut self.units[i];
        let (step, product, left, dur, held) = match &u.run {
            Some(r) => {
                let (s, m) = r.steps.get(r.index).copied().unwrap_or((0, 1.0));
                (s, r.product, r.left, m * 60.0, r.held_left > 0.0)
            }
            None => (0, "", 0.0, 1.0, false),
        };
        let toward = |x: f64, target: f64, tau: f64| x + (target - x) * (dt / tau).min(1.0);
        let yog = product == "YOG";
        let (mut flow_sp, mut temp_sp, mut tau) = (0.0, 15.0, 3600.0);
        u.xv_in = false;
        u.xv_out = false;
        u.agitator = false;
        match (u.typ, step) {
            (_, _) if held => {
                temp_sp = u.temp;
            }
            (UnitType::Fermenter, 10) => {
                u.xv_in = true;
                flow_sp = 30.0;
                temp_sp = 6.0;
                tau = 600.0;
            }
            (UnitType::Fermenter, 20) => {
                u.agitator = true;
                temp_sp = if yog { 43.0 } else { 30.0 };
                tau = 480.0;
            }
            (UnitType::Fermenter, 30) => {
                temp_sp = if yog { 43.0 } else { 30.0 };
                tau = 300.0;
                let target = if yog { 4.5 } else { 4.6 };
                u.ph = toward(u.ph, target, (dur / 3.0).max(60.0));
            }
            (UnitType::Fermenter, 40) => {
                u.agitator = true;
                temp_sp = if yog { 20.0 } else { 25.0 };
                tau = 600.0;
            }
            (UnitType::Fermenter, 45) => {
                temp_sp = u.temp;
            }
            (UnitType::Fermenter, 50) => {
                u.xv_out = true;
                // Empty what is left in the remaining time.
                let volume = u.level / 100.0 * 30.0;
                flow_sp = (volume / (left.max(60.0) / 3600.0)).min(60.0);
                temp_sp = u.temp;
            }
            (_, 90) => {
                u.ph = toward(u.ph, 7.0, 300.0);
                u.xv_in = true;
                flow_sp = 20.0;
                temp_sp = 75.0;
                tau = 300.0;
            }
            (UnitType::Pasteuriser, 10) => {
                u.xv_in = true;
                flow_sp = 10.0;
                temp_sp = 72.0;
                tau = 300.0;
            }
            (UnitType::Pasteuriser, 20) => {
                u.xv_in = true;
                flow_sp = 20.0;
                temp_sp = 75.0;
                tau = 120.0;
            }
            (UnitType::Pasteuriser, 30) => {
                u.xv_in = true;
                flow_sp = 10.0;
                temp_sp = 60.0;
                tau = 300.0;
            }
            _ => {}
        }
        let _ = dur;
        u.flow = if flow_sp > 0.0 {
            (toward(u.flow, flow_sp, 20.0) + self.rng.noise(0.15)).max(0.0)
        } else {
            toward(u.flow, 0.0, 10.0)
        };
        if u.flow < 0.01 {
            u.flow = 0.0;
        }
        u.temp = toward(u.temp, temp_sp, tau) + self.rng.noise(0.01);
        let dv = u.flow * dt / 3600.0;
        u.total += dv;
        if u.typ == UnitType::Fermenter {
            if u.xv_in && step == 10 {
                u.level = (u.level + dv / 30.0 * 100.0).min(100.0);
            } else if u.xv_out {
                u.level = (u.level - dv / 30.0 * 100.0).max(0.0);
            } else if step == 90 {
                u.level = toward(u.level, 3.0, 120.0);
            } else if u.run.is_none() {
                u.level = toward(u.level, 0.0, 300.0);
            }
        }
    }

    fn value(&mut self, i: usize) -> Value {
        if i >= self.extra_base {
            return Value::Real(self.extra[i - self.extra_base] as f32);
        }
        let Some(ui) = self.units.iter().rposition(|u| u.base <= i) else {
            return Value::Real(0.0);
        };
        let off = i - self.units[ui].base;
        let noise_t = self.rng.noise(0.03);
        let noise_l = self.rng.noise(0.05);
        let noise_ph = self.rng.noise(0.004);
        let u = &self.units[ui];
        let run = u.run.as_ref();
        match off {
            TT => Value::Real((u.temp + noise_t) as f32),
            FT => Value::Real(u.flow as f32),
            FQ => Value::Real((u.total * 10.0).floor() as f32 / 10.0),
            XV_IN => Value::Bool(u.xv_in),
            STEP => Value::DInt(run.and_then(|r| r.steps.get(r.index)).map_or(0, |s| s.0)),
            BATCH => Value::String(run.map(|r| r.batch_id.clone()).unwrap_or_default()),
            WORK => Value::String(run.and_then(|r| r.work_id.clone()).unwrap_or_default()),
            PRODUCT => Value::String(run.map(|r| r.product.to_string()).unwrap_or_default()),
            HELD => Value::Bool(run.is_some_and(|r| r.held_left > 0.0)),
            LT => Value::Real((u.level + noise_l).clamp(0.0, 100.0) as f32),
            AT => Value::Real((u.ph + noise_ph) as f32),
            XV_OUT => Value::Bool(u.xv_out),
            AG => Value::Bool(u.agitator),
            _ => Value::Real(0.0),
        }
    }

    fn should_log(&self, i: usize, v: &Value, now: DateTime<Utc>) -> bool {
        let Some((last, at)) = &self.logged[i] else {
            return true;
        };
        if (now - *at).num_seconds() >= self.cfg.max_interval_s {
            return true;
        }
        let db = self.tags[i].deadband;
        match (v.as_f64(), last.as_f64()) {
            (Some(a), Some(b)) if matches!(v, Value::Real(_)) => (a - b).abs() > db,
            _ => v != last,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use skipper_events::{EventKind, Level};

    #[test]
    fn runs_batches_with_steps_and_deadband() {
        let mut plant = Plant::new(PlantConfig {
            seed: 7,
            extra_tags: 10,
            ..Default::default()
        });
        let t0 = Utc
            .with_ymd_and_hms(2027, 1, 4, 0, 0, 0)
            .single()
            .expect("t0");
        let mut samples = 0usize;
        let mut events = Vec::new();
        let secs = 12 * 3600;
        for s in 1..=secs {
            let (out, ev) = plant.tick(t0 + Duration::seconds(s), 1.0);
            samples += out.len();
            events.extend(ev);
        }
        let ticks_x_tags = secs as usize * plant.tags().len();
        assert!(
            samples < ticks_x_tags / 5,
            "deadband should cut most samples: {samples} of {ticks_x_tags}"
        );
        let batch_starts = events
            .iter()
            .filter(|e| {
                e.level == Level::Batch
                    && e.event == EventKind::Start
                    && e.product.as_deref() != Some("CIP")
            })
            .count();
        assert!(batch_starts >= 6, "{batch_starts} batches in 12 h");
        let steps: std::collections::BTreeSet<i32> =
            events.iter().filter_map(|e| e.step_no).collect();
        for s in [10, 20, 30, 40, 50, 90] {
            assert!(steps.contains(&s), "step {s} missing from {steps:?}");
        }
        assert!(events.iter().all(|e| e.level != Level::Batch
            || e.product.as_deref() == Some("CIP")
            || e.work_id.is_some()));
    }

    #[test]
    fn deterministic() {
        let run = || {
            let mut p = Plant::new(PlantConfig::default());
            let t0 = Utc
                .with_ymd_and_hms(2027, 1, 4, 0, 0, 0)
                .single()
                .expect("t0");
            (1..3600)
                .map(|s| p.tick(t0 + Duration::seconds(s), 1.0).0.len())
                .sum::<usize>()
        };
        assert_eq!(run(), run());
    }
}
