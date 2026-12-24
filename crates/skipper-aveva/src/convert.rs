//! From a Galaxy dump to Skipper templates, instances and PLCs.
//!
//! Per AVEVA template, all its instances are looked at together. For every property
//! (I/O address, historisation, deadband, unit, description, scan group, alarms) the
//! value most instances share goes on the Skipper template, and instances that differ get
//! an override. I/O addresses inside one DB become a pattern such as
//! `DB{db}.DBD{base+4}`, where `db` is the DB most attributes of the instance use and
//! `base` the lowest byte offset in it, so a regular layout gives a clean template
//! with two parameters per instance.

use crate::dump::{Dump, Row, Section};
use crate::item::{self, IoRef, Source};
use serde::{Deserialize, Serialize};
use skipper_core::alarm::{AlarmDef, Condition, DEFAULT_PRIORITY, MAX_PRIORITY};
use skipper_core::DataType;
use skipper_model::{
    Access, Attribute, AttributeOverride, Device, DeviceKind, EquipmentLevel, Instance, Template,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Choices made in the import screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// AVEVA DI object (PLC connection) -> Skipper PLC. Unmapped DI objects become a
    /// Skipper PLC with the same (cleaned) name.
    pub devices: BTreeMap<String, DeviceMap>,
    /// PLC for I/O references without a DI object (plain `DB10,REAL4`).
    pub default_device: Option<String>,
    /// Write names in the plant convention: `YV_110311` / `YV-110311` -> `YV110311`.
    pub normalize_names: bool,
    /// AVEVA template -> Skipper template name (default: the name without `$`).
    pub template_names: BTreeMap<String, String>,
    /// Skipper template -> ISA-88/95 level (default: derived from the containment).
    pub levels: BTreeMap<String, EquipmentLevel>,
    /// AVEVA templates to leave out.
    pub skip: BTreeSet<String>,
    /// Create Area objects that instances refer to but that are not in the dump.
    pub create_missing_areas: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            devices: BTreeMap::new(),
            default_device: None,
            normalize_names: true,
            template_names: BTreeMap::new(),
            levels: BTreeMap::new(),
            skip: BTreeSet::new(),
            create_missing_areas: true,
        }
    }
}

/// Where a DI object's I/O goes in Skipper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceMap {
    /// Skipper PLC name (existing or new).
    pub name: String,
    /// IP address: when set, the PLC is created (or its address updated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default)]
    pub rack: u8,
    #[serde(default = "default_slot")]
    pub slot: u8,
}

fn default_slot() -> u8 {
    2
}

