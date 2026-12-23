//! CIP circuits as phases of the unit they clean.
//!
//! The circuits of a CIP station are not in the DB of the unit but together in one DB per
//! station, e.g. `"CL200100_CC"`, with members `CC03_C`, `CC03_PL`, `CC03_StepNo`, ... The
//! call of the circuit block tells which unit a circuit cleans:
//!
//! ```text
//! CALL #CC03 (
//!      CFG_CircNoID := "CIPCircuit".CC03,
//!      UNIT         := "WW200500".CIP,
//!      CMD          := "CL200100_CC".CC03_C);
//! ```
//!
//! Every circuit of a line or unit becomes an object `<unit>_CIP` (`<unit>_CIP2`, ... for
//! the next ones) of template `TP_CIP`, derived from `TP_Fase`. Next to the phase it has the
//! program, the queue, and what the station does. The station serves one circuit at a time,
//! so those values belong to this circuit only while `Selected` is on.
//!
//! The texts come from the sources too: the steps from the comment of the circuit block
//! (`//-Step 30 = Cleaning step`), the steps of the station from the comments of
//! `_STD_CIPActvitySteps`, and names of programs from comments as `Program 4(Acid)`.

use std::collections::{BTreeMap, HashMap};

use skipper_model::{Attribute, AttributeOverride, Confirm, EquipmentLevel, Operate, Template};

use super::conditions::{operand, Conditions, Path};
use super::{
    absolute, attribute, condition_attributes, patterns, phase_conditions, place, reason_attribute,
    spec, template_attribute, DbLayout, Found, Instance, Kind, Layouts, Options, Report, Spec,
    StepText, TagRole, PHASE,
};
use crate::commands;
use crate::units::{io, most_common, Conversion, LINE};

pub const CIP: &str = "TP_CIP";
/// Scope of the program names in the step-text catalogue.
pub const PROGRAM_SCOPE: &str = "CipProgram";
/// Scope of the steps of the station within one activity.
pub const STATION_STEP_SCOPE: &str = "CipStationStep";

/// Attributes of a circuit; the member follows the circuit prefix (`CC03`).
const CIRCUIT_DATA: &[Spec] = &[
    spec("State", "_PL.Spare0", Kind::Word)
        .role(TagRole::State)
        .desc("512 Idle, 1152 Running, 2048 Complete, 4224 Held, 8192 Aborted, 16384 Stopped"),
    spec("StepNo", "_StepNo", Kind::Int).role(TagRole::State),
    spec("C", "_C", Kind::DInt)
        .plain()
        .desc("Phase command (CtrlID << 16 | operator id)"),
    spec("IL", "_HMI.IL", Kind::Bool).desc("Interlocked"),
    spec("RF", "_HMI.RF", Kind::Bool).desc("Running fault"),
    spec("RemTime", "_RemTime", Kind::Int)
        .plain()
        .unit("s")
        .desc("Time left in the step"),
    spec("Queued", "_SL.Queued", Kind::Bool).desc("Requested, waiting for the CIP station"),
    spec("Selected", "_SL.Selected", Kind::Bool).desc("The CIP station works for this circuit"),
    spec("QueuePlace", "_QueIndex", Kind::Int)
        .plain()
        .desc("Place in the queue of the station"),
    spec("QueueFull", "_QueFull", Kind::Bool).desc("The circuit cannot be queued now"),
    spec("Program", "_SelRecipe", Kind::Int)
        .role(TagRole::Identity)
        .desc("Selected program, 0 = none"),
    spec("ProgramActive", "_ActRecipe", Kind::Int)
        .role(TagRole::Identity)
        .desc("Program that runs"),
    spec("ProgramLast", "_LastRecipe", Kind::Int)
        .role(TagRole::Identity)
        .desc("Program that ran last"),
    spec("ProgramClean", "_LastCleanRecipe", Kind::Int)
        .role(TagRole::Identity)
        .desc("Last completed program that made the unit clean"),
    spec("Programs", "_EnRecipe", Kind::Int)
        .plain()
        .desc("Programs of this circuit: bit 0 = program 1"),
    spec("FlipStepNo", "_FlipStepNo", Kind::Int)
        .role(TagRole::State)
        .desc("Step of the valve flip sequence"),
    spec("FlipRemTime", "_FlipRemTime", Kind::Int)
        .plain()
        .unit("s")
        .desc("Time left in the flip step"),
];

