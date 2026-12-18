//! From a Galaxy dump to Ferrum templates, instances and PLCs.
//!
//! Per AVEVA template, all its instances are looked at together. For every property
//! (I/O address, historisation, deadband, unit, description, scan group, alarms) the
//! value most instances share goes on the Ferrum template, and instances that differ get
//! an override. I/O addresses inside one DB become a pattern such as
//! `DB{db}.DBD{base+4}`, where `db` is the DB most attributes of the instance use and
//! `base` the lowest byte offset in it, so a regular layout gives a clean template
//! with two parameters per instance.

use crate::dump::{Dump, Row, Section};
use crate::item::{self, IoRef, Source};
use ferrum_core::alarm::{AlarmDef, Condition};
use ferrum_core::DataType;
use ferrum_model::{
    Access, Attribute, AttributeOverride, Device, DeviceKind, EquipmentLevel, Instance, Template,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Choices made in the import screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// AVEVA DI object (PLC connection) -> Ferrum PLC. Unmapped DI objects become a
    /// Ferrum PLC with the same (cleaned) name.
    pub devices: BTreeMap<String, DeviceMap>,
    /// PLC for I/O references without a DI object (plain `DB10,REAL4`).
    pub default_device: Option<String>,
    /// Write names in the plant convention: `YV_110311` / `YV-110311` -> `YV110311`.
    pub normalize_names: bool,
    /// AVEVA template -> Ferrum template name (default: the name without `$`).
    pub template_names: BTreeMap<String, String>,
    /// Ferrum template -> ISA-88/95 level (default: derived from the containment).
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

/// Where a DI object's I/O goes in Ferrum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceMap {
    /// Ferrum PLC name (existing or new).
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
    /// AVEVA name -> Ferrum name, for every object whose name changed.
    pub renamed: Vec<Rename>,
    /// Names that follow the plant convention (2-4 letters + 6 digits).
    pub tag_convention_ok: usize,
    /// Names that do not (first 100).
    pub tag_convention_other: Vec<String>,
    pub tag_convention_other_count: usize,
    /// Area objects created because instances refer to them.
    pub created_areas: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TemplateReport {
    pub aveva: String,
    /// Ferrum template(s) made from it (area templates can split by level).
    pub ferrum: String,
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
    /// Scripts are QuickScript in AVEVA and Python in Ferrum: listed, not converted.
    pub scripts: Vec<ScriptInfo>,
    /// Attributes left out, with the reason.
    pub skipped_attributes: Vec<String>,
    /// Columns nothing was done with.
    pub unmapped_columns: Vec<String>,
    /// References to other objects (`me.X`) in I/O fields, which Ferrum does not follow.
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
    /// Ferrum PLC it maps to.
    pub device: String,
    pub scan_groups: Vec<String>,
    pub instances: usize,
    pub tags: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rename {
    pub from: String,
    pub to: String,
}

/// Name of the template made for Area objects that are not in the dump.
pub const AREA_TEMPLATE: &str = "Area";

const FIXED_COLUMNS: [&str; 15] = [
    "tagname",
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

/// Plant tag convention: 2-4 letters + 6 digits, no separator.
pub fn is_plant_tag(s: &str) -> bool {
    let letters = s.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let rest = &s[letters..];
    (2..=4).contains(&letters) && rest.len() == 6 && rest.chars().all(|c| c.is_ascii_digit())
}

/// `YV_110311`, `yv-110311`, `YV 110311` -> `YV110311`; other names are only cleaned
/// (characters Ferrum does not allow become `_`).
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

/// Make a valid Ferrum name: letters, digits, `_`, `-`, starting with a letter.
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

/// AVEVA alarm priority 1 (most urgent) ..999 to Ferrum 1..4.
pub fn map_priority(p: f64) -> u8 {
    match p as i64 {
        i64::MIN..=250 => 1,
        251..=500 => 2,
        501..=750 => 3,
        _ => 4,
    }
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

    fn get<'r>(&self, row: &'r Row, attr: &str, suffixes: &[&str]) -> &'r str {
        row.get(self.find(attr, suffixes))
    }
}

/// Per-instance values of one attribute.
#[derive(Debug, Clone, Default)]
struct Vals {
    io: Option<IoRef>,
    out_differs: bool,
    reference: bool,
    has_output: bool,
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
            priority: prio.map(map_priority).unwrap_or(3),
            message: literal_text(&msg),
            message_i18n: Default::default(),
            deadband: db.unwrap_or(0.0).max(0.0),
        });
    }
    // Discrete (state) alarm.
    let alarmed_col = cols.find(attr, &["Alarmed", "State.Alarmed"]);
    let discrete = match alarmed_col {
        Some(i) => truthy(row.get(Some(i))),
        None => ext("alarmextension"),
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
            priority: prio.map(map_priority).unwrap_or(3),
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
    Rel { size: char, rel: i64, bit: u8 },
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
            IoShape::Rel { size, rel, bit } => {
                let base = match rel {
                    0 => "{base}".to_string(),
                    r if *r > 0 => format!("{{base+{r}}}"),
                    r => format!("{{base-{}}}", -r),
                };
                Some(if *size == 'X' {
                    format!("DB{{db}}.DBX{base}.{bit}")
                } else {
                    format!("DB{{db}}.DB{size}{base}")
                })
            }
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
        if opts.skip.contains(&sec.template) {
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
    let parent_of = |r: &RawInst| -> Option<String> {
        let p = if !r.container.is_empty() {
            &r.container
        } else {
            &r.area
        };
        (!p.is_empty() && p != &r.aveva_name && known(p)).then(|| p.clone())
    };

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

    // 4. Per AVEVA template.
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
    let mut di_insts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (si, sec) in dump.sections.iter().enumerate() {
        if opts.skip.contains(&sec.template) {
            continue;
        }
        let insts: Vec<&RawInst> = raw.iter().filter(|r| r.section == si).collect();
        let tname = opts
            .template_names
            .get(&sec.template)
            .cloned()
            .unwrap_or_else(|| clean_name(&sec.template));
        let mut tr = TemplateReport {
            aveva: sec.template.clone(),
            ferrum: tname.clone(),
            instances: insts.len(),
            ..Default::default()
        };
        let cols = Cols::new(sec);
        let defs = read_defs(sec);

        // Attribute names: definitions plus anything with an I/O column.
        let mut attr_names: BTreeSet<String> = defs.keys().cloned().collect();
        for c in &sec.columns {
            for suf in IO_IN.iter().chain(IO_OUT.iter()) {
                let s = format!(".{}", suf.to_ascii_lowercase());
                if c.to_ascii_lowercase().ends_with(&s) {
                    let a = &c[..c.len() - s.len()];
                    // `X.Input.InputSource` must not also yield `X.Input`.
                    if !a.is_empty()
                        && !(suf == &"InputSource" && a.to_ascii_lowercase().ends_with(".input"))
                        && !(suf == &"OutputDest" && a.to_ascii_lowercase().ends_with(".output"))
                    {
                        attr_names.insert(a.to_string());
                    }
                }
            }
        }
        // Scripts: `<name>.ExecuteText` etc.
        let mut script_names = BTreeSet::new();
        for c in &sec.columns {
            for suf in [".executetext", ".declarationstext", ".expression"] {
                if c.to_ascii_lowercase().ends_with(suf) {
                    let n = &c[..c.len() - suf.len()];
                    if !attr_names.contains(n) {
                        script_names.insert(n.to_string());
                    }
                }
            }
        }
        if let Some(first) = insts.first() {
            for s in &script_names {
                let text = cols.get(first.row, s, &["ExecuteText"]).to_string();
                let trig = cols.get(first.row, s, &["TriggerType"]).to_string();
                let expr = cols.get(first.row, s, &["Expression"]);
                if text.is_empty() {
                    continue;
                }
                tr.scripts.push(ScriptInfo {
                    name: s.clone(),
                    trigger: if expr.is_empty() {
                        trig
                    } else {
                        format!("{trig} {expr}").trim().to_string()
                    },
                    text,
                });
            }
        }
        // Mark every column of a script as handled (it is reported).
        for (i, c) in sec.columns.iter().enumerate() {
            let lc = c.to_ascii_lowercase();
            if script_names
                .iter()
                .any(|s| lc.starts_with(&format!("{}.", s.to_ascii_lowercase())))
                || FIXED_COLUMNS.contains(&lc.as_str())
            {
                cols.used.borrow_mut().insert(i);
            }
        }

        // Values per attribute per instance.
        struct AttrData {
            ferrum: String,
            def: Option<AttrDef>,
            vals: Vec<Vals>,
        }
        let mut attrs: Vec<AttrData> = Vec::new();
        let mut ferrum_names = BTreeSet::new();
        for a in &attr_names {
            let def = defs.get(a).cloned();
            if def.as_ref().is_some_and(|d| d.is_array) {
                tr.skipped_attributes
                    .push(format!("{a}: arrays are not supported"));
                mark_prefix(&cols, a);
                continue;
            }
            let fname = clean_name(&a.replace('.', "_"));
            if !ferrum_names.insert(fname.clone()) {
                tr.skipped_attributes
                    .push(format!("{a}: name `{fname}` is already used"));
                continue;
            }
            let mut vals = Vec::with_capacity(insts.len());
            for r in &insts {
                let row = r.row;
                let input = item::parse_source(cols.get(row, a, &IO_IN));
                let output = item::parse_source(cols.get(row, a, &IO_OUT));
                let mut v = Vals::default();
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
                let ext_hist = def
                    .as_ref()
                    .is_some_and(|d| d.extensions.iter().any(|e| e.contains("history")));
                v.historize = match cols.find(a, &["Historized"]) {
                    Some(i) => truthy(row.get(Some(i))),
                    None => ext_hist,
                };
                v.deadband = number(cols.get(row, a, &["ValueDeadBand", "ValueDeadband"]))
                    .filter(|d| *d > 0.0);
                let u = cols.get(row, a, &["EngUnits"]);
                v.unit = (!u.is_empty()).then(|| u.to_string());
                let d = cols.get(row, a, &["Description", "Desc"]);
                v.description = (!d.is_empty()).then(|| d.to_string());
                v.alarms = alarms_for(&cols, row, a, def.as_ref());
                // Other history settings are AVEVA historian specifics.
                for s in [
                    "ForceStoragePeriod",
                    "TrendHi",
                    "TrendLo",
                    "InterpolationType",
                    "RolloverValue",
                    "SampleCount",
                    "EnableSwingingDoor",
                    "RateDeadBand",
                    "HistoryEnabled",
                ] {
                    cols.find(a, &[s]);
                }
                vals.push(v);
            }
            attrs.push(AttrData {
                ferrum: fname,
                def,
                vals,
            });
        }

        // Data types: the PLC item's type wins over the AVEVA type.
        let mut template = Template::new(tname.clone(), EquipmentLevel::ControlModule);
        template.description = format!("Imported from AVEVA template {}", sec.template);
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
            let from_mx = a.def.as_ref().and_then(|d| d.mx_type.as_deref());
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
                            sec.template, a.ferrum
                        ));
                    }
                }
                None => tr.skipped_attributes.push(format!(
                    "{}: data type {} is not supported",
                    a.ferrum,
                    from_mx.unwrap_or("?")
                )),
            }
        }
        let attrs: Vec<(AttrData, DataType)> = attrs
            .into_iter()
            .enumerate()
            .filter_map(|(k, a)| keep.iter().position(|x| *x == k).map(|p| (a, dtypes[p])))
            .collect();

        // Per instance: db/base and device.
        let n = insts.len();
        let mut inst_db: Vec<Option<(u16, u32)>> = vec![None; n];
        let mut inst_dev: Vec<Option<String>> = vec![None; n];
        for (j, r) in insts.iter().enumerate() {
            let ios: Vec<&IoRef> = attrs
                .iter()
                .filter_map(|(a, _)| a.vals[j].io.as_ref())
                .collect();
            let dbs: Vec<u16> = ios
                .iter()
                .filter(|i| i.address.area == ferrum_s7::Area::DataBlock)
                .map(|i| i.address.db)
                .collect();
            if let Some(db) = mode(dbs.iter(), |d| d.to_string()).copied() {
                let base = ios
                    .iter()
                    .filter(|i| i.address.area == ferrum_s7::Area::DataBlock && i.address.db == db)
                    .map(|i| i.address.start)
                    .min()
                    .unwrap_or(0);
                inst_db[j] = Some((db, base));
            }
            let dis: Vec<String> = ios
                .iter()
                .map(|i| i.di_object.clone().unwrap_or_default())
                .collect();
            if let Some(d) = mode(dis.iter(), |s| s.clone()) {
                let distinct: BTreeSet<&String> = dis.iter().collect();
                if distinct.len() > 1 {
                    rep.warnings.push(format!(
                        "{}: I/O from several PLCs ({}); Ferrum uses one PLC per object: `{}`",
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
        let mut uses_params = false;
        for (a, dt) in &attrs {
            let mut attr = Attribute::new(a.ferrum.clone(), *dt);
            let writable = a.vals.iter().any(|v| v.has_output)
                || a.def.as_ref().is_some_and(|d| {
                    d.extensions.iter().any(|e| e.contains("output"))
                        || (d.writeable && d.operate && a.vals.iter().all(|v| v.io.is_none()))
                });
            if writable {
                attr.access = Access::ReadWrite;
            }
            if a.vals.iter().any(|v| v.out_differs) {
                tr.separate_feedback.push(a.ferrum.clone());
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
                        match inst_db[j] {
                            Some((db, base))
                                if ad.area == ferrum_s7::Area::DataBlock && ad.db == db =>
                            {
                                IoShape::Rel {
                                    size: item::size_letter(*dt),
                                    rel: ad.start as i64 - base as i64,
                                    bit: ad.bit,
                                }
                            }
                            _ => IoShape::Abs(item::step7(ad, *dt)),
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
            if matches!(tpl_shape, IoShape::Rel { .. }) {
                uses_params = true;
            }
            if !connected.is_empty() {
                tr.io_attributes += 1;
            }
            for (j, s) in shapes.iter().enumerate() {
                if *s == tpl_shape {
                    continue;
                }
                let ov = overrides[j].entry(a.ferrum.clone()).or_default();
                ov.io = Some(match s {
                    IoShape::None => String::new(),
                    IoShape::Abs(x) => x.clone(),
                    IoShape::Rel { size, rel, bit } => {
                        let (db, base) = inst_db[j].unwrap_or((0, 0));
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
            let groups: Vec<Option<String>> = a
                .vals
                .iter()
                .map(|v| v.io.as_ref().and_then(|i| i.scan_group.clone()))
                .collect();
            let g_conn: Vec<&Option<String>> = groups.iter().filter(|g| g.is_some()).collect();
            attr.scan_group = mode(g_conn.iter().copied(), |g| format!("{g:?}"))
                .cloned()
                .flatten();
            for (j, g) in groups.iter().enumerate() {
                if g.is_some() && *g != attr.scan_group {
                    overrides[j].entry(a.ferrum.clone()).or_default().scan_group = g.clone();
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
                    overrides[j].entry(a.ferrum.clone()).or_default().historize = Some(v.historize);
                }
                if v.historize && v.deadband != attr.log_deadband {
                    overrides[j]
                        .entry(a.ferrum.clone())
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
                    overrides[j].entry(a.ferrum.clone()).or_default().unit = v.unit.clone();
                }
                if let Some(d) = &v.description {
                    if *d != attr.description {
                        overrides[j]
                            .entry(a.ferrum.clone())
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
                    overrides[j].entry(a.ferrum.clone()).or_default().alarms =
                        Some(v.alarms.clone());
                }
            }
            if a.vals.iter().any(|v| !v.alarms.is_empty()) {
                tr.alarms += 1;
            }
            template.attributes.push(attr);
        }
        if uses_params {
            template.parameters = vec!["db".into(), "base".into()];
        }
        tr.io_pattern = uses_params;
        tr.attributes = template.attributes.len();

        // Unused columns.
        let used = cols.used.borrow();
        tr.unmapped_columns = sec
            .columns
            .iter()
            .enumerate()
            .filter(|(i, _)| !used.contains(i))
            .map(|(_, c)| c.clone())
            .take(300)
            .collect();
        drop(used);

        // Levels: areas by depth, objects by how deep their containment goes.
        let is_area = |r: &RawInst| area_names.contains(&r.aveva_name);
        let mut levels_used: BTreeMap<EquipmentLevel, Vec<usize>> = BTreeMap::new();
        let forced = opts.levels.get(&tname).copied();
        let obj_level = forced.unwrap_or_else(|| {
            let h = insts
                .iter()
                .filter(|r| !is_area(r))
                .map(|r| height(&r.aveva_name, &children, 0))
                .max()
                .unwrap_or(0);
            obj_levels[h.min(obj_levels.len() - 1)]
        });
        for (j, r) in insts.iter().enumerate() {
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
            tr.ferrum.push_str(&format!(", {dn}"));
        }
        conv.templates.push(template);
        conv.templates.extend(extra);

        for (j, r) in insts.iter().enumerate() {
            let mut inst = Instance::new(r.name.clone(), tpl_of[j].clone());
            inst.description = r.desc.clone();
            inst.parent = parent_of(r).map(|p| names[&p].clone());
            inst.device = inst_dev[j].clone();
            if uses_params {
                let (db, base) = inst_db[j].unwrap_or((0, 0));
                inst = inst.param("db", db).param("base", base);
            }
            tr.overrides += overrides[j].len();
            inst.overrides = std::mem::take(&mut overrides[j]);
            conv.instances.push(inst);
        }
        rep.templates.push(tr);
    }

    // 5. PLCs.
    for (k, d) in di.iter_mut() {
        d.instances = di_insts.get(k).map(|s| s.len()).unwrap_or(0);
        if let Some(m) = opts.devices.get(k) {
            if let Some(addr) = m.address.as_deref().filter(|a| !a.trim().is_empty()) {
                let mut groups: BTreeMap<String, u64> = [("default".to_string(), 1000)].into();
                for g in &d.scan_groups {
                    groups.insert(g.clone(), 1000);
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

    // 6. Tag convention.
    for i in &conv.instances {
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

fn mark_prefix(cols: &Cols, attr: &str) {
    let p = format!("{}.", attr.to_ascii_lowercase());
    for (c, i) in &cols.index {
        if c.starts_with(&p) {
            cols.used.borrow_mut().insert(*i);
        }
    }
}

#[cfg(test)]
mod tests;