/// Result: objects ready to save, plus what the engineer should know about them.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Conversion {
    pub templates: Vec<Template>,
    pub instances: Vec<Instance>,
    pub devices: Vec<Device>,
    pub report: Report,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub templates: Vec<TemplateReport>,
    pub di_objects: Vec<DiObject>,
    /// AVEVA name -> Skipper name, for every object whose name changed.
    pub renamed: Vec<Rename>,
    /// Names that follow the plant convention (2-4 letters + 6 digits).
    pub tag_convention_ok: usize,
    /// Names that do not (first 100).
    pub tag_convention_other: Vec<String>,
    pub tag_convention_other_count: usize,
    /// Area objects created because instances refer to them.
    pub created_areas: Vec<String>,
    /// Contained objects (`Container` set); named `<container>_<contained name>` in AVEVA,
    /// so they are not counted against the tag convention.
    pub contained: usize,
    /// Containers objects refer to that are not in the dump (with how many objects).
    pub missing_containers: Vec<(String, usize)>,
    /// AVEVA templates with exactly the same attributes, that could be one Skipper template.
    pub merge_suggestions: Vec<MergeSuggestion>,
    /// DI objects that look like several connections to one PLC (`PLC1_Slow1`,
    /// `PLC1_Slow3`): map them to one Skipper PLC.
    pub same_plc: Vec<MergeSuggestion>,
    /// Step texts found in string arrays (`StepNum_Steps`); scope is a Skipper template
    /// or, where an instance has other texts, that instance.
    pub step_texts: Vec<StepTextHint>,
    /// Templates in the export tool's templates file that have no instances: the dump
    /// cannot rebuild them (create one instance in AVEVA, or build them in Skipper).
    pub templates_without_instances: Vec<String>,
    /// Tables that SQL data objects write to (see [`connections`]).
    pub sql_tables: Vec<connections::SqlTable>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct StepTextHint {
    pub scope: String,
    /// The AVEVA attribute it came from.
    pub attribute: String,
    pub step_no: i32,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TemplateReport {
    /// AVEVA template(s), comma separated.
    pub aveva: String,
    /// The AVEVA templates merged into this Skipper template (usually one).
    pub members: Vec<String>,
    /// Skipper template(s) made from it (area templates can split by level).
    pub skipper: String,
    pub level: Option<EquipmentLevel>,
    pub instances: usize,
    pub attributes: usize,
    /// Whether I/O became an address pattern with `db` / `base` parameters.
    pub io_pattern: bool,
    pub io_attributes: usize,
    /// Attribute overrides on instances (values that differ from the template).
    pub overrides: usize,
    pub alarms: usize,
    pub historized: usize,
    /// Scripts are QuickScript in AVEVA and Python in Skipper: listed, not converted.
    pub scripts: Vec<ScriptInfo>,
    /// Scripts whose code the dump does not contain (locked in a parent template).
    pub scripts_without_code: Vec<String>,
    /// Scripts whose code came from the templates file of the export tool.
    pub scripts_from_templates: usize,
    /// String arrays that were read as step texts (see [`Report::step_texts`]).
    pub step_text_arrays: Vec<String>,
    /// Number of DBs in the address pattern (`db`/`base`, `db2`/`base2`, ...).
    pub db_groups: usize,
    /// Attributes without a PLC address (memory or script attributes).
    pub memory_attributes: usize,
    /// Settings Skipper does not have, with how often they are used.
    pub notes: Vec<String>,
    /// Attributes left out, with the reason.
    pub skipped_attributes: Vec<String>,
    /// Columns nothing was done with.
    pub unmapped_columns: Vec<String>,
    /// References to other objects (`me.X`) in I/O fields, which Skipper does not follow.
    pub references: usize,
    /// Attributes whose input and output differ (separate feedback): only the input is used.
    pub separate_feedback: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScriptInfo {
    pub name: String,
    pub trigger: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DiObject {
    pub name: String,
    /// Skipper PLC it maps to.
    pub device: String,
    pub scan_groups: Vec<String>,
    pub instances: usize,
    pub tags: usize,
    /// The DI object itself is in the dump (see [`connections`]).
    pub in_dump: bool,
    /// Redundant DI object: its primary and backup source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// Scan group -> update rate in ms, from the DI object in the dump.
    pub scan_rates: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MergeSuggestion {
    pub templates: Vec<String>,
    /// Proposed name of the common Skipper template.
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rename {
    pub from: String,
    pub to: String,
}

/// Name of the template made for Area objects that are not in the dump.
pub const AREA_TEMPLATE: &str = "Area";

const FIXED_COLUMNS: [&str; 17] = [
    "tagname",
    "aliasname",
    "iodevice",
    "area",
    "container",
    "containedname",
    "shortdesc",
    "udas",
    "extensions",
    "securitygroup",
    "executionrelatedobject",
    "executionrelativeorder",
    "hierarchicalname",
    "host",
    "codebase",
    "derivedfrom",
    "basedon",
];

/// Typed top-level columns that are object settings, not attributes.
const NOT_ATTRIBUTES: [&str; 4] = ["udas", "extensions", "cmddata", "userattrdata"];

/// Properties that make a name a script rather than an attribute.
const SCRIPT_PROPS: [&str; 11] = [
    "ExecuteText",
    "DeclarationsText",
    "Expression",
    "TriggerType",
    "StartupText",
    "ShutdownText",
    "OnScanText",
    "OffScanText",
    "ScriptExecutionGroup",
    "TriggerPeriod",
    "ExecuteTimeout.Limit",
];

/// Settings that only historised attributes have.
const HISTORY_PROPS: [&str; 9] = [
    "ValueDeadBand",
    "ForceStoragePeriod",
    "TrendHi",
    "TrendLo",
    "InterpolationType",
    "RolloverValue",
    "EnableSwingingDoor",
    "RateDeadBand",
    "HistoryEnabled",
];

/// DBs per object that get their own `db`/`base` parameters.
const MAX_DB_GROUPS: usize = 3;

/// Settings Skipper has no equivalent for. Most are defaults; [`Notes`] counts the ones
/// that are switched on.
const IGNORED_PROPS: [&str; 39] = [
    "HasStatistics",
    "AlarmShelveCmd",
    "Alarm.TimeDeadband",
    "AlarmSourceAttr",
    "DiffOutputDest",
    "OutputEveryScan",
    "Hist.DescAttrName",
    "SampleCount",
    "Category",
    "DataChangeDeadband",
    "LevelAlarmed",
    "ROCAlarmed",
    "DeviationAlarmed",
    "Bad.Alarmed",
    "AccessMode",
    "LogDataChangeEvent",
    "Input.DataType",
    "Output.DataType",
    "Output.DiffAddr",
    "ClampEnabled",
    "ConversionMode",
    "EngUnitsMax",
    "EngUnitsMin",
    "EngUnitsRangeMax",
    "EngUnitsRangeMin",
    "RawMax",
    "RawMin",
    "Deadband",
    "InvertValue",
    "Acked.OutputDest",
    "Acked.OutputEveryScan",
    "Acked.InvertValue",
    "UseOffOnMsg",
    "TrendHi.InputSource",
    "TrendLo.InputSource",
    "EngUnitsMax.EngUnits",
    "EngUnitsMin.EngUnits",
    "TrendHi.Deadband",
    "TrendLo.Deadband",
];

/// Settings of an attribute that AVEVA can link to another attribute
/// (`EUValue.TrendHi.InputSource = me.MaxEU`).
const LINKED_SETTINGS: [&str; 6] = [
    "TrendHi",
    "TrendLo",
    "EngUnitsMax",
    "EngUnitsMin",
    "RawMax",
    "RawMin",
];

/// Counts of AVEVA settings that are in use but have no Skipper equivalent.
#[derive(Default)]
struct Notes {
    inverted: BTreeSet<String>,
    other_alarms: BTreeSet<String>,
    ack_writeback: usize,
    scaled: BTreeSet<String>,
    state_texts: BTreeSet<String>,
}

impl Notes {
    fn look(&mut self, cols: &Cols, row: &Row, a: &str) {
        let on = |p: &str| cols.find(a, &[p]).is_some_and(|i| truthy(row.get(Some(i))));
        if on("InvertValue") {
            self.inverted.insert(a.to_string());
        }
        if on("ROCAlarmed") || on("DeviationAlarmed") || on("Bad.Alarmed") {
            self.other_alarms.insert(a.to_string());
        }
        if matches!(
            item::parse_source(cols.get(row, a, &["Acked.OutputDest"])),
            Source::Io(_)
        ) {
            self.ack_writeback += 1;
        }
        let conv = cols.get(row, a, &["ConversionMode"]).to_ascii_lowercase();
        let raw = (
            number(cols.get(row, a, &["RawMin"])),
            number(cols.get(row, a, &["RawMax"])),
        );
        let eng = (
            number(cols.get(row, a, &["EngUnitsMin"])),
            number(cols.get(row, a, &["EngUnitsMax"])),
        );
        // Scaled when raw and engineering ranges differ (with a conversion mode or a raw range).
        if raw != eng && ((!conv.is_empty() && conv != "none") || raw.0.is_some()) {
            self.scaled.insert(a.to_string());
        }
        if on("UseOffOnMsg") {
            self.state_texts.insert(a.to_string());
        }
        for p in IGNORED_PROPS.iter().chain(["OnMsg", "OffMsg"].iter()) {
            cols.find(a, &[p]);
        }
    }

    fn into_lines(self) -> Vec<String> {
        let list = |s: &BTreeSet<String>| s.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
        let mut out = Vec::new();
        if !self.inverted.is_empty() {
            out.push(format!(
                "inverted value (not supported): {}",
                list(&self.inverted)
            ));
        }
        if !self.other_alarms.is_empty() {
            out.push(format!(
                "rate-of-change, deviation or bad-value alarms (not supported): {}",
                list(&self.other_alarms)
            ));
        }
        if self.ack_writeback > 0 {
            out.push(format!(
                "{} alarm acknowledge write-backs to the PLC (`Acked.OutputDest`) not imported",
                self.ack_writeback
            ));
        }
        if !self.scaled.is_empty() {
            out.push(format!(
                "raw to engineering scaling (not imported): {}",
                list(&self.scaled)
            ));
        }
        if !self.state_texts.is_empty() {
            out.push(format!(
                "on/off texts (not imported): {}",
                list(&self.state_texts)
            ));
        }
        out
    }
}

/// Group single-template results with the same attributes and propose a common name:
/// the part their names share once the leading tag is taken off (`PL123100xferIn`,
/// `TA120100xferOut` -> `xfer`).
fn merge_suggestions(sigs: &[(String, String, String)]) -> Vec<MergeSuggestion> {
    let mut by_sig: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (sig, aveva, skipper) in sigs {
        by_sig
            .entry(sig.as_str())
            .or_default()
            .push((aveva.as_str(), skipper.as_str()));
    }
    let mut out = Vec::new();
    for group in by_sig.values().filter(|g| g.len() > 1) {
        let last = |a: &str| a.rsplit('.').next().unwrap_or(a).to_string();
        let parent = |a: &str| {
            a.rsplit_once('.')
                .map(|(p, _)| clean_name(p))
                .unwrap_or_default()
        };
        let reduced: Vec<String> = group
            .iter()
            .map(|(a, _)| {
                let l = last(a);
                let letters = l.chars().take_while(|c| c.is_ascii_uppercase()).count();
                let digits = l[letters..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                if (2..=4).contains(&letters) && digits >= 4 && l.len() > letters + digits {
                    l[letters + digits..].to_string()
                } else {
                    l
                }
            })
            .collect();
        let prefix = reduced.iter().skip(1).fold(reduced[0].clone(), |acc, r| {
            acc.chars()
                .zip(r.chars())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect()
        });
        let core = if prefix.len() >= 3 {
            prefix
        } else {
            let joined = reduced
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join("_");
            if joined.len() <= 40 {
                joined
            } else {
                format!("{}_group", reduced[0])
            }
        };
        let p = parent(group[0].0);
        let name = clean_name(&if p.is_empty() {
            core
        } else {
            format!("{p}_{core}")
        });
        out.push(MergeSuggestion {
            templates: group.iter().map(|(a, _)| a.to_string()).collect(),
            name,
        });
    }
    out
}

/// Plant tag convention: 2-4 letters + 6 digits, no separator.
pub fn is_plant_tag(s: &str) -> bool {
    let letters = s.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let rest = &s[letters..];
    (2..=4).contains(&letters) && rest.len() == 6 && rest.chars().all(|c| c.is_ascii_digit())
}

/// `YV_110311`, `yv-110311`, `YV 110311` -> `YV110311`; other names are only cleaned
/// (characters Skipper does not allow become `_`).
pub fn normalize_name(s: &str) -> String {
    let t = s.trim();
    let letters = t.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    if (2..=4).contains(&letters) {
        let rest = t[letters..].trim_start_matches(['_', '-', ' ']);
        if rest.len() == 6 && rest.chars().all(|c| c.is_ascii_digit()) {
            return format!("{}{rest}", t[..letters].to_ascii_uppercase());
        }
    }
    clean_name(t)
}

/// Make a valid Skipper name: letters, digits, `_`, `-`, starting with a letter.
pub fn clean_name(s: &str) -> String {
    let mut out: String = s
        .trim()
        .trim_start_matches('$')
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        out.insert_str(0, "X_");
    }
    out
}

// ---------------------------------------------------------------- attribute model

/// What the `UDAs` / `Extensions` columns say about one attribute.
#[derive(Debug, Clone, Default)]
struct AttrDef {
    mx_type: Option<String>,
    is_array: bool,
    writeable: bool,
    operate: bool,
    extensions: BTreeSet<String>,
}

fn xml_attrs(text: &str) -> Vec<BTreeMap<String, String>> {
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return Vec::new();
    };
    doc.descendants()
        .filter(|n| n.is_element() && n.attribute("Name").is_some())
        .map(|n| {
            n.attributes()
                .map(|a| (a.name().to_string(), a.value().to_string()))
                .collect()
        })
        .collect()
}

fn read_defs(sec: &Section) -> BTreeMap<String, AttrDef> {
    let mut defs: BTreeMap<String, AttrDef> = BTreeMap::new();
    let (i_uda, i_ext) = (sec.col("UDAs"), sec.col("Extensions"));
    // All instances of one template carry the same definitions; a few rows suffice,
    // but instance-level UDAs exist too, so look at every distinct text once.
    let mut seen = BTreeSet::new();
    for row in &sec.rows {
        let u = row.get(i_uda);
        if !u.is_empty() && seen.insert(("u", u.to_string())) {
            for a in xml_attrs(u) {
                let name = a.get("Name").cloned().unwrap_or_default();
                let d = defs.entry(name).or_default();
                d.mx_type = a.get("DataType").cloned().or(d.mx_type.take());
                d.is_array |= a.get("IsArray").is_some_and(|v| truthy(v));
                if let Some(c) = a.get("Category") {
                    d.writeable |= c.to_ascii_lowercase().contains("writeable");
                }
                if let Some(s) = a.get("Security") {
                    let s = s.to_ascii_lowercase();
                    d.operate |= s.contains("operate") || s.contains("tune");
                }
            }
        }
        let e = row.get(i_ext);
        if !e.is_empty() && seen.insert(("e", e.to_string())) {
            for a in xml_attrs(e) {
                let (Some(name), Some(t)) = (a.get("Name"), a.get("ExtensionType")) else {
                    continue;
                };
                let d = defs.entry(name.clone()).or_default();
                d.extensions.insert(t.to_ascii_lowercase());
            }
        }
    }
    defs
}

const IO_IN: [&str; 2] = ["InputSource", "Input.InputSource"];
const IO_OUT: [&str; 2] = ["OutputDest", "Output.OutputDest"];
const LIMITS: [(&str, &str, bool); 4] = [
    ("HiHi", "HIHI", true),
    ("Hi", "HI", true),
    ("Lo", "LO", false),
    ("LoLo", "LOLO", false),
];

fn truthy(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "-1"
    )
}

fn number(s: &str) -> Option<f64> {
    let t = s.trim().replace(',', ".");
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// AVEVA alarm priority: the same scale, 1 (most urgent) to 999.
pub fn map_priority(p: f64) -> u16 {
    p.clamp(1.0, f64::from(MAX_PRIORITY)) as u16
}

fn mx_type(t: &str) -> Option<DataType> {
    Some(match t.to_ascii_lowercase().as_str() {
        "mxboolean" => DataType::Bool,
        "mxinteger" => DataType::DInt,
        "mxfloat" | "mxdouble" => DataType::Real,
        "mxstring" | "mxinternationalizedstring" => DataType::String(80),
        "mxbigstring" => DataType::String(254),
        "mxtime" => DataType::DateTime,
        "mxelapsedtime" => DataType::Time,
        _ => return None,
    })
}

/// Column lookup for one section, with bookkeeping of what was used.
struct Cols {
    index: HashMap<String, usize>,
    used: std::cell::RefCell<BTreeSet<usize>>,
}

impl Cols {
    fn new(sec: &Section) -> Self {
        let index = sec
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| (c.to_ascii_lowercase(), i))
            .collect();
        Self {
            index,
            used: Default::default(),
        }
    }

    /// Column `<attr>.<suffix>` for the first suffix that exists.
    fn find(&self, attr: &str, suffixes: &[&str]) -> Option<usize> {
        suffixes.iter().find_map(|s| {
            let i = *self
                .index
                .get(&format!("{attr}.{s}").to_ascii_lowercase())?;
            self.used.borrow_mut().insert(i);
            Some(i)
        })
    }

    /// Mark the top-level column `attr` (the attribute's value) as used.
    fn find_top(&self, attr: &str) {
        if let Some(i) = self.index.get(&attr.to_ascii_lowercase()) {
            self.used.borrow_mut().insert(*i);
        }
    }

    fn get<'r>(&self, row: &'r Row, attr: &str, suffixes: &[&str]) -> &'r str {
        row.get(self.find(attr, suffixes))
    }

    /// The top-level value of `attr` (marked as used).
    fn top<'r>(&self, row: &'r Row, attr: &str) -> &'r str {
        self.find_top(attr);
        row.get(self.index.get(&attr.to_ascii_lowercase()).copied())
    }
}