/// What the station reports to its circuits, in the same DB (`CIP : STRUCT ToCC ...`).
const STATION_DATA: &[Spec] = &[
    spec("StationState", "CIP.ToCC.PLI_Stat.Spare0", Kind::Word)
        .role(TagRole::State)
        .desc("Phase state of the CIP station, values as State"),
    spec("Activity", "CIP.ToCC.Activity", Kind::Int)
        .role(TagRole::State)
        .desc("100 pre-rinse, 101 intermediate rinse, 102 caustic, 103 acid, 104 hot water, 105 chemical, 106 final rinse, 110 final drain"),
    spec("StationStep", "CIP.ToCC.StepNo", Kind::Int)
        .role(TagRole::State)
        .desc("Step within the activity"),
    spec("Elapsed", "CIP.ToCC.ElapsedTime", Kind::Int)
        .plain()
        .unit("s")
        .desc("Circulation time so far"),
    spec("TempSP", "CIP.ToCC.TempSp", Kind::Real)
        .plain()
        .unit("°C")
        .desc("Temperature setpoint of the activity"),
];

/// One circuit in the program.
#[derive(Debug, Clone)]
struct Circuit {
    /// Name of the unit DB.
    unit: String,
    /// Block of the circuit, which has the texts of the steps.
    block: String,
}

/// What the AWL sources say about CIP circuits.
#[derive(Debug, Clone, Default)]
pub struct Circuits {
    /// DB and prefix (`CC03`) -> circuit.
    found: BTreeMap<Path, Circuit>,
    /// Block -> texts of its steps.
    steps: HashMap<String, BTreeMap<i32, String>>,
    station_steps: BTreeMap<i32, String>,
    programs: BTreeMap<i32, String>,
    /// Block that is being read, and the types of its variables.
    block: String,
    vars: HashMap<String, String>,
    called: String,
    in_steps: bool,
}

/// `30 = Cleaning step` -> (30, `Cleaning step`).
fn numbered(s: &str) -> Option<(i32, String)> {
    let (n, text) = s.split_once('=')?;
    let text = text.trim();
    (!text.is_empty()).then_some((n.trim().parse().ok()?, text.to_string()))
}

/// `Program 4(Acid)` in a comment -> (4, `Acid`).
fn programs(comment: &str) -> impl Iterator<Item = (i32, &str)> {
    comment.split("Program ").skip(1).filter_map(|s| {
        let (n, rest) = s.split_once('(')?;
        let name = rest.split_once(')')?.0.trim();
        (!name.is_empty()).then_some((n.trim().parse().ok()?, name))
    })
}

impl Circuits {
    /// Look at one trimmed line of an AWL source.
    pub(super) fn line(&mut self, line: &str) {
        if let Some(comment) = line.strip_prefix("//") {
            if let Some((n, text)) = comment.strip_prefix("-Step ").and_then(numbered) {
                let steps = self.steps.entry(self.block.clone()).or_default();
                steps.insert(n, text);
            }
            for (n, name) in programs(comment) {
                self.programs.entry(n).or_insert_with(|| name.to_string());
            }
        } else if let Some(name) = line.strip_prefix("FUNCTION_BLOCK \"") {
            self.block = name.trim_end_matches('"').to_string();
            self.vars.clear();
        } else if let Some(name) = line.strip_prefix("TYPE \"") {
            self.in_steps = name.starts_with("_STD_CIPActvitySteps");
        } else if line.starts_with("END_") {
            self.in_steps &= line != "END_TYPE";
        } else if let Some(x) = line.strip_prefix("CALL ") {
            let name = x.split(&[',', '('][..]).next().unwrap_or("").trim();
            self.called = match name.strip_prefix('#') {
                Some(var) => self.vars.get(var).cloned().unwrap_or_default(),
                None => name.trim_matches('"').to_string(),
            };
        } else if let Some((name, rest)) = line.split_once(" : ") {
            if let Some(t) = rest.strip_prefix('"') {
                let t = t.split('"').next().unwrap_or("");
                self.vars.insert(name.to_string(), t.to_string());
            } else if self.in_steps {
                let n = name.strip_prefix('S').and_then(|n| n.parse().ok());
                let text = rest.split_once("//").map_or("", |x| x.1.trim());
                if let (Some(n), false) = (n, text.is_empty()) {
                    self.station_steps.insert(n, text.to_string());
                }
            }
        }
    }

