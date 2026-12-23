//! Phases, recipe and conditions of production units, on top of [`crate::units`].
//!
//! [`extend`] adds to a [`Conversion`]:
//!
//! * one `TP_Fase` object per phase of every line and production unit, named
//!   `<unit>_<phase>` and placed under the unit (`WW200500_Prod`, `WW200500_Hiber`);
//! * the template `TP_Unit`, derived from `TP_Lijn`, for units that have a recipe DB
//!   `<unit>_Recipes`: running and queued recipe, material, amounts and planned tanks;
//! * attributes `IL1`, `IL2`, ... (interlocks) and `RF1`, ... (running faults) on phases
//!   and transfers, for the conditions the program uses. The description of the attribute
//!   is the text of the condition, see [`conditions`];
//! * the step texts, from the comments of the step bits (`Prod_Step103 : BOOL; //Fill`);
//! * one `TP_CIP` object `<unit>_CIP` per CIP circuit of the unit, see [`cip`].

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use skipper_model::{
    Attribute, AttributeOverride, BatchBinding, EquipmentLevel, Instance, TagRole, Template,
};
use skipper_s7::S7Address;

use crate::awl::DbLayout;
use crate::units::{
    absolute, attribute, batch_binding, finish, io, members, most_common, offset, set_io, spec,
    Conversion, Kind, Options, Spec, LINE, XFER,
};

pub mod cip;
pub mod conditions;
use conditions::{Conditions, Path};

pub const UNIT: &str = "TP_Unit";
pub const PHASE: &str = "TP_Fase";
/// Scan group of the conditions: they can be read less often than process values.
pub const CONDITION_GROUP: &str = "conditions";
/// Scope of the condition texts by number in the step-text catalogue (`Reason`).
pub const TEXT_ID_SCOPE: &str = "TextID";

/// Members of `TP_Unit` in the unit DB, next to those of `TP_Lijn`.
const UNIT_DATA: &[Spec] = &[
    spec("NextWorkID", "NextWorkID", Kind::DInt).role(TagRole::Identity),
    spec("Allocated", "Allocated", Kind::DInt)
        .desc("0 = free, 1 = central UI, 2 = local, > 10 = batch id"),
    spec("Estat", "Estat", Kind::Int).desc("Equipment status"),
    spec("Cstat", "Cstat", Kind::Int).desc("Cleaned status"),
    spec("Sstat", "Sstat", Kind::Int).desc("Sterile status"),
    spec("RemainTimeCleaned", "RemainTimeCleaned", Kind::Real)
        .unit("h")
        .deadband(0.1)
        .desc("Time left before the cleaned status expires"),
    spec("ActualProductTime", "ActualProductTime", Kind::DInt)
        .unit("min")
        .desc("Time product has been in the unit"),
    spec("SumFault", "SumFault", Kind::Bool),
    spec("AnyPhaseRunning", "AnyPhaseRunning", Kind::Bool),
    spec("AnyPhaseHeld", "AnyPhaseHeld", Kind::Bool),
    spec("BatchIDQue", "Prod_BatchIDQue", Kind::DInt)
        .role(TagRole::Identity)
        .desc("Batch id of the queued batch"),
    spec("BatchQueued", "Prod_BatchQue", Kind::Bool).desc("There is a queued batch"),
    spec("BatchPause", "Prod_BatchPause", Kind::Bool)
        .desc("Queued batch is paused: it does not become the running batch"),
    spec("Target", "Prod_TargetAmount", Kind::Real).desc("Target amount, running batch"),
    spec("TargetQue", "Prod_TargetAmountQue", Kind::Real).desc("Target amount, queued batch"),
    spec("Actual", "Prod_ActAmount", Kind::Real)
        .deadband(50.0)
        .desc("Produced amount"),
    spec("Target2", "WheyCream_TargetAmount", Kind::Real)
        .desc("Target amount of the dosed product, running batch"),
    spec("Target2Que", "WheyCream_TargetAmountQ", Kind::Real)
        .desc("Target amount of the dosed product, queued batch"),
    spec("Actual2", "ProdCream_ActAmount", Kind::Real)
        .deadband(50.0)
        .desc("Produced amount of the second product"),
    spec("FillRatio", "Prod_FillRatio", Kind::Real)
        .unit("%")
        .deadband(1.0)
        .desc("Share of the unit that holds product"),
    spec("FaultStep", "Prod_MixProdFaultStepNo", Kind::Int)
        .desc("Step in which the product got mixed"),
    spec("SourceTank", "RunningOrder.Recipe.Source_Tank", Kind::Int)
        .desc("Planned source tank, running batch"),
    spec(
        "DestTank",
        "RunningOrder.Recipe.Destination_Tank",
        Kind::Int,
    )
    .desc("Planned destination tank, running batch"),
    spec("SourceTankQue", "QueuedOrder.Recipe.Source_Tank", Kind::Int)
        .desc("Planned source tank, queued batch"),
    spec(
        "DestTankQue",
        "QueuedOrder.Recipe.Destination_Tank",
        Kind::Int,
    )
    .desc("Planned destination tank, queued batch"),
];

