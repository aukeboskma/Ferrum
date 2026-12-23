//! Skipper objects for a PLC program built from standard unit blocks.
//!
//! In these programs every tank (or truck bay) has a global DB named after its tag,
//! e.g. `"TA100100"` (DB 1201). Next to the unit data it holds, per phase, a command
//! DINT `<phase>_C`, the phase logic status `<phase>_PL` (`_STD_PLI_Stat`), the UI
//! status `<phase>_HMI` (`_STD_PhaseHMIStatus`) and, for phases with a sequence,
//! `<phase>_Seq` (`_STD_SeqType` with `StepNo`). For every line it is connected to,
//! the tank DB also holds the status of the transfer phase as a struct of UDT
//! `"_USR_Xfer"`: `<line>_XferIn` (tank -> line) or `<line>_XferOut` (line -> tank).
//! Other units (WW units, some lines) can hold the same structs for their own lines.
//! The transfer itself is an FB named `<from>_<to>_Xfer`; Skipper uses the same name.
//!
//! [`convert`] turns the DB layouts calculated from the AWL source into three
//! templates (`TP_Tank`, `TP_Lijn`, `TP_Xfer`) and one instance per tank, line and
//! transfer, ready for `skipper import`. Addresses come from the layout; where a DB
//! deviates from the template's pattern the instance gets an I/O override, and members
//! a DB does not have are disconnected (override with an empty address).
//!
//! The phase status is read as one WORD over `_STD_PLI_Stat`. Only one state bit is set
//! at a time (plus `Oper` in Running and Held), so the word is an enumeration:
//! see [`PHASE_STATES`].

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use skipper_core::DataType;
use skipper_model::{
    Attribute, AttributeOverride, BatchBinding, EquipmentLevel, Instance, TagRole, Template,
};
use skipper_s7::S7Address;

use crate::awl::DbLayout;
use crate::commands;
use crate::symbols::{Symbol, Target};

pub const TANK: &str = "TP_Tank";
pub const LINE: &str = "TP_Lijn";
pub const XFER: &str = "TP_Xfer";

/// Value of the phase status word (`_STD_PLI_Stat` read as WORD) per state.
pub const PHASE_STATES: [(i64, &str); 6] = [
    (512, "Idle"),
    (1152, "Running"),
    (2048, "Complete"),
    (4224, "Held"),
    (8192, "Aborted"),
    (16384, "Stopped"),
];

/// How an attribute is read from the PLC.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Bool,
    Int,
    DInt,
    Real,
    /// A 16-bit status word over the struct that starts at the member.
    Word,
}

impl Kind {
    pub(crate) fn data_type(self) -> DataType {
        match self {
            Kind::Bool => DataType::Bool,
            Kind::Int | Kind::Word => DataType::Int,
            Kind::DInt => DataType::DInt,
            Kind::Real => DataType::Real,
        }
    }
    pub(crate) fn letter(self) -> &'static str {
        match self {
            Kind::Bool => "X",
            Kind::Int | Kind::Word => "W",
            Kind::DInt | Kind::Real => "D",
        }
    }
}

/// One attribute: name, member path in the DB, kind, unit, role, historize, deadband.
pub(crate) struct Spec {
    pub(crate) name: &'static str,
    pub(crate) member: &'static str,
    pub(crate) kind: Kind,
    pub(crate) unit: &'static str,
    pub(crate) role: Option<TagRole>,
    pub(crate) historize: bool,
    pub(crate) deadband: Option<f64>,
    pub(crate) description: &'static str,
}

pub(crate) const fn spec(name: &'static str, member: &'static str, kind: Kind) -> Spec {
    Spec {
        name,
        member,
        kind,
        unit: "",
        role: None,
        historize: true,
        deadband: None,
        description: "",
    }
}

impl Spec {
    pub(crate) const fn unit(mut self, u: &'static str) -> Self {
        self.unit = u;
        self
    }
    pub(crate) const fn role(mut self, r: TagRole) -> Self {
        self.role = Some(r);
        self
    }
    pub(crate) const fn deadband(mut self, d: f64) -> Self {
        self.deadband = Some(d);
        self
    }
    pub(crate) const fn plain(mut self) -> Self {
        self.historize = false;
        self
    }
    pub(crate) const fn desc(mut self, d: &'static str) -> Self {
        self.description = d;
        self
    }
}