/// Per-instance values of one attribute.
#[derive(Debug, Clone, Default)]
struct Vals {
    io: Option<IoRef>,
    out_differs: bool,
    reference: bool,
    has_output: bool,
    /// The address is a bit of this attribute (`me.Status.03`).
    bit_of: Option<String>,
    historize: bool,
    deadband: Option<f64>,
    unit: Option<String>,
    description: Option<String>,
    alarms: Vec<AlarmDef>,
}

fn alarms_for(cols: &Cols, row: &Row, attr: &str, def: Option<&AttrDef>) -> Vec<AlarmDef> {
    let mut out = Vec::new();
    let ext = |k: &str| def.is_some_and(|d| d.extensions.iter().any(|e| e.contains(k)));
    let level_on = cols
        .find(attr, &["LevelAlarmed"])
        .map(|i| truthy(row.get(Some(i))));
    let level_db = number(cols.get(row, attr, &["LevelAlarmDeadband", "Level.Deadband"]));
    for (aveva, name, above) in LIMITS {
        let Some(limit) = number(cols.get(row, attr, &[&format!("{aveva}.Limit")])) else {
            continue;
        };
        let on = match cols.find(attr, &[&format!("{aveva}.Alarmed")]) {
            Some(i) => truthy(row.get(Some(i))),
            None => level_on.unwrap_or(true),
        };
        let prio = number(cols.get(
            row,
            attr,
            &[
                &format!("{aveva}.Priority"),
                &format!("{aveva}.AlarmPriority"),
            ],
        ));
        let msg = cols
            .get(
                row,
                attr,
                &[
                    &format!("{aveva}.Desc"),
                    &format!("{aveva}.Description"),
                    &format!("{aveva}.AlarmMessage"),
                    &format!("{aveva}.DescAttrName"),
                ],
            )
            .to_string();
        let db = number(cols.get(row, attr, &[&format!("{aveva}.Deadband")])).or(level_db);
        if !on {
            continue;
        }
        out.push(AlarmDef {
            name: name.into(),
            condition: if above {
                Condition::Above { limit }
            } else {
                Condition::Below { limit }
            },
            priority: prio.map(map_priority).unwrap_or(DEFAULT_PRIORITY),
            message: literal_text(&msg),
            message_i18n: Default::default(),
            deadband: db.unwrap_or(0.0).max(0.0),
        });
    }
    // Discrete (state) alarm.
    let alarmed_col = cols.find(attr, &["Alarmed", "State.Alarmed"]);
    // Without an `Alarmed` column, an alarm extension shows by its settings.
    let discrete = match alarmed_col {
        Some(i) => truthy(row.get(Some(i))),
        None => {
            ext("alarmextension")
                || cols
                    .find(attr, &["ActiveAlarmState", "State.ActiveAlarmState"])
                    .is_some()
                || cols
                    .get(row, attr, &["Category"])
                    .eq_ignore_ascii_case("discrete")
        }
    };
    if discrete && out.is_empty() {
        let state = cols.find(attr, &["ActiveAlarmState", "State.ActiveAlarmState"]);
        let want = state.map(|i| truthy(row.get(Some(i)))).unwrap_or(true);
        let prio = number(cols.get(row, attr, &["Priority", "State.Priority", "AlarmPriority"]));
        let msg = cols.get(
            row,
            attr,
            &[
                "DescAttrName",
                "Desc",
                "AlarmMessage",
                "State.Desc",
                "State.DescAttrName",
            ],
        );
        out.push(AlarmDef {
            name: "ALARM".into(),
            condition: Condition::Equals { value: want },
            priority: prio.map(map_priority).unwrap_or(DEFAULT_PRIORITY),
            message: literal_text(msg),
            message_i18n: Default::default(),
            deadband: 0.0,
        });
    }
    out
}

/// AVEVA alarm texts are often references (`me.ShortDesc`): keep only literal texts.
fn literal_text(s: &str) -> String {
    let t = s.trim();
    let is_ref = !t.contains(' ')
        && t.contains('.')
        && t.split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    if is_ref || t == "---" {
        String::new()
    } else {
        t.to_string()
    }
}

/// The value most items share (ties: the first seen), by a string key.
fn mode<'a, T: 'a>(
    items: impl Iterator<Item = &'a T>,
    key: impl Fn(&T) -> String,
) -> Option<&'a T> {
    let mut counts: HashMap<String, (usize, usize, &T)> = HashMap::new();
    for (n, it) in items.enumerate() {
        let e = counts.entry(key(it)).or_insert((0, n, it));
        e.0 += 1;
    }
    counts
        .into_values()
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
        .map(|(_, _, t)| t)
}