    /// Look at the arguments of one call.
    pub(super) fn call(&mut self, args: &[(String, String)]) {
        let get = |k: &str| {
            args.iter()
                .find(|(a, _)| a == k)
                .and_then(|(_, v)| operand(v))
        };
        if get("CFG_CircNoID").is_none() {
            return;
        }
        let (Some(unit), Some((db, command))) = (get("UNIT"), get("CMD")) else {
            return;
        };
        if let Some(prefix) = command.strip_suffix("_C") {
            let circuit = Circuit {
                unit: unit.0,
                block: self.called.clone(),
            };
            self.found.insert((db, prefix.to_string()), circuit);
        }
    }
}

/// Command word of a circuit: starting requests the station. The request can be taken back
/// as long as the circuit does not run.
fn command() -> Operate {
    commands::phase("State").value(16384 << 16, "Request / release", Confirm::Confirm)
}

/// A choice the operator makes before the start; works in a simulation only.
fn choice(a: Attribute) -> Attribute {
    a.simulated_command(Operate::new("phase.command", Confirm::None))
}

/// Machines that can be cleaned with the unit: `<tag>CIP_Sel` (chosen) and `<tag>CIP_En`
/// (can be chosen now) in the unit DB.
fn machines(unit: &DbLayout) -> Vec<&str> {
    let has = |m: &str| unit.members.iter().any(|x| x.path == m);
    unit.members
        .iter()
        .filter_map(|m| m.path.strip_suffix("CIP_Sel"))
        .filter(|tag| crate::units::is_tag(tag) && has(&format!("{tag}CIP_En")))
        .collect()
}

/// Attributes that choose machine `n` (from 1), and tell whether that is possible.
fn machine_names(n: usize) -> (String, String) {
    (format!("With{n}"), format!("With{n}_En"))
}

fn step_texts(found: &Circuits, objects: &[(String, String)], steps: &mut Vec<StepText>) {
    let mut add = |scope: &str, texts: &BTreeMap<i32, String>| {
        steps.extend(texts.iter().map(|(n, text)| StepText {
            scope: scope.to_string(),
            step_no: *n,
            text: text.clone(),
        }));
    };
    for (object, block) in objects {
        if let Some(texts) = found.steps.get(block) {
            add(object, texts);
        }
    }
    add(PROGRAM_SCOPE, &found.programs);
    add(STATION_STEP_SCOPE, &found.station_steps);
}