/// Unit data of a tank DB (same member names as in the PLC).
const TANK_UNIT: &[Spec] = &[
    spec("Level", "Level", Kind::Real)
        .unit("%")
        .deadband(0.5)
        .role(TagRole::Analog)
        .desc("Tank level"),
    spec("Temp", "Temp", Kind::Real)
        .unit("°C")
        .deadband(0.2)
        .role(TagRole::Analog),
    spec("Weight", "Weight", Kind::Real)
        .unit("kg")
        .deadband(50.0)
        .role(TagRole::Analog),
    spec("Volume", "Volume", Kind::Real)
        .unit("l")
        .deadband(50.0)
        .role(TagRole::Analog),
    spec("MaterialID", "MaterialID", Kind::DInt).role(TagRole::Identity),
    spec("WorkID", "WorkID", Kind::DInt).role(TagRole::Identity),
    spec("BatchID", "BatchID", Kind::DInt).role(TagRole::Identity),
    spec("Allocated", "Allocated", Kind::DInt)
        .desc("0 = free, 1 = central UI, 2 = local, > 10 = batch id"),
    spec("Estat", "Estat", Kind::Int).desc("Equipment status"),
    spec("Cstat", "Cstat", Kind::Int).desc("Cleaned status"),
    spec("LowLevel", "LowLevel", Kind::Bool).desc("LTL"),
    spec("HighLevel", "HighLevel", Kind::Bool).desc("LTH"),
    spec("Full", "Full", Kind::Bool).desc("LSHH"),
    spec("Empty", "Empty", Kind::Bool).desc("LSLL"),
    spec("ManwayOpen", "ManwayOpen", Kind::Bool),
    spec("SumFault", "SumFault", Kind::Bool),
    spec("AnyPhaseRunning", "AnyPhaseRunning", Kind::Bool),
    spec("AnyPhaseHeld", "AnyPhaseHeld", Kind::Bool),
    spec("CIP_Tank", "CIP_Tank", Kind::Bool),
    // Unit timers (M_UnitTimer): the clean timer counts down in minutes and is shown in
    // hours; the product time counts up in minutes (Par_Type_Day false in PLC1).
    spec("RemainTimeCleaned", "RemainTimeCleaned", Kind::Real)
        .unit("h")
        .deadband(0.1)
        .desc("Time left before the cleaned status expires"),
    spec("ActualProductTime", "ActualProductTime", Kind::DInt)
        .unit("min")
        .desc("Time product has been in the tank"),
    spec("CleanedTimeWarning", "CleanedTimeWarning", Kind::Bool)
        .desc("Cleaned time almost elapsed"),
    spec("ProductTimeWarning", "ProductTimeWarning", Kind::Bool)
        .desc("Maximum product time almost reached"),
    spec("ProductTimeFault", "ProductTimeFault", Kind::Bool).desc("Maximum product time reached"),
];

/// Phases of a tank DB that get attributes, with their template parameter.
const TANK_PHASES: &[(&str, &str)] = &[("Fill", "fill"), ("Empt", "empt"), ("Agit", "agit")];

/// Per phase (`{p}` = phase prefix). The member is relative to the phase.
const PHASE: &[(&str, &str, Kind, Option<TagRole>, bool)] = &[
    ("State", "PL.Spare0", Kind::Word, Some(TagRole::State), true),
    (
        "StepNo",
        "Seq.StepNo",
        Kind::Int,
        Some(TagRole::State),
        true,
    ),
    ("C", "C", Kind::DInt, None, false),
    ("IL", "HMI.IL", Kind::Bool, None, true),
    ("RF", "HMI.RF", Kind::Bool, None, true),
];

/// Members of a line DB (layout only known when the DB is in the AWL source).
const LINE_UNIT: &[Spec] = &[
    spec("Prod_State", "Prod_PL.Spare0", Kind::Word).role(TagRole::State),
    spec("Prod_StepNo", "Prod_Seq.StepNo", Kind::Int).role(TagRole::State),
    spec("Prod_C", "Prod_C", Kind::DInt).plain(),
    spec("Prod_IL", "Prod_HMI.IL", Kind::Bool),
    spec("Prod_RF", "Prod_HMI.RF", Kind::Bool),
    spec("MaterialID", "MaterialID", Kind::DInt).role(TagRole::Identity),
    spec("WorkID", "WorkID", Kind::DInt).role(TagRole::Identity),
    spec("BatchID", "BatchID", Kind::DInt).role(TagRole::Identity),
];