/// I/O of one instance attribute relative to the instance's `db` / `base`.
#[derive(Debug, Clone, PartialEq)]
enum IoShape {
    None,
    Rel {
        group: usize,
        size: char,
        rel: i64,
        bit: u8,
    },
    Abs(String),
}

impl IoShape {
    fn key(&self) -> String {
        format!("{self:?}")
    }

    fn pattern(&self) -> Option<String> {
        match self {
            IoShape::None => None,
            IoShape::Abs(s) => Some(s.clone()),
            IoShape::Rel {
                group,
                size,
                rel,
                bit,
            } => {
                let (db, b) = Self::param_names(*group);
                let base = match rel {
                    0 => format!("{{{b}}}"),
                    r if *r > 0 => format!("{{{b}+{r}}}"),
                    r => format!("{{{b}-{}}}", -r),
                };
                Some(if *size == 'X' {
                    format!("DB{{{db}}}.DBX{base}.{bit}")
                } else {
                    format!("DB{{{db}}}.DB{size}{base}")
                })
            }
        }
    }

    /// Parameter names of the n-th DB of an object: `db`/`base`, `db2`/`base2`, ...
    fn param_names(group: usize) -> (String, String) {
        match group {
            0 => ("db".into(), "base".into()),
            g => (format!("db{}", g + 1), format!("base{}", g + 1)),
        }
    }
}

// ---------------------------------------------------------------- conversion

struct RawInst<'a> {
    aveva_name: String,
    name: String,
    area: String,
    container: String,
    desc: String,
    row: &'a Row,
    section: usize,
}