/// Recipe copies in `<unit>_Recipes`: attribute suffix, member, which batch.
const RECIPES: &[(&str, &str, &str)] = &[
    ("", "ActiveRecipe", "running batch"),
    ("Que", "QueuedRecipe", "queued batch"),
    ("Que2", "Stack2Recipe", "batch after the queued one"),
];

/// Attributes of a phase; the member follows the phase prefix.
const PHASE_DATA: &[Spec] = &[
    spec("State", "_PL.Spare0", Kind::Word)
        .role(TagRole::State)
        .desc("512 Idle, 1152 Running, 2048 Complete, 4224 Held, 8192 Aborted, 16384 Stopped"),
    spec("StepNo", "_Seq.StepNo", Kind::Int).role(TagRole::State),
    spec("C", "_C", Kind::DInt)
        .plain()
        .desc("Phase command (CtrlID << 16 | operator id)"),
    spec("IL", "_HMI.IL", Kind::Bool).desc("Interlocked"),
    spec("RF", "_HMI.RF", Kind::Bool).desc("Running fault"),
    spec("RemTime", "_Seq.RemTime", Kind::Int)
        .plain()
        .unit("s")
        .desc("Time left in the step"),
    spec("RemAmount", "_Seq.RemAmount", Kind::Real)
        .plain()
        .desc("Amount left in the step"),
];

/// Known phase prefixes: English and Dutch name.
const NAMES: &[(&str, &str, &str)] = &[
    ("Prod", "Production", "Productie"),
    ("ProdCream", "Cream production", "Roomproductie"),
    ("ProdCirc", "Product circulation", "Productcirculatie"),
    ("ProdCh", "Product change", "Productwissel"),
    ("WCirc", "Water circulation", "Watercirculatie"),
    ("Ster", "Sterilisation", "Sterilisatie"),
    ("Hiber", "Hibernation", "Ruststand"),
    ("Cool", "Cooling", "Koelen"),
    ("PrTest", "Pressure test", "Druktest"),
    ("Maint", "Maintenance", "Onderhoud"),
    ("QA", "Quality check", "Kwaliteitscontrole"),
    ("Common", "Common", "Algemeen"),
];

/// Text of a step number, as `PUT /api/trend/steptext` takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepText {
    pub scope: String,
    pub step_no: i32,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub units: usize,
    pub phases: usize,
    /// CIP circuits of lines and units.
    pub cip: usize,
    /// Conditions with an address and a text.
    pub conditions: usize,
    /// Phases and transfers whose conditions are not in the sources.
    pub without_conditions: Vec<String>,
}

struct Layouts<'a> {
    by_name: HashMap<&'a str, HashMap<&'a str, &'a S7Address>>,
}