/// The runtime records the batches and steps of every unit from these members.
pub(crate) fn batch_binding() -> BatchBinding {
    BatchBinding {
        batch_id: "BatchID".into(),
        step: "Prod_StepNo".into(),
        work_id: Some("WorkID".into()),
        product: Some("MaterialID".into()),
        recipe: None,
        recipe_version: None,
        held: None,
    }
}

/// `_USR_Xfer` (60 bytes): attribute, byte offset, bit, kind. Names follow the
/// built-in xfer symbols and faceplate (`Gevraagd`, `Actief`, `Storing`, `Volgorde`).
/// Attribute, byte offset in `_USR_Xfer`, bit, kind, role, description.
type XferAttr = (&'static str, u32, u8, Kind, Option<TagRole>, &'static str);

const XFER_ATTRS: &[XferAttr] = &[
    (
        "Status",
        4,
        0,
        Kind::Word,
        Some(TagRole::State),
        "Phase state (PL word)",
    ),
    ("Actief", 4, 2, Kind::Bool, None, "PL.Running"),
    ("Held", 4, 4, Kind::Bool, None, "PL.Held"),
    ("Gevraagd", 6, 1, Kind::Bool, None, "SL.Queued"),
    ("Geselecteerd", 6, 2, Kind::Bool, None, "SL.Selected"),
    ("Interlock", 11, 0, Kind::Bool, None, "HMI.IL"),
    ("RF", 11, 1, Kind::Bool, None, "HMI.RF (running fault)"),
    ("Volgorde", 12, 0, Kind::Int, None, "QueIndex"),
    (
        "VolgendeBatch",
        14,
        0,
        Kind::Bool,
        None,
        "QueQue: queued for the next batch",
    ),
    ("Storing", 14, 1, Kind::Bool, None, "SumFault"),
    ("Finalize", 14, 2, Kind::Bool, None, "Finalize"),
    ("Doel", 16, 0, Kind::Real, None, "TargetAmount"),
    ("Hoeveelheid", 20, 0, Kind::Real, None, "ActualAmount"),
    (
        "Gealloceerd",
        28,
        0,
        Kind::DInt,
        None,
        "Allocated (> 10 = batch id)",
    ),
    (
        "Acquired",
        32,
        0,
        Kind::DInt,
        None,
        "Acquired (0 = no, 1 = UI, > 10 = batch id)",
    ),
    (
        "Commando",
        0,
        0,
        Kind::DInt,
        None,
        "C: command (CtrlID << 16 | operator id)",
    ),
];

#[derive(Debug, Clone)]
pub struct Options {
    /// Device (PLC) the instances belong to.
    pub device: String,
    /// Optional area instance that becomes the parent of tanks and lines.
    pub area: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub tanks: usize,
    pub lines: usize,
    pub lines_with_layout: usize,
    pub xfers: usize,
    /// `_USR_Xfer` structs in a tank DB without an FB `<from>_<to>_Xfer` (spares, skipped).
    pub xfers_without_fb: Vec<String>,
    /// Lines referenced by a tank DB without a DB symbol (no line instance made).
    pub unknown_lines: Vec<String>,
    /// `instance.attribute` that the DB does not have (disconnected).
    pub disconnected: Vec<String>,
    /// Instances that got I/O overrides because their DB deviates from the template.
    pub overridden: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Conversion {
    pub templates: Vec<Template>,
    /// Filled by the caller when the PLC's address is known.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<skipper_model::Device>,
    pub instances: Vec<Instance>,
    /// Step and condition texts, see [`crate::unit_phases`]; loaded by the import in `/ide`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub step_texts: Vec<crate::unit_phases::StepText>,
    #[serde(skip)]
    pub report: Report,
}

pub(crate) fn is_tag(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 8
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..].iter().all(u8::is_ascii_digit)
}

pub(crate) fn io(kind: Kind, start: &str, bit: u8, db: &str) -> String {
    match kind {
        Kind::Bool => format!("DB{db}.DBX{start}.{bit}"),
        k => format!("DB{db}.DB{}{start}", k.letter()),
    }
}

pub(crate) fn offset(base: &str, rel: i64) -> String {
    match rel {
        0 => format!("{{{base}}}"),
        r if r > 0 => format!("{{{base}+{r}}}"),
        r => format!("{{{base}{r}}}"),
    }
}