/// Add the circuits of the lines and units in `conv`.
pub(super) fn extend(
    conv: &mut Conversion,
    dbs: &[DbLayout],
    l: &Layouts,
    c: &Conditions,
    opts: &Options,
    report: &mut Report,
    steps: &mut Vec<StepText>,
) {
    let is_unit = |name: &str| {
        conv.instances
            .iter()
            .any(|i| i.name == name && (i.template == LINE || i.template == super::UNIT))
    };
    let db_of = |name: &str| dbs.iter().find(|d| d.name == name);
    // Circuit in the sources, its unit and its block.
    let mut circuits: Vec<(Found, &Circuit)> = Vec::new();
    for ((db, prefix), circuit) in &c.circuits.found {
        if !is_unit(&circuit.unit) {
            continue;
        }
        let command = format!("{prefix}_C");
        let start = l.by_name.get(db.as_str()).and_then(|m| m.get(&*command));
        let (Some(a), Some(number)) = (start, db_of(db).and_then(|d| d.number)) else {
            continue;
        };
        let found = (db.clone(), prefix.clone(), a.start, number);
        circuits.push((found, circuit));
    }
    // `TP_CIP` is a kind of `TP_Fase`, which is there when a unit has a phase of its own.
    if circuits.is_empty() || !conv.templates.iter().any(|t| t.name == PHASE) {
        return;
    }
    let found: Vec<Found> = circuits.iter().map(|x| x.0.clone()).collect();
    let mut patterns = patterns(CIRCUIT_DATA, &found, l);
    for s in STATION_DATA {
        let of = |f: &Found| l.by_name.get(f.0.as_str())?.get(s.member).map(|a| a.start);
        if let Some(start) = most_common(found.iter().filter_map(of)) {
            patterns.insert(s.name, io(s.kind, &start.to_string(), 0, "{db}"));
        }
    }

    let mut objects: Vec<Instance> = Vec::new();
    let mut blocks = Vec::new();
    let mut most_machines = 0;
    for ((db, prefix, start, number), circuit) in &circuits {
        let unit = &circuit.unit;
        let nth = 1 + objects
            .iter()
            .filter(|o| o.parent.as_ref() == Some(unit))
            .count();
        let suffix = if nth > 1 {
            nth.to_string()
        } else {
            String::new()
        };
        let mut i = Instance::new(format!("{unit}_CIP{suffix}"), CIP)
            .on_device(&opts.device)
            .in_parent(unit.clone())
            .param("db", number)
            .param("c", start);
        // The station and the circuit are how operators know it.
        i.description = format!("CIP ({} {prefix})", db.trim_end_matches("_CC"));
        place(&mut i, CIRCUIT_DATA, &patterns, (db, prefix), l);
        place(&mut i, STATION_DATA, &patterns, (db, ""), l);
        phase_conditions(&mut i, c, (db, prefix), l, report);
        let layout = db_of(unit);
        let members = l.by_name.get(unit.as_str());
        let list = layout.map(machines).unwrap_or_default();
        most_machines = most_machines.max(list.len());
        for (n, tag) in list.iter().enumerate() {
            let (sel, en) = machine_names(n + 1);
            for (name, member) in [(sel, "Sel"), (en, "En")] {
                let member = format!("{tag}CIP_{member}");
                let o = AttributeOverride {
                    io: members.and_then(|m| absolute(m, &member, Kind::Bool)),
                    description: Some((*tag).to_string()),
                    ..Default::default()
                };
                i.overrides.insert(name, o);
            }
        }
        blocks.push((i.name.clone(), circuit.block.clone()));
        objects.push(i);
        report.cip += 1;
    }

    let mut t = Template::new(CIP, EquipmentLevel::EquipmentModule).derive_from(PHASE);
    t.description = "CIP circuit of a unit: cleaning by a CIP station".into();
    for s in CIRCUIT_DATA.iter().chain(STATION_DATA) {
        let mut a = template_attribute(s);
        a.io = patterns.get(s.name).cloned();
        match s.name {
            "C" => a.operate = Some(command()),
            "Program" => a = choice(a),
            _ => {}
        }
        t = t.attr(a);
    }
    // A circuit has no amount.
    let mut amount = attribute("RemAmount", Kind::Real);
    amount.description = "Not used".into();
    t = t.attr(amount).attr(reason_attribute());
    for a in condition_attributes(&objects, CIP) {
        t = t.attr(a);
    }
    for n in 1..=most_machines {
        let (sel, en) = machine_names(n);
        t = t
            .attr(choice(attribute(&sel, Kind::Bool)))
            .attr(attribute(&en, Kind::Bool));
    }
    conv.templates.push(t);
    conv.instances.extend(objects);
    step_texts(&c.circuits, &blocks, steps);
}