impl Layouts<'_> {
    fn address(&self, db: &str, member: &str, kind: Kind) -> Option<String> {
        absolute(self.by_name.get(db)?, member, kind)
    }
}

/// Conditions of one object: attribute name, address, text.
fn conditions(
    c: &Conditions,
    l: &Layouts,
    lists: (Option<&Path>, Option<&Path>),
) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (list, kind) in [(lists.0, "IL"), (lists.1, "RF")] {
        let Some(list) = list else { continue };
        for (n, text) in c.texts(list) {
            let member = format!("{}.{kind}[{n}].Value", list.1);
            if let Some(a) = l.address(&list.0, &member, Kind::Bool) {
                out.push((format!("{kind}{n}"), a, text.to_string()));
            }
        }
    }
    out
}

fn add_conditions(inst: &mut Instance, list: Vec<(String, String, String)>, r: &mut Report) {
    if list.is_empty() {
        r.without_conditions.push(inst.name.clone());
    }
    r.conditions += list.len();
    for (attr, address, text) in list {
        inst.overrides.insert(
            attr,
            AttributeOverride {
                io: Some(address),
                description: Some(text),
                ..Default::default()
            },
        );
    }
}

/// `IL1`..`ILn` and `RF1`..`RFn`: no address and no description on the template, both
/// come from the object. Without a description the condition is not in use.
fn condition_attributes(instances: &[Instance], template: &str) -> Vec<Attribute> {
    let highest = |kind: &str| {
        instances
            .iter()
            .filter(|i| i.template == template)
            .flat_map(|i| i.overrides.keys())
            .filter_map(|k| k.strip_prefix(kind)?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
    };
    ["IL", "RF"]
        .into_iter()
        .flat_map(|k| (1..=highest(k)).map(move |n| format!("{k}{n}")))
        .map(|name| {
            let mut a = attribute(&name, Kind::Bool);
            a.scan_group = Some(CONDITION_GROUP.into());
            a
        })
        .collect()
}

fn template_attribute(s: &Spec) -> Attribute {
    finish(
        attribute(s.name, s.kind),
        s.unit,
        s.role,
        s.historize,
        s.deadband,
        s.description,
    )
}

fn reason_attribute() -> Attribute {
    let mut a = attribute("Reason", Kind::Int)
        .role(TagRole::State)
        .historize();
    a.description = "Condition that last changed the state (text number)".into();
    a
}

/// Phase prefixes of a unit DB in the order of the DB: `X_C` with `X_PL` and `X_HMI`.
/// `X_Seq` is optional: a phase without steps has none.
fn phases_of(m: &HashMap<&str, &S7Address>) -> Vec<String> {
    let mut v: Vec<(u32, String)> = m
        .iter()
        .filter_map(|(k, a)| {
            let p = k.strip_suffix("_C").filter(|p| !p.contains('.'))?;
            (m.contains_key(format!("{p}_PL.Running").as_str())
                && m.contains_key(format!("{p}_HMI.IL").as_str()))
            .then(|| (a.start, p.to_string()))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, p)| p).collect()
}

/// A phase in the sources: DB name, prefix of its members, start of its command, DB number.
type Found = (String, String, u32, u16);

/// Address pattern of each attribute: its most common distance to the command.
fn patterns(specs: &[Spec], found: &[Found], l: &Layouts) -> BTreeMap<&'static str, String> {
    let mut patterns = BTreeMap::new();
    for s in specs {
        let of = |(db, p, start, _): &Found| {
            let a = l
                .by_name
                .get(db.as_str())?
                .get(format!("{p}{}", s.member).as_str())?;
            Some((a.start.checked_sub(*start)?, a.bit))
        };
        let Some(rel) = most_common(found.iter().filter_map(|f| of(f).map(|x| x.0))) else {
            continue;
        };
        let bit = found
            .iter()
            .filter_map(of)
            .find(|x| x.0 == rel)
            .map_or(0, |x| x.1);
        patterns.insert(
            s.name,
            io(s.kind, &offset("c", i64::from(rel)), bit, "{db}"),
        );
    }
    patterns
}