pub(crate) fn attribute(name: &str, kind: Kind) -> Attribute {
    Attribute::new(name, kind.data_type())
}

pub(crate) fn finish(
    mut a: Attribute,
    unit: &str,
    role: Option<TagRole>,
    historize: bool,
    d: Option<f64>,
    desc: &str,
) -> Attribute {
    if !unit.is_empty() {
        a = a.unit(unit);
    }
    if let Some(r) = role {
        a = a.role(r);
    }
    if historize {
        a = a.historize();
    }
    if let Some(d) = d {
        a = a.deadband(d);
    }
    a.description = desc.to_string();
    // The command word of a phase: `<phase>_C`, or `C` when the phase is an object itself.
    if let Some(p) = a.name.strip_suffix('C') {
        if p.is_empty() || p.ends_with('_') {
            let command = commands::phase(&format!("{p}State"));
            a = a.simulated_command(command);
        }
    }
    a
}

/// Member path -> address, per DB.
pub(crate) fn members(db: &DbLayout) -> HashMap<&str, &S7Address> {
    db.members
        .iter()
        .map(|m| (m.path.as_str(), &m.address))
        .collect()
}

pub(crate) fn most_common(v: impl Iterator<Item = u32>) -> Option<u32> {
    let mut c: BTreeMap<u32, usize> = BTreeMap::new();
    for x in v {
        *c.entry(x).or_default() += 1;
    }
    c.into_iter()
        .max_by_key(|(k, n)| (*n, std::cmp::Reverse(*k)))
        .map(|(k, _)| k)
}

/// Absolute address of a member as an I/O pattern (`DB1201.DBD308`).
pub(crate) fn absolute(m: &HashMap<&str, &S7Address>, member: &str, kind: Kind) -> Option<String> {
    m.get(member)
        .map(|a| io(kind, &a.start.to_string(), a.bit, &a.db.to_string()))
}

pub(crate) fn set_io(inst: &mut Instance, attr: &str, io: String) {
    inst.overrides.insert(
        attr.to_string(),
        AttributeOverride {
            io: Some(io),
            ..Default::default()
        },
    );
}

/// Build templates and instances from DB layouts and the symbol table.
/// Adds a TP_Xfer for every `<line>_XferIn` / `<line>_XferOut` struct in `db`.
/// Returns how many were added.
fn scan_xfers(
    db: &DbLayout,
    num: u16,
    fbs: &std::collections::HashSet<String>,
    opts: &Options,
    xfers: &mut Vec<Instance>,
    lines_seen: &mut BTreeMap<String, ()>,
    report: &mut Report,
) -> usize {
    let mut added = 0;
    for mb in &db.members {
        let Some(rest) = mb.path.strip_suffix(".C") else {
            continue;
        };
        let Some((line, dir)) = rest.rsplit_once("_Xfer") else {
            continue;
        };
        if !is_tag(line) || !(dir == "In" || dir == "Out") {
            continue;
        }
        let name = if dir == "In" {
            format!("{}_{line}_Xfer", db.name)
        } else {
            format!("{line}_{}_Xfer", db.name)
        };
        // A struct without its FB is a spare: the transfer does not exist.
        if !fbs.is_empty() && !fbs.contains(&name) {
            report.xfers_without_fb.push(name);
            continue;
        }
        if xfers.iter().any(|x| x.name == name) {
            continue;
        }
        let mut x = Instance::new(name, XFER)
            .on_device(&opts.device)
            .in_parent(db.name.clone())
            .param("db", num)
            .param("byte", mb.address.start);
        x.description = if dir == "In" {
            format!("{} -> {line}", db.name)
        } else {
            format!("{line} -> {}", db.name)
        };
        xfers.push(x);
        lines_seen.insert(line.to_string(), ());
        report.xfers += 1;
        added += 1;
    }
    added
}