/// Convert a parsed dump.
pub fn convert(dump: &Dump, opts: &Options) -> Conversion {
    let mut conv = Conversion::default();
    let rep = &mut conv.report;

    // 1. Names of all instances (also used for parents).
    let mut raw: Vec<RawInst> = Vec::new();
    for (si, sec) in dump.sections.iter().enumerate() {
        if opts.skip.contains(&sec.template) || connections::is_di(sec) {
            continue;
        }
        let (i_tag, i_area, i_cont, i_desc) = (
            sec.col("Tagname"),
            sec.col("Area"),
            sec.col("Container"),
            sec.col("ShortDesc"),
        );
        for row in &sec.rows {
            let aveva_name = row.get(i_tag).to_string();
            if aveva_name.is_empty() {
                rep.warnings
                    .push(format!("line {}: empty Tagname, row skipped", row.line));
                continue;
            }
            raw.push(RawInst {
                name: String::new(),
                aveva_name,
                area: row.get(i_area).to_string(),
                container: row.get(i_cont).to_string(),
                desc: row.get(i_desc).to_string(),
                row,
                section: si,
            });
        }
    }
    let mut names: HashMap<String, String> = HashMap::new();
    let mut taken: HashMap<String, String> = HashMap::new();
    let rename = |n: &str| {
        if opts.normalize_names {
            normalize_name(n)
        } else {
            clean_name(n)
        }
    };
    let mut assign = |aveva: &str, rep: &mut Report| -> String {
        if let Some(n) = names.get(aveva) {
            return n.clone();
        }
        let mut n = rename(aveva);
        if let Some(other) = taken.get(&n) {
            rep.warnings.push(format!(
                "`{aveva}` and `{other}` both become `{n}`; `{aveva}` keeps a cleaned name"
            ));
            n = clean_name(aveva);
            let mut k = 2;
            while taken.contains_key(&n) {
                n = format!("{}_{k}", clean_name(aveva));
                k += 1;
            }
        }
        taken.insert(n.clone(), aveva.to_string());
        names.insert(aveva.to_string(), n.clone());
        if n != aveva {
            rep.renamed.push(Rename {
                from: aveva.to_string(),
                to: n.clone(),
            });
        }
        n
    };
    for r in raw.iter_mut() {
        r.name = assign(&r.aveva_name, rep);
    }
    let in_dump: BTreeSet<String> = raw.iter().map(|r| r.aveva_name.clone()).collect();

    // 2. Areas: everything named in an Area column.
    let area_names: BTreeSet<String> = raw
        .iter()
        .filter(|r| !r.area.is_empty())
        .map(|r| r.area.clone())
        .collect();
    let mut missing_areas: Vec<String> = Vec::new();
    for a in &area_names {
        if !in_dump.contains(a) {
            if opts.create_missing_areas {
                missing_areas.push(a.clone());
            } else {
                rep.warnings.push(format!(
                    "area `{a}` is not in the dump: objects in it are placed at the top"
                ));
            }
        }
    }
    for a in &missing_areas {
        let n = assign(a, rep);
        rep.created_areas.push(n);
    }
    let known = |n: &str| in_dump.contains(n) || missing_areas.iter().any(|m| m == n);
    // The container when it is in the dump, else the area.
    let parent_of = |r: &RawInst| -> Option<String> {
        [&r.container, &r.area]
            .into_iter()
            .find(|p| !p.is_empty() && **p != r.aveva_name && known(p))
            .cloned()
    };
    let mut missing_containers: BTreeMap<String, usize> = BTreeMap::new();
    for r in &raw {
        if !r.container.is_empty() {
            rep.contained += 1;
            if !known(&r.container) {
                *missing_containers.entry(r.container.clone()).or_default() += 1;
            }
        }
    }
    rep.missing_containers = missing_containers.into_iter().collect();
    for (c, k) in &rep.missing_containers {
        rep.warnings.push(format!(
            "container `{c}` of {k} object(s) is not in the dump: they are placed in their area. Load the container's dump together with this one (several files at once)"
        ));
    }
    let contained_names: BTreeSet<String> = raw
        .iter()
        .filter(|r| !r.container.is_empty())
        .map(|r| r.name.clone())
        .collect();

    // Depth of areas (area in area) and containment height of objects.
    let by_name: HashMap<&str, &RawInst> = raw.iter().map(|r| (r.aveva_name.as_str(), r)).collect();
    let area_depth = |a: &str| -> usize {
        let mut d = 0;
        let mut cur = a.to_string();
        let mut guard = 0;
        while let Some(r) = by_name.get(cur.as_str()) {
            if r.area.is_empty() || r.area == cur || guard > 32 {
                break;
            }
            d += 1;
            cur = r.area.clone();
            guard += 1;
        }
        d
    };
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for r in &raw {
        if area_names.contains(&r.aveva_name) {
            continue;
        }
        if let Some(p) = parent_of(r) {
            if !area_names.contains(&p) {
                if let Some(pr) = by_name.get(p.as_str()) {
                    children
                        .entry(pr.aveva_name.as_str())
                        .or_default()
                        .push(r.aveva_name.as_str());
                }
            }
        }
    }
    fn height(n: &str, ch: &HashMap<&str, Vec<&str>>, guard: usize) -> usize {
        if guard > 16 {
            return 0;
        }
        ch.get(n)
            .map(|c| {
                1 + c
                    .iter()
                    .map(|k| height(k, ch, guard + 1))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0)
    }

    // 3. Area template for areas that are not in the dump.
    if !missing_areas.is_empty() {
        let mut t = Template::new(AREA_TEMPLATE, EquipmentLevel::Area);
        t.description = "Area from AVEVA (created by the import)".into();
        conv.templates.push(t);
        for a in &missing_areas {
            let mut i = Instance::new(names[a].clone(), AREA_TEMPLATE);
            i.description = a.clone();
            conv.instances.push(i);
        }
    }

    // 4. Per Skipper template: one AVEVA template, or several mapped to the same name.
    let area_levels = [
        EquipmentLevel::Area,
        EquipmentLevel::ProcessCell,
        EquipmentLevel::Unit,
    ];
    let obj_levels = [
        EquipmentLevel::ControlModule,
        EquipmentLevel::EquipmentModule,
        EquipmentLevel::Unit,
        EquipmentLevel::ProcessCell,
    ];
    let mut di: BTreeMap<String, DiObject> = BTreeMap::new();
    let di_defs = connections::di_objects(dump, opts);
    let mut group_names = connections::GroupNames::new(dump, &di_defs);
    let mut di_insts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (si, sec) in dump.sections.iter().enumerate() {
        if opts.skip.contains(&sec.template) || connections::is_di(sec) {
            continue;
        }
        let tname = opts
            .template_names
            .get(&sec.template)
            .cloned()
            .unwrap_or_else(|| clean_name(&sec.template));
        match groups.iter_mut().find(|(n, _)| *n == tname) {
            Some((_, v)) => v.push(si),
            None => groups.push((tname, vec![si])),
        }
    }
    let mut signatures: Vec<(String, String, String)> = Vec::new(); // (signature, aveva, skipper)
    for (tname, sec_ids) in &groups {
        let secs: Vec<&Section> = sec_ids.iter().map(|i| &dump.sections[*i]).collect();
        let all_cols: Vec<Cols> = secs.iter().map(|s| Cols::new(s)).collect();
        // (instance, index of its section in this group)
        let insts: Vec<(&RawInst, usize)> = raw
            .iter()
            .filter_map(|r| sec_ids.iter().position(|s| *s == r.section).map(|k| (r, k)))
            .collect();
        let members: Vec<String> = secs.iter().map(|s| s.template.clone()).collect();
        let mut tr = TemplateReport {
            aveva: members.join(", "),
            members: members.clone(),
            skipper: tname.clone(),
            instances: insts.len(),
            ..Default::default()
        };
        let mut defs: BTreeMap<String, AttrDef> = BTreeMap::new();
        for s in &secs {
            for (k, d) in read_defs(s) {
                defs.entry(k).or_insert(d);
            }
        }

        // Attribute names: definitions, typed top-level columns (`CMD(MxInteger)`:
        // the value of a UDA, also an inherited one) and anything with an I/O column.
        let mut script_names: BTreeSet<String> = defs
            .iter()
            .filter(|(_, d)| d.extensions.contains("scriptextension"))
            .map(|(n, _)| n.clone())
            .collect();
        let mut attr_names: BTreeSet<String> = defs
            .keys()
            .filter(|n| !script_names.contains(*n))
            .cloned()
            .collect();
        let mut col_types: BTreeMap<String, String> = BTreeMap::new();
        for s in &secs {
            for (i, c) in s.columns.iter().enumerate() {
                let lc = c.to_ascii_lowercase();
                if !c.contains('.')
                    && !FIXED_COLUMNS.contains(&lc.as_str())
                    && !NOT_ATTRIBUTES.contains(&lc.as_str())
                    && !c.starts_with("_AA_")
                {
                    if let Some(t) = s.types.get(i).cloned().flatten() {
                        attr_names.insert(c.clone());
                        if let Some(base) = t.strip_suffix("[]") {
                            let d = defs.entry(c.clone()).or_default();
                            d.is_array = true;
                            d.mx_type.get_or_insert_with(|| base.to_string());
                        }
                        col_types.entry(c.clone()).or_insert(t);
                    }
                }
                for suf in IO_IN.iter().chain(IO_OUT.iter()) {
                    let sl = format!(".{}", suf.to_ascii_lowercase());
                    if lc.ends_with(&sl) {
                        let a = &c[..c.len() - sl.len()];
                        let al = a.to_ascii_lowercase();
                        // `X.Input.InputSource` must not also yield `X.Input`; an alarm's
                        // acknowledge write-back (`X.Acked.OutputDest`) is no attribute.
                        // `EUValue.TrendHi.InputSource`: a setting of `EUValue` linked to
                        // another attribute, no attribute of its own.
                        let setting = a.rsplit_once('.').is_some_and(|(_, last)| {
                            LINKED_SETTINGS.iter().any(|x| x.eq_ignore_ascii_case(last))
                        });
                        if !a.is_empty()
                            && !setting
                            && !(suf == &"InputSource" && al.ends_with(".input"))
                            && !(suf == &"OutputDest" && al.ends_with(".output"))
                            && !al.ends_with(".acked")
                        {
                            attr_names.insert(a.to_string());
                        }
                    }
                }
            }
        }
        let sql = secs.iter().any(|s| connections::is_sql(s));
        if sql {
            attr_names.retain(|n| !connections::is_sql_column(n));
        }
        // Scripts: `<name>.ExecuteText` etc.
        for s in &secs {
            for c in &s.columns {
                let lc = c.to_ascii_lowercase();
                for suf in SCRIPT_PROPS {
                    let sl = format!(".{}", suf.to_ascii_lowercase());
                    if lc.ends_with(&sl) {
                        let n = &c[..c.len() - sl.len()];
                        if !attr_names.contains(n) && !n.contains('.') {
                            script_names.insert(n.to_string());
                        }
                    }
                }
            }
        }
        for sname in &script_names {
            let Some((first, k)) = insts.first() else {
                break;
            };
            let cols = &all_cols[*k];
            let text = connections::script_text(cols.get(first.row, sname, &["ExecuteText"]));
            let trig = cols.get(first.row, sname, &["TriggerType"]).to_string();
            let expr = cols.get(first.row, sname, &["Expression"]);
            if text.is_empty() {
                // Locked in the template: AVEVA does not export the code, but the export
                // tool reads it from the template.
                let from_template = dump
                    .templates
                    .as_ref()
                    .and_then(|t| members.iter().find_map(|m| t.script(m, sname)));
                match from_template {
                    Some(s) => {
                        tr.scripts_from_templates += 1;
                        tr.scripts.push(ScriptInfo {
                            name: sname.clone(),
                            trigger: s.trigger(),
                            text: s.text(),
                        });
                    }
                    None => tr.scripts_without_code.push(sname.clone()),
                }
                continue;
            }
            tr.scripts.push(ScriptInfo {
                name: sname.clone(),
                trigger: if expr.is_empty() {
                    trig
                } else {
                    format!("{trig} {expr}").trim().to_string()
                },
                text,
            });
        }
        // Columns that are handled as a whole: fixed ones, scripts, alias lists.
        for (s, cols) in secs.iter().zip(&all_cols) {
            for (i, c) in s.columns.iter().enumerate() {
                let lc = c.to_ascii_lowercase();
                if FIXED_COLUMNS.contains(&lc.as_str())
                    || NOT_ATTRIBUTES.contains(&lc.as_str())
                    || c.starts_with("_AA_")
                    || lc.ends_with(".aliasreferences")
                    || lc.ends_with(".aliases")
                    || (sql && connections::is_sql_column(c))
                    || script_names
                        .iter()
                        .any(|n| lc.starts_with(&format!("{}.", n.to_ascii_lowercase())))
                {
                    cols.used.borrow_mut().insert(i);
                }
            }
        }

        // Values per attribute per instance.
        struct AttrData {
            skipper: String,
            def: Option<AttrDef>,
            mx: Option<String>,
            vals: Vec<Vals>,
        }
        let script_areas: Vec<Vec<ScriptArea>> = insts
            .iter()
            .map(|(r, k)| script_areas(&all_cols[*k], r.row, &attr_names, &col_types))
            .collect();
        let mut notes = Notes::default();
        let mut attrs: Vec<AttrData> = Vec::new();
        let mut skipper_names = BTreeSet::new();
        for a in &attr_names {
            let def = defs.get(a).cloned();
            let mx = def
                .as_ref()
                .and_then(|d| d.mx_type.clone())
                .or_else(|| col_types.get(a).cloned());
            if def.as_ref().is_some_and(|d| d.is_array) {
                for c in &all_cols {
                    mark_prefix(c, a);
                    c.find_top(a);
                }
                let texts = step_texts(a, mx.as_deref(), &insts, &all_cols, tname);
                if !texts.is_empty() && !tr.step_text_arrays.is_empty() {
                    // One list of step texts per template.
                    tr.skipped_attributes.push(format!(
                        "{a}: second list of step texts (used: {})",
                        tr.step_text_arrays.join(", ")
                    ));
                } else if texts.is_empty() {
                    tr.skipped_attributes
                        .push(format!("{a}: arrays are not supported"));
                } else {
                    tr.step_text_arrays.push(a.clone());
                    rep.step_texts.extend(texts);
                }
                continue;
            }
            let fname = clean_name(&a.replace('.', "_"));
            if !skipper_names.insert(fname.clone()) {
                tr.skipped_attributes
                    .push(format!("{a}: name `{fname}` is already used"));
                continue;
            }
            let mut vals = Vec::with_capacity(insts.len());
            for (r, k) in &insts {
                let (cols, row) = (&all_cols[*k], r.row);
                // The top-level value column itself is the attribute.
                cols.find_top(a);
                let mut input = item::parse_source(cols.get(row, a, &IO_IN));
                let output = item::parse_source(cols.get(row, a, &IO_OUT));
                let mut v = Vals::default();
                // `me.Status.03`: a bit of another attribute that reads the PLC.
                if let Source::Reference(r) = &input {
                    if let Some((of, n)) = item::bit_reference(r) {
                        if let Source::Io(base) = item::parse_source(cols.get(row, &of, &IO_IN)) {
                            if let Some(bit) = base.bit(n) {
                                v.bit_of = Some(of);
                                input = Source::Io(bit);
                            }
                        }
                    }
                }
                v.has_output = matches!(output, Source::Io(_));
                v.reference =
                    matches!(input, Source::Reference(_)) || matches!(output, Source::Reference(_));
                v.io = match (input, output) {
                    (Source::Io(i), Source::Io(o)) => {
                        v.out_differs = i.address != o.address;
                        Some(i)
                    }
                    (Source::Io(i), _) => Some(i),
                    (_, Source::Io(o)) => Some(o),
                    _ => None,
                };
                // I/O without DI object: the object's own IODevice.
                if let Some(io) = v.io.as_mut() {
                    if io.di_object.is_none() {
                        let dev = row.get(cols.index.get("iodevice").copied());
                        let mut parts = dev.splitn(2, '.');
                        io.di_object = parts.next().filter(|s| !s.is_empty()).map(String::from);
                        io.scan_group = io
                            .scan_group
                            .take()
                            .or_else(|| parts.next().map(String::from));
                    }
                    if let Some(d) = io.di_object.clone() {
                        group_names.canonical(&d, &mut io.scan_group);
                    }
                }
                let ext_hist = def
                    .as_ref()
                    .is_some_and(|d| d.extensions.iter().any(|e| e.contains("history")));
                // History settings only exist on historised attributes.
                let hist_cols = cols.find(a, &HISTORY_PROPS).is_some();
                for p in HISTORY_PROPS {
                    cols.find(a, &[p]);
                }
                v.historize = match cols.find(a, &["Historized"]) {
                    Some(i) => truthy(row.get(Some(i))),
                    None => ext_hist || hist_cols,
                };
                v.deadband = number(cols.get(row, a, &["ValueDeadBand", "ValueDeadband"]))
                    .filter(|d| *d > 0.0);
                let u = cols.get(row, a, &["EngUnits"]);
                v.unit = (!u.is_empty() && u != "-").then(|| u.to_string());
                let d = cols.get(row, a, &["Description", "Desc"]);
                v.description = (!d.is_empty()).then(|| d.to_string());
                v.alarms = alarms_for(cols, row, a, def.as_ref());
                notes.look(cols, row, a);
                vals.push(v);
            }
            attrs.push(AttrData {
                skipper: fname,
                def,
                mx,
                vals,
            });
        }

        // Data types: the PLC item's type wins over the AVEVA type.
        let mut template = Template::new(tname.clone(), EquipmentLevel::ControlModule);
        template.description = format!("Imported from AVEVA template {}", members.join(", "));
        let mut dtypes = Vec::new();
        let mut keep = Vec::new();
        for (k, a) in attrs.iter().enumerate() {
            let typed: Vec<DataType> = a
                .vals
                .iter()
                .filter_map(|v| {
                    v.io.as_ref()
                        .filter(|i| i.typed)
                        .map(|i| i.address.data_type)
                })
                .collect();
            let from_mx = a.mx.as_deref();
            let dt = match mode(typed.iter(), |t| t.to_string()) {
                Some(t) => Some(*t),
                None => match from_mx {
                    Some(m) => mx_type(m),
                    None => Some(
                        if a.vals.iter().any(|v| {
                            !v.alarms.is_empty()
                                && v.alarms
                                    .iter()
                                    .all(|x| matches!(x.condition, Condition::Equals { .. }))
                        }) {
                            DataType::Bool
                        } else if a.vals.iter().any(|v| {
                            v.unit.is_some()
                                || v.alarms
                                    .iter()
                                    .any(|x| !matches!(x.condition, Condition::Equals { .. }))
                        }) {
                            DataType::Real
                        } else {
                            // Untyped I/O: take the size of the address.
                            a.vals
                                .iter()
                                .find_map(|v| v.io.as_ref().map(|i| i.address.data_type))
                                .unwrap_or(DataType::Real)
                        },
                    ),
                },
            };
            match dt {
                Some(t) => {
                    dtypes.push(t);
                    keep.push(k);
                    if typed.iter().any(|x| *x != t) {
                        rep.warnings.push(format!(
                            "{}.{}: instances use different PLC data types; {t} is used",
                            tname, a.skipper
                        ));
                    }
                }
                None => tr.skipped_attributes.push(format!(
                    "{}: data type {} is not supported",
                    a.skipper,
                    from_mx.unwrap_or("?")
                )),
            }
        }
        let attrs: Vec<(AttrData, DataType)> = attrs
            .into_iter()
            .enumerate()
            .filter_map(|(k, a)| keep.iter().position(|x| *x == k).map(|p| (a, dtypes[p])))
            .collect();

        // Per instance: the DBs it uses (most used first) with their lowest offset, and device.
        let n = insts.len();
        let mut inst_dbs: Vec<Vec<(u16, u32)>> = vec![Vec::new(); n];
        let mut inst_dev: Vec<Option<String>> = vec![None; n];
        for (j, (r, _)) in insts.iter().enumerate() {
            let ios: Vec<&IoRef> = attrs
                .iter()
                .filter_map(|(a, _)| a.vals[j].io.as_ref())
                .collect();
            let mut per_db: BTreeMap<u16, (usize, u32)> = BTreeMap::new();
            for i in ios
                .iter()
                .filter(|i| i.address.area == skipper_s7::Area::DataBlock)
            {
                let e = per_db.entry(i.address.db).or_insert((0, u32::MAX));
                e.0 += 1;
                e.1 = e.1.min(i.address.start);
            }
            let mut ranked: Vec<(u16, usize, u32)> =
                per_db.into_iter().map(|(db, (c, b))| (db, c, b)).collect();
            ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            inst_dbs[j] = ranked
                .into_iter()
                .take(MAX_DB_GROUPS)
                .map(|(db, _, b)| (db, b))
                .collect();
            let dis: Vec<String> = ios
                .iter()
                .map(|i| i.di_object.clone().unwrap_or_default())
                .collect();
            if let Some(d) = mode(dis.iter(), |s| s.clone()) {
                let distinct: BTreeSet<&String> = dis.iter().collect();
                if distinct.len() > 1 {
                    rep.warnings.push(format!(
                        "{}: I/O from several PLCs ({}); Skipper uses one PLC per object: `{}`",
                        r.name,
                        distinct
                            .iter()
                            .map(|s| if s.is_empty() { "-" } else { s.as_str() })
                            .collect::<Vec<_>>()
                            .join(", "),
                        if d.is_empty() { "-" } else { d }
                    ));
                }
                let dev = if d.is_empty() {
                    opts.default_device.clone()
                } else {
                    Some(
                        opts.devices
                            .get(d)
                            .map(|m| m.name.clone())
                            .unwrap_or_else(|| clean_name(d)),
                    )
                };
                if dev.is_none() {
                    rep.warnings.push(format!(
                        "{}: I/O without a DI object and no default PLC chosen",
                        r.name
                    ));
                }
                inst_dev[j] = dev;
            }
            for i in &ios {
                let key = i.di_object.clone().unwrap_or_default();
                if key.is_empty() {
                    continue;
                }
                let e = di.entry(key.clone()).or_insert_with(|| DiObject {
                    name: key.clone(),
                    device: opts
                        .devices
                        .get(&key)
                        .map(|m| m.name.clone())
                        .unwrap_or_else(|| clean_name(&key)),
                    ..Default::default()
                });
                e.tags += 1;
                if let Some(g) = &i.scan_group {
                    if !e.scan_groups.contains(g) {
                        e.scan_groups.push(g.clone());
                    }
                }
                di_insts.entry(key).or_default().insert(r.name.clone());
            }
        }

        let mut overrides: Vec<BTreeMap<String, AttributeOverride>> = vec![BTreeMap::new(); n];
        let mut groups_used = 0usize;
        let mut memory = 0usize;
        let mut script_written: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let (mut bit_attrs, mut alarm_without_io) = (Vec::new(), Vec::new());
        for (a, dt) in &attrs {
            let mut attr = Attribute::new(a.skipper.clone(), *dt);
            let writable = a.vals.iter().any(|v| v.has_output)
                || a.def.as_ref().is_some_and(|d| {
                    d.extensions.iter().any(|e| e.contains("output"))
                        || (d.writeable && d.operate && a.vals.iter().all(|v| v.io.is_none()))
                });
            // Written by the AVEVA scripts through an address string (`IOAdr_Parameter`).
            let by_script: BTreeSet<&str> = a
                .vals
                .iter()
                .zip(&script_areas)
                .filter_map(|(v, areas)| {
                    let io = v.io.as_ref()?;
                    areas
                        .iter()
                        .find(|x| x.contains(io))
                        .map(|x| x.name.as_str())
                })
                .collect();
            if writable || !by_script.is_empty() {
                attr.access = Access::ReadWrite;
            }
            for name in &by_script {
                script_written
                    .entry(name.to_string())
                    .or_default()
                    .push(a.skipper.clone());
            }
            if a.vals.iter().any(|v| v.bit_of.is_some()) {
                bit_attrs.push(a.skipper.clone());
            }
            if a.vals.iter().all(|v| v.io.is_none()) && a.vals.iter().any(|v| !v.alarms.is_empty())
            {
                alarm_without_io.push(a.skipper.clone());
            }
            if a.vals.iter().any(|v| v.out_differs) {
                tr.separate_feedback.push(a.skipper.clone());
            }
            tr.references += a.vals.iter().filter(|v| v.reference).count();

            // I/O shape per instance.
            let shapes: Vec<IoShape> = a
                .vals
                .iter()
                .enumerate()
                .map(|(j, v)| match &v.io {
                    None => IoShape::None,
                    Some(io) => {
                        let ad = &io.address;
                        let group = inst_dbs[j].iter().position(|(db, _)| {
                            ad.area == skipper_s7::Area::DataBlock && ad.db == *db
                        });
                        match group {
                            Some(g) => IoShape::Rel {
                                group: g,
                                size: item::size_letter(*dt),
                                rel: ad.start as i64 - inst_dbs[j][g].1 as i64,
                                bit: ad.bit,
                            },
                            None => IoShape::Abs(item::step7(ad, *dt)),
                        }
                    }
                })
                .collect();
            let connected: Vec<&IoShape> = shapes.iter().filter(|s| **s != IoShape::None).collect();
            let tpl_shape = match mode(connected.iter().copied(), IoShape::key) {
                Some(s @ IoShape::Rel { .. }) => s.clone(),
                // A literal address on the template only when every instance shares it.
                Some(s @ IoShape::Abs(_))
                    if connected.len() == n && connected.iter().all(|c| *c == s) =>
                {
                    s.clone()
                }
                _ => IoShape::None,
            };
            attr.io = tpl_shape.pattern();
            if let IoShape::Rel { group, .. } = tpl_shape {
                groups_used = groups_used.max(group + 1);
            }
            if connected.is_empty() {
                memory += 1;
            } else {
                tr.io_attributes += 1;
            }
            for (j, s) in shapes.iter().enumerate() {
                if *s == tpl_shape {
                    continue;
                }
                let ov = overrides[j].entry(a.skipper.clone()).or_default();
                ov.io = Some(match s {
                    IoShape::None => String::new(),
                    IoShape::Abs(x) => x.clone(),
                    IoShape::Rel {
                        group,
                        size,
                        rel,
                        bit,
                    } => {
                        let (db, base) = inst_dbs[j][*group];
                        let start = base as i64 + rel;
                        if *size == 'X' {
                            format!("DB{db}.DBX{start}.{bit}")
                        } else {
                            format!("DB{db}.DB{size}{start}")
                        }
                    }
                });
            }

            // Scan group.
            let sgroups: Vec<Option<String>> = a
                .vals
                .iter()
                .map(|v| v.io.as_ref().and_then(|i| i.scan_group.clone()))
                .collect();
            let g_conn: Vec<&Option<String>> = sgroups.iter().filter(|g| g.is_some()).collect();
            attr.scan_group = mode(g_conn.iter().copied(), |g| format!("{g:?}"))
                .cloned()
                .flatten();
            for (j, g) in sgroups.iter().enumerate() {
                if g.is_some() && *g != attr.scan_group {
                    overrides[j]
                        .entry(a.skipper.clone())
                        .or_default()
                        .scan_group = g.clone();
                }
            }

            // Historise + deadband.
            attr.historize = mode(a.vals.iter(), |v| v.historize.to_string())
                .map(|v| v.historize)
                .unwrap_or(false);
            let hist: Vec<&Vals> = a.vals.iter().filter(|v| v.historize).collect();
            attr.log_deadband = mode(hist.iter().copied(), |v| format!("{:?}", v.deadband))
                .and_then(|v| v.deadband);
            for (j, v) in a.vals.iter().enumerate() {
                if v.historize != attr.historize {
                    overrides[j].entry(a.skipper.clone()).or_default().historize =
                        Some(v.historize);
                }
                if v.historize && v.deadband != attr.log_deadband {
                    overrides[j]
                        .entry(a.skipper.clone())
                        .or_default()
                        .log_deadband = Some(v.deadband.unwrap_or(0.0));
                }
            }
            if attr.historize || hist.len() > n / 2 {
                tr.historized += 1;
            }

            // Unit, description.
            attr.unit =
                mode(a.vals.iter(), |v| format!("{:?}", v.unit)).and_then(|v| v.unit.clone());
            attr.description = mode(a.vals.iter(), |v| format!("{:?}", v.description))
                .and_then(|v| v.description.clone())
                .unwrap_or_default();
            for (j, v) in a.vals.iter().enumerate() {
                if v.unit.is_some() && v.unit != attr.unit {
                    overrides[j].entry(a.skipper.clone()).or_default().unit = v.unit.clone();
                }
                if let Some(d) = &v.description {
                    if *d != attr.description {
                        overrides[j]
                            .entry(a.skipper.clone())
                            .or_default()
                            .description = Some(d.clone());
                    }
                }
            }

            // Alarms.
            let akey = |v: &Vals| serde_json::to_string(&v.alarms).unwrap_or_default();
            attr.alarms = mode(a.vals.iter(), akey)
                .map(|v| v.alarms.clone())
                .unwrap_or_default();
            for (j, v) in a.vals.iter().enumerate() {
                if v.alarms != attr.alarms {
                    overrides[j].entry(a.skipper.clone()).or_default().alarms =
                        Some(v.alarms.clone());
                }
            }
            if a.vals.iter().any(|v| !v.alarms.is_empty()) {
                tr.alarms += 1;
            }
            template.attributes.push(attr);
        }
        for g in 0..groups_used {
            let (db, base) = IoShape::param_names(g);
            template.parameters.push(db);
            template.parameters.push(base);
        }
        tr.io_pattern = groups_used > 0;
        tr.db_groups = groups_used;
        tr.memory_attributes = memory;
        tr.attributes = template.attributes.len();
        tr.notes = notes.into_lines();
        if !bit_attrs.is_empty() {
            tr.notes.push(format!(
                "read as a bit of another attribute (`me.Status.03`): {}",
                bit_attrs.join(", ")
            ));
        }
        for (area, names) in &script_written {
            tr.notes.push(format!(
                "writable, because the AVEVA scripts write this area through `{area}`: {}",
                names.join(", ")
            ));
        }
        if !alarm_without_io.is_empty() {
            tr.notes.push(format!(
                "alarm on an attribute without PLC address (set by a script in AVEVA): {}",
                alarm_without_io.join(", ")
            ));
        }

        // Unused columns.
        for (s, cols) in secs.iter().zip(&all_cols) {
            let used = cols.used.borrow();
            for (i, c) in s.columns.iter().enumerate() {
                if !used.contains(&i)
                    && !tr.unmapped_columns.contains(c)
                    && tr.unmapped_columns.len() < 300
                {
                    tr.unmapped_columns.push(c.clone());
                }
            }
        }

        // Levels: areas by depth, objects by how deep their containment goes.
        let is_area = |r: &RawInst| area_names.contains(&r.aveva_name);
        let mut levels_used: BTreeMap<EquipmentLevel, Vec<usize>> = BTreeMap::new();
        let forced = opts.levels.get(tname).copied();
        let obj_level = forced.unwrap_or_else(|| {
            let h = insts
                .iter()
                .filter(|(r, _)| !is_area(r))
                .map(|(r, _)| height(&r.aveva_name, &children, 0))
                .max()
                .unwrap_or(0);
            obj_levels[h.min(obj_levels.len() - 1)]
        });
        for (j, (r, _)) in insts.iter().enumerate() {
            let lvl = match forced {
                Some(l) => l,
                None if is_area(r) => {
                    area_levels[area_depth(&r.aveva_name).min(area_levels.len() - 1)]
                }
                None => obj_level,
            };
            levels_used.entry(lvl).or_default().push(j);
        }
        let main_level = levels_used
            .iter()
            .max_by_key(|(l, v)| (v.len(), std::cmp::Reverse(**l)))
            .map(|(l, _)| *l)
            .unwrap_or(obj_level);
        template.level = main_level;
        tr.level = Some(main_level);
        let mut tpl_of = vec![tname.clone(); n];
        let mut extra = Vec::new();
        for (lvl, js) in &levels_used {
            if *lvl == main_level {
                continue;
            }
            // Same template on another level (area in area): a derived template.
            let dn = format!("{tname}_{}", lvl.as_str());
            let mut d = Template::new(dn.clone(), *lvl).derive_from(tname.clone());
            d.description = format!("{} on level {}", template.description, lvl.as_str());
            extra.push(d);
            for j in js {
                tpl_of[*j] = dn.clone();
            }
            tr.skipper.push_str(&format!(", {dn}"));
        }
        if members.len() == 1 {
            let sig: Vec<String> = template
                .attributes
                .iter()
                .map(|a| format!("{}:{}", a.name, a.data_type))
                .collect();
            if !sig.is_empty() {
                signatures.push((sig.join(","), members[0].clone(), tname.clone()));
            }
        }
        conv.templates.push(template);
        conv.templates.extend(extra);

        for (j, (r, _)) in insts.iter().enumerate() {
            let mut inst = Instance::new(r.name.clone(), tpl_of[j].clone());
            inst.description = r.desc.clone();
            inst.parent = parent_of(r).map(|p| names[&p].clone());
            inst.device = inst_dev[j].clone();
            for g in 0..groups_used {
                let (pdb, pbase) = IoShape::param_names(g);
                let (db, base) = inst_dbs[j].get(g).copied().unwrap_or((0, 0));
                inst = inst.param(pdb, db).param(pbase, base);
            }
            tr.overrides += overrides[j].len();
            inst.overrides = std::mem::take(&mut overrides[j]);
            conv.instances.push(inst);
        }
        rep.templates.push(tr);
    }
    rep.merge_suggestions = merge_suggestions(&signatures);

    // 5. PLCs.
    connections::merge_di(&mut di, &di_defs, opts);
    for (k, d) in di.iter_mut() {
        d.instances = di_insts.get(k).map(|s| s.len()).unwrap_or(0);
        if let Some(m) = opts.devices.get(k) {
            if let Some(addr) = m.address.as_deref().filter(|a| !a.trim().is_empty()) {
                let mut groups: BTreeMap<String, u64> = [("default".to_string(), 1000)].into();
                for g in &d.scan_groups {
                    groups.insert(g.clone(), d.scan_rates.get(g).copied().unwrap_or(1000));
                }
                conv.devices.push(Device {
                    name: m.name.clone(),
                    kind: DeviceKind::S7 {
                        address: addr.trim().to_string(),
                        rack: m.rack,
                        slot: m.slot,
                        pdu_size: None,
                    },
                    scan_groups: groups,
                    enabled: true,
                });
            }
        }
    }
    rep.di_objects = di.into_values().collect();
    rep.same_plc = same_plc(&rep.di_objects, &opts.devices);
    let aveva_names: HashMap<String, String> = raw
        .iter()
        .map(|r| (r.aveva_name.clone(), r.name.clone()))
        .collect();
    rep.sql_tables = connections::sql_tables(dump, &aveva_names, opts);
    if let Some(t) = &dump.templates {
        rep.templates_without_instances = t.without_instances();
    }

    // 6. Tag convention: equipment only, not areas or contained objects.
    let area_like: BTreeSet<&str> = conv
        .templates
        .iter()
        .filter(|t| {
            matches!(
                t.level,
                EquipmentLevel::Enterprise | EquipmentLevel::Site | EquipmentLevel::Area
            )
        })
        .map(|t| t.name.as_str())
        .collect();
    for i in &conv.instances {
        if contained_names.contains(&i.name) || area_like.contains(i.template.as_str()) {
            continue;
        }
        if is_plant_tag(&i.name) {
            rep.tag_convention_ok += 1;
        } else {
            rep.tag_convention_other_count += 1;
            if rep.tag_convention_other.len() < 100 {
                rep.tag_convention_other.push(i.name.clone());
            }
        }
    }
    conv
}

/// A string array named `...Steps` (`StepNum_Steps(MxString[])`) holds a text per PLC
/// step number: element *n* is the text of step *n*. They become step texts for the
/// Skipper template; an instance with other texts gets its own.
fn step_texts(
    attr: &str,
    mx: Option<&str>,
    insts: &[(&RawInst, usize)],
    all_cols: &[Cols],
    template: &str,
) -> Vec<StepTextHint> {
    let is_string = mx.is_some_and(|t| t.to_ascii_lowercase().contains("string"));
    if !is_string || !attr.to_ascii_lowercase().ends_with("steps") {
        return Vec::new();
    }
    let mut out: Vec<StepTextHint> = Vec::new();
    let mut first: Option<&str> = None;
    for (r, k) in insts {
        let v = all_cols[*k].top(r.row, attr);
        if v.trim().is_empty() {
            continue;
        }
        let scope = match first {
            None => {
                first = Some(v);
                template.to_string()
            }
            Some(f) if f == v => continue,
            Some(_) => r.name.clone(),
        };
        for (n, text) in v.split(',').enumerate() {
            let text = text.trim();
            if !text.is_empty() {
                out.push(StepTextHint {
                    scope: scope.clone(),
                    attribute: attr.to_string(),
                    step_no: n as i32,
                    text: text.to_string(),
                });
            }
        }
    }
    out
}

/// A PLC area an object's scripts write to, named by a string attribute such as
/// `IOAdr_Parameter = PLC1.Slow.DB30,DINT120`: every attribute in that DB from that
/// byte on. Status areas (`IOAdr_Status`) are only read.
struct ScriptArea {
    name: String,
    db: u16,
    start: u32,
}

impl ScriptArea {
    fn contains(&self, io: &IoRef) -> bool {
        io.address.area == skipper_s7::Area::DataBlock
            && io.address.db == self.db
            && io.address.start >= self.start
    }
}

fn script_areas(
    cols: &Cols,
    row: &Row,
    attr_names: &BTreeSet<String>,
    col_types: &BTreeMap<String, String>,
) -> Vec<ScriptArea> {
    let mut out = Vec::new();
    for a in attr_names {
        let lc = a.to_ascii_lowercase();
        let is_addr = lc.starts_with("ioadr_") || lc.starts_with("ioaddr_");
        let is_string = col_types
            .get(a)
            .is_some_and(|t| t.eq_ignore_ascii_case("MxString"));
        if !is_addr || !is_string || lc.contains("status") {
            continue;
        }
        if let Source::Io(io) = item::parse_source(cols.top(row, a)) {
            if io.address.area == skipper_s7::Area::DataBlock {
                out.push(ScriptArea {
                    name: a.clone(),
                    db: io.address.db,
                    start: io.address.start,
                });
            }
        }
    }
    out
}

/// `PLC1_Slow1`, `PLC1_Slow3` -> `PLC1`: AVEVA often has one DI object per scan
/// rate or area for the same PLC. Only DI objects not mapped yet are grouped.
fn same_plc(di: &[DiObject], mapped: &BTreeMap<String, DeviceMap>) -> Vec<MergeSuggestion> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in di.iter().filter(|d| !mapped.contains_key(&d.name)) {
        let Some((base, suffix)) = d.name.rsplit_once('_') else {
            continue;
        };
        let letters = suffix.trim_end_matches(|c: char| c.is_ascii_digit());
        if base.is_empty()
            || letters.is_empty()
            || !letters.chars().all(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        groups
            .entry(base.to_string())
            .or_default()
            .push(d.name.clone());
    }
    groups
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(name, templates)| MergeSuggestion { templates, name })
        .collect()
}

fn mark_prefix(cols: &Cols, attr: &str) {
    let p = format!("{}.", attr.to_ascii_lowercase());
    for (c, i) in &cols.index {
        if c.starts_with(&p) {
            cols.used.borrow_mut().insert(*i);
        }
    }
}

mod connections;
pub use connections::SqlTable;

#[cfg(test)]
mod galaxy_tests;
#[cfg(test)]
mod tests;