/// Give the object its own address where the pattern of the template does not fit.
/// `at` = DB name and prefix of the members.
fn place(
    i: &mut Instance,
    specs: &[Spec],
    patterns: &BTreeMap<&str, String>,
    at: (&str, &str),
    l: &Layouts,
) {
    for s in specs {
        let want = l.address(at.0, &format!("{}{}", at.1, s.member), s.kind);
        let templ = patterns
            .get(s.name)
            .and_then(|x| skipper_model::resolve::expand(x, &i.parameters).ok());
        if want != templ {
            set_io(i, s.name, want.unwrap_or_default());
        }
    }
}

/// `IL1`.., `RF1`.. and `Reason` of the phase whose command is `<prefix>_C`.
fn phase_conditions(
    i: &mut Instance,
    c: &Conditions,
    at: (&str, &str),
    l: &Layouts,
    report: &mut Report,
) {
    let lists = c.of_phase(at.0, &format!("{}_C", at.1));
    let reason = lists
        .1
        .and_then(|(db, list)| l.address(db, &format!("{list}.Header.EvInfoCause"), Kind::Int));
    if let Some(a) = reason {
        set_io(i, "Reason", a);
    }
    add_conditions(i, conditions(c, l, lists), report);
}

/// `Prod_Step103` -> 103.
fn step_number(path: &str, phase: &str) -> Option<i32> {
    path.strip_prefix(phase)?
        .strip_prefix("_Step")?
        .parse()
        .ok()
}