pub fn convert(dbs: &[DbLayout], symbols: &[Symbol], opts: &Options) -> Conversion {
    let mut report = Report::default();
    let fbs: std::collections::HashSet<String> = symbols
        .iter()
        .filter(|s| matches!(s.target(), Target::Block { ref kind, .. } if kind == "FB"))
        .map(|s| s.name.clone())
        .collect();
    let db_numbers: BTreeMap<&str, u16> = symbols
        .iter()
        .filter_map(|s| match s.target() {
            Target::Block { kind, number } if kind == "DB" && is_tag(&s.name) => {
                Some((s.name.as_str(), number))
            }
            _ => None,
        })
        .collect();

    // Tanks: tag-named DBs with a fill or empty phase.
    let tanks: Vec<(&DbLayout, HashMap<&str, &S7Address>)> = dbs
        .iter()
        .filter(|d| d.number.is_some() && is_tag(&d.name))
        .map(|d| (d, members(d)))
        .filter(|(_, m)| m.contains_key("Fill_C") || m.contains_key("Empt_C"))
        .collect();

    // Tank template: unit offsets of the most common layout, phases relative to `<p>_C`.
    let mut tank = Template::new(TANK, EquipmentLevel::Unit).param("db");
    tank.description = "Tank or truck bay (unit DB)".into();
    let mut tank_patterns: Vec<(&'static str, Option<String>, Kind, &'static str)> = Vec::new();
    for s in TANK_UNIT {
        let start = most_common(
            tanks
                .iter()
                .filter_map(|(_, m)| m.get(s.member).map(|a| a.start)),
        );
        let bit = tanks.iter().find_map(|(_, m)| {
            m.get(s.member)
                .filter(|a| Some(a.start) == start)
                .map(|a| a.bit)
        });
        let pattern = start.map(|st| io(s.kind, &st.to_string(), bit.unwrap_or(0), "{db}"));
        let mut a = attribute(s.name, s.kind);
        if let Some(p) = &pattern {
            a = a.io(p.clone());
        }
        tank = tank.attr(finish(
            a,
            s.unit,
            s.role,
            s.historize,
            s.deadband,
            s.description,
        ));
        tank_patterns.push((s.name, pattern, s.kind, s.member));
    }
    let mut phase_rel: Vec<(String, String, Kind, String, String)> = Vec::new();
    for (p, param) in TANK_PHASES {
        tank = tank.param(*param);
        for (suffix, member, kind, role, hist) in PHASE {
            let full = format!("{p}_{member}");
            let rel = most_common(tanks.iter().filter_map(|(_, m)| {
                let base = m.get(format!("{p}_C").as_str())?.start;
                Some(m.get(full.as_str())?.start - base)
            }));
            let name = format!("{p}_{suffix}");
            let bit = tanks
                .iter()
                .find_map(|(_, m)| m.get(full.as_str()).map(|a| a.bit))
                .unwrap_or(0);
            let pattern = rel.map(|r| io(*kind, &offset(param, i64::from(r)), bit, "{db}"));
            let mut a = attribute(&name, *kind);
            if let Some(pt) = &pattern {
                a = a.io(pt.clone());
            }
            let desc = match *suffix {
                "State" => "Phase state: 512 Idle, 1152 Running, 2048 Complete, 4224 Held, 8192 Aborted, 16384 Stopped",
                "C" => "Phase command (CtrlID << 16 | operator id)",
                _ => "",
            };
            tank = tank.attr(finish(a, "", *role, *hist, None, desc));
            phase_rel.push((
                name,
                full,
                *kind,
                param.to_string(),
                pattern.unwrap_or_default(),
            ));
        }
    }

    let mut instances = Vec::new();
    if let Some(area) = &opts.area {
        instances.push(Instance::new(area.clone(), "Area"));
    }
    let mut xfers = Vec::new();
    let mut lines_seen: BTreeMap<String, ()> = BTreeMap::new();
    for (db, m) in &tanks {
        let Some(num) = db.number else { continue };
        let mut inst = Instance::new(db.name.clone(), TANK)
            .on_device(&opts.device)
            .param("db", num);
        inst.parent = opts.area.clone();
        let mut deviates = false;
        // Unit data: override where the address differs from the template.
        for (name, pattern, kind, member) in &tank_patterns {
            let want = absolute(m, member, *kind);
            let templ = pattern
                .as_ref()
                .map(|p| p.replace("{db}", &num.to_string()));
            match want {
                None => {
                    set_io(&mut inst, name, String::new());
                    report.disconnected.push(format!("{}.{name}", db.name));
                }
                Some(w) if Some(&w) != templ.as_ref() => {
                    set_io(&mut inst, name, w);
                    deviates = true;
                }
                _ => {}
            }
        }
        // Phases: base parameter, plus overrides where the phase is missing or differs.
        for (p, param) in TANK_PHASES {
            let base = m.get(format!("{p}_C").as_str()).map(|a| a.start);
            inst = inst.param(*param, base.unwrap_or(0));
            for (name, full, kind, _, pattern) in phase_rel.iter().filter(|r| r.3 == *param) {
                match (base, absolute(m, full, *kind)) {
                    (Some(b), Some(w)) => {
                        let mut params = BTreeMap::new();
                        params.insert(param.to_string(), b.to_string());
                        params.insert("db".to_string(), num.to_string());
                        let templ = skipper_model::resolve::expand(pattern, &params).ok();
                        if templ.as_deref() != Some(w.as_str()) {
                            set_io(&mut inst, name, w);
                            deviates = true;
                        }
                    }
                    _ => {
                        set_io(&mut inst, name, String::new());
                        if base.is_some() {
                            report.disconnected.push(format!("{}.{name}", db.name));
                        }
                    }
                }
            }
        }
        if deviates {
            report.overridden.push(db.name.clone());
        }
        instances.push(inst);
        report.tanks += 1;

        scan_xfers(
            db,
            num,
            &fbs,
            opts,
            &mut xfers,
            &mut lines_seen,
            &mut report,
        );
    }

    // Units that are not tanks (separators, WW units) can also hold `_USR_Xfer` structs
    // for the lines connected to them, e.g. `"WW200500".PL200100_XferIn`. Such a unit
    // is itself a line (TP_Lijn) for the tanks it is connected to.
    let tank_names: std::collections::HashSet<&str> =
        tanks.iter().map(|(d, _)| d.name.as_str()).collect();
    for db in dbs
        .iter()
        .filter(|d| is_tag(&d.name) && !tank_names.contains(d.name.as_str()))
    {
        let Some(num) = db.number else { continue };
        if scan_xfers(
            db,
            num,
            &fbs,
            opts,
            &mut xfers,
            &mut lines_seen,
            &mut report,
        ) > 0
        {
            lines_seen.insert(db.name.clone(), ());
        }
    }

    // Lines: every line a tank is connected to, with a DB symbol.
    let mut line = Template::new(LINE, EquipmentLevel::Unit).param("db");
    line.description = "Line or production unit (unit DB)".into();
    line.batch = Some(batch_binding());
    for s in LINE_UNIT {
        let a = attribute(s.name, s.kind);
        line = line.attr(finish(
            a,
            s.unit,
            s.role,
            s.historize,
            s.deadband,
            s.description,
        ));
    }
    let by_name: HashMap<&str, &DbLayout> = dbs.iter().map(|d| (d.name.as_str(), d)).collect();
    for l in lines_seen.keys() {
        let Some(num) = db_numbers.get(l.as_str()) else {
            report.unknown_lines.push(l.clone());
            continue;
        };
        let mut inst = Instance::new(l.clone(), LINE)
            .on_device(&opts.device)
            .param("db", num);
        inst.parent = opts.area.clone();
        if let Some(d) = by_name.get(l.as_str()) {
            let m = members(d);
            for s in LINE_UNIT {
                if let Some(w) = absolute(&m, s.member, s.kind) {
                    set_io(&mut inst, s.name, w);
                }
            }
            report.lines_with_layout += 1;
        }
        instances.push(inst);
        report.lines += 1;
    }
    instances.extend(xfers);

    let mut xfer = Template::new(XFER, EquipmentLevel::EquipmentModule)
        .param("db")
        .param("byte");
    xfer.description = "Transfer (struct of UDT _USR_Xfer in the tank DB)".into();
    for (name, off, bit, kind, role, desc) in XFER_ATTRS {
        let mut a =
            attribute(name, *kind).io(io(*kind, &offset("byte", i64::from(*off)), *bit, "{db}"));
        if *name == "Commando" {
            a = a.simulated_command(commands::transfer("Status"));
        }
        let hist = !matches!(*name, "Commando" | "Doel");
        xfer = xfer.attr(finish(a, "", *role, hist, None, desc));
    }

    let mut templates = vec![tank, line, xfer];
    if opts.area.is_some() {
        templates.insert(0, Template::new("Area", EquipmentLevel::Area));
    }
    Conversion {
        templates,
        devices: Vec::new(),
        instances,
        step_texts: Vec::new(),
        report,
    }
}