pub fn extend(
    conv: &mut Conversion,
    dbs: &[DbLayout],
    c: &Conditions,
    opts: &Options,
) -> (Report, Vec<StepText>) {
    let mut report = Report::default();
    let mut steps = Vec::new();
    let l = Layouts {
        by_name: dbs.iter().map(|d| (d.name.as_str(), members(d))).collect(),
    };
    let layout: HashMap<&str, &DbLayout> = dbs.iter().map(|d| (d.name.as_str(), d)).collect();

    // Conditions of the transfers.
    for x in conv.instances.iter_mut().filter(|i| i.template == XFER) {
        let Some(holder) = x.parent.clone() else {
            continue;
        };
        let Some((from, to)) = x.name.strip_suffix("_Xfer").and_then(|n| n.split_once('_')) else {
            continue;
        };
        let member = if from == holder {
            format!("{to}_XferIn.C")
        } else {
            format!("{from}_XferOut.C")
        };
        let found = conditions(c, &l, c.of_phase(&holder, &member));
        add_conditions(x, found, &mut report);
    }

    // Phases, with their start in the unit DB.
    let units: Vec<String> = conv
        .instances
        .iter()
        .filter(|i| i.template == LINE)
        .map(|i| i.name.clone())
        .collect();
    let mut found: Vec<Found> = Vec::new();
    for u in &units {
        let Some((db, m)) = layout.get(u.as_str()).zip(l.by_name.get(u.as_str())) else {
            continue;
        };
        let Some(num) = db.number else { continue };
        for p in phases_of(m) {
            if let Some(a) = m.get(format!("{p}_C").as_str()) {
                found.push((u.clone(), p, a.start, num));
            }
        }
    }
    let patterns = patterns(PHASE_DATA, &found, &l);
    let mut phases = Vec::new();
    for (u, p, start, num) in &found {
        let mut i = Instance::new(format!("{u}_{p}"), PHASE)
            .on_device(&opts.device)
            .in_parent(u.clone())
            .param("db", num)
            .param("c", start);
        match NAMES.iter().find(|n| n.0 == p) {
            Some((_, en, nl)) => {
                i.description = (*en).into();
                i.description_i18n.insert("nl".into(), (*nl).into());
            }
            None => i.description = p.clone(),
        }
        place(&mut i, PHASE_DATA, &patterns, (u, p), &l);
        phase_conditions(&mut i, c, (u, p), &l, &mut report);
        for m in layout.get(u.as_str()).map_or(&[][..], |d| &d.members) {
            let Some(step_no) = step_number(&m.path, p) else {
                continue;
            };
            if m.comment.trim().is_empty() {
                continue;
            }
            // The unit shows the step of its production phase as Prod_StepNo.
            let unit = (p == "Prod").then(|| u.clone());
            for scope in [Some(i.name.clone()), unit].into_iter().flatten() {
                steps.push(StepText {
                    scope,
                    step_no,
                    text: m.comment.trim().to_string(),
                });
            }
        }
        phases.push(i);
        report.phases += 1;
    }

    // Units with recipes.
    for i in conv.instances.iter_mut().filter(|i| i.template == LINE) {
        let recipes = format!("{}_Recipes", i.name);
        let Some(m) = l.by_name.get(recipes.as_str()) else {
            continue;
        };
        i.template = UNIT.into();
        for s in UNIT_DATA {
            if let Some(a) = l.address(&i.name, s.member, s.kind) {
                set_io(i, s.name, a);
            }
        }
        for (suffix, member, _) in RECIPES {
            if let Some(a) = absolute(m, &format!("{member}.RecipeNr"), Kind::Int) {
                set_io(i, &format!("Recipe{suffix}"), a);
            }
            // One material (`MaterialID`) or one per product (`MaterialID_<product>`).
            let prefix = format!("{member}.MaterialID");
            let mut mats: Vec<(u32, &str)> = m
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix))
                .map(|(k, a)| (a.start, *k))
                .collect();
            mats.sort_unstable();
            for (n, (_, k)) in mats.iter().take(2).enumerate() {
                let name = if n == 0 { "Material" } else { "Material2" };
                if let Some(a) = absolute(m, k, Kind::DInt) {
                    set_io(i, &format!("{name}{suffix}"), a);
                }
            }
        }
        report.units += 1;
    }

    // Templates.
    if report.units > 0 {
        let mut t = Template::new(UNIT, EquipmentLevel::Unit).derive_from(LINE);
        t.description = "Production unit with recipes and a batch queue (unit DB)".into();
        t.batch = Some(BatchBinding {
            recipe: Some("Recipe".into()),
            ..batch_binding()
        });
        for s in UNIT_DATA {
            t = t.attr(template_attribute(s));
        }
        for (suffix, _, which) in RECIPES {
            for (name, kind, what) in [
                ("Recipe", Kind::Int, "Recipe number"),
                ("Material", Kind::DInt, "Material"),
                ("Material2", Kind::DInt, "Material of the second product"),
            ] {
                let mut a = attribute(&format!("{name}{suffix}"), kind)
                    .role(TagRole::Identity)
                    .historize();
                a.description = format!("{what}, {which}");
                t = t.attr(a);
            }
        }
        conv.templates.push(t);
    }
    if !phases.is_empty() {
        let mut t = Template::new(PHASE, EquipmentLevel::EquipmentModule)
            .param("db")
            .param("c");
        t.description = "Phase of a unit".into();
        for s in PHASE_DATA {
            let mut a = template_attribute(s);
            a.io = patterns.get(s.name).cloned();
            t = t.attr(a);
        }
        t = t.attr(reason_attribute());
        for a in condition_attributes(&phases, PHASE) {
            t = t.attr(a);
        }
        conv.templates.push(t);
    }
    let of_xfers = condition_attributes(&conv.instances, XFER);
    if let Some(t) = conv.templates.iter_mut().find(|t| t.name == XFER) {
        t.attributes.extend(of_xfers);
    }
    conv.instances.extend(phases);
    cip::extend(conv, dbs, &l, c, opts, &mut report, &mut steps);
    if report.phases + report.cip > 0 {
        steps.extend(c.all_texts().into_iter().map(|(n, t)| StepText {
            scope: TEXT_ID_SCOPE.into(),
            step_no: n,
            text: t.to_string(),
        }));
    }
    (report, steps)
}
