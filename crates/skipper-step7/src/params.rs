//! Parameter list of a PLC program with standard unit blocks: every member of the parameter DBs
//! (`Valve_Par_110xxx`, `Motor_Par`, `TA100100_Par`, ...) with its address and the value
//! it has in the AWL source.
//!
//! [`library`] turns the list into templates and objects whose attributes are marked as
//! parameters, so the runtime backs them up.
//!
//! The values are those of the offline project (or of the last upload), not live ones.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use skipper_core::DataType;
use skipper_model::{
    runtime::PARAMETER_GROUP, Attribute, Confirm, EquipmentLevel, Instance, Operate, Template,
};
use skipper_s7::S7Address;

use crate::awl::DbLayout;
use crate::control_modules;
use crate::units::{Conversion, Options};

/// One parameter of one object.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Parameter {
    pub db: String,
    /// `PV110204` in a DB shared by many devices, `TA100100` for `TA100100_Par`.
    pub object: String,
    pub name: String,
    pub address: String,
    pub data_type: String,
    /// From the comment, e.g. `s` in `Drain time [s]`.
    pub unit: String,
    /// `None` when the source holds no value for this member.
    pub value: Option<String>,
    /// Kept by the PLC itself (operation and fault counters), not set by a person.
    pub counter: bool,
    pub description: String,
    #[serde(skip)]
    pub at: S7Address,
}

/// Is this a parameter or recipe DB by its name? `CipRecipe` is not one:
/// its slots also hold results of the running CIP.
pub fn is_parameter_db(name: &str) -> bool {
    name.ends_with("Par") || name.contains("_Par_") || name.ends_with("_Recipes")
}

/// Values in the `BEGIN` part of every data block: DB key -> member path -> literal.
///
/// Expects one assignment per line, as STEP 7 generates it.
pub fn values(awl: &str) -> HashMap<String, HashMap<String, String>> {
    let mut out: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut db: Option<String> = None;
    let mut begun = false;
    for line in awl.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("DATA_BLOCK ") {
            db = Some(rest.trim().trim_matches('"').to_string());
            begun = false;
        } else if line == "END_DATA_BLOCK" {
            db = None;
        } else if line == "BEGIN" {
            begun = true;
        } else if let (Some(key), true) = (&db, begun) {
            if let Some((path, value)) = line.split_once(":=") {
                let value = value.trim().trim_end_matches(';').trim_end();
                let path = path.replace([' ', '"'], "");
                out.entry(key.clone())
                    .or_default()
                    .insert(path, value.to_string());
            }
        }
    }
    out
}

/// Parameters of the DBs for which `wanted` is true. Spare members are left out.
pub fn list(
    dbs: &[DbLayout],
    values: &HashMap<String, HashMap<String, String>>,
    wanted: impl Fn(&DbLayout) -> bool,
) -> Vec<Parameter> {
    let mut out = Vec::new();
    for db in dbs.iter().filter(|d| d.number.is_some() && wanted(d)) {
        let vals = values.get(&db.name).or_else(|| {
            let number = db.number?;
            values.get(&format!("DB {number}"))
        });
        let of_unit = is_unit_db(&db.name);
        for m in &db.members {
            if m.path.split('.').any(is_spare) || is_working_copy(&m.path) {
                continue;
            }
            let (object, name) = match m.path.split_once('.') {
                Some((first, rest)) if !of_unit || is_tag(first) => (first, rest),
                _ => (db.name.trim_end_matches("_Par"), m.path.as_str()),
            };
            let dt = m.address.data_type;
            out.push(Parameter {
                db: db.name.clone(),
                object: object.to_string(),
                name: name.to_string(),
                address: m.address.to_string(),
                data_type: dt.to_string(),
                unit: unit(&m.comment),
                value: vals
                    .and_then(|v| v.get(&m.path))
                    .map(|v| plain_value(v, dt)),
                counter: m.comment.contains("since last reset"),
                description: m.comment.clone(),
                at: m.address.clone(),
            });
        }
    }
    out
}

/// Templates and objects for the parameters; counters are left out.
///
/// Objects with the same members at the same offsets share a template (`TP_Valve_Par`,
/// `TP_TA_Par`, ...). An object is called `<device>_Par`, so that `PV300621` itself stays
/// free for the valve. The name does not depend on the parent: the backups are stored
/// under it, so a library with parents can be loaded over one without.
///
/// `parent` gives the object to put the parameters of a device under, from the DB and
/// [`Parameter::object`] (see [`status_object`]); without one they go in the area.
pub fn library(
    params: &[Parameter],
    opts: &Options,
    parent: impl Fn(&str, &str) -> Option<String>,
) -> Conversion {
    let mut objects: BTreeMap<(&str, &str), Vec<&Parameter>> = BTreeMap::new();
    for p in params.iter().filter(|p| !p.counter) {
        objects.entry((&p.db, &p.object)).or_default().push(p);
    }
    let mut out = Conversion::default();
    // (family, attributes, template name) and the number of templates per family.
    let mut known: Vec<(String, Vec<Attribute>, String)> = Vec::new();
    let mut count: HashMap<String, usize> = HashMap::new();
    let mut names = HashSet::new();
    for ((db, object), list) in objects {
        let Some(base) = list.iter().map(|p| p.at.start).min() else {
            continue;
        };
        let family = family(db);
        let mut used = HashSet::new();
        let attributes: Vec<Attribute> = list
            .iter()
            .map(|p| {
                let mut name = identifier(&p.name);
                while !used.insert(name.clone()) {
                    name.push('_');
                }
                let mut a = Attribute::new(name, p.at.data_type)
                    .io(io(&p.at, base))
                    .scan_group(PARAMETER_GROUP)
                    .parameter();
                if !p.unit.is_empty() {
                    a = a.unit(p.unit.clone());
                }
                a.description.clone_from(&p.description);
                if db.ends_with("_Recipes") {
                    // A recipe from Skipper can be put here, in a simulation only.
                    a = a.simulated_command(Operate::new("recipe.download", Confirm::Confirm));
                }
                a
            })
            .collect();
        let same = known
            .iter()
            .find(|(f, a, _)| *f == family && *a == attributes);
        let template = if let Some((_, _, name)) = same {
            name.clone()
        } else {
            let n = count.entry(family.clone()).or_default();
            *n += 1;
            let name = match *n {
                1 => format!("TP_{family}"),
                n => format!("TP_{family}_{n}"),
            };
            let level = if is_unit_db(db) {
                EquipmentLevel::EquipmentModule
            } else {
                EquipmentLevel::ControlModule
            };
            let mut t = Template::new(name.clone(), level).param("db").param("base");
            t.description = format!("PLC parameters, layout as in {db}");
            t.attributes.clone_from(&attributes);
            out.templates.push(t);
            known.push((family, attributes, name.clone()));
            name
        };
        let mut name = if is_unit_db(db) {
            identifier(db)
        } else {
            format!("{}_Par", identifier(object))
        };
        while !names.insert(name.clone()) {
            name.push('_');
        }
        let mut i = Instance::new(name, template)
            .on_device(&opts.device)
            .param("db", list[0].at.db)
            .param("base", base);
        i.parent = parent(db, object).or_else(|| opts.area.clone());
        out.instances.push(i);
    }
    out
}

/// The object with the status of the device or unit that the parameters are of:
/// `PV300621` for its struct in `Valve_Par_300-302`, `TA100100` for `TA100100_Par`.
pub fn status_object(
    units: &[Instance],
    modules: &control_modules::Conversion,
    db: &str,
    object: &str,
) -> Option<String> {
    if is_unit_db(db) {
        let unit = db.split('_').next()?;
        return units
            .iter()
            .find(|i| i.name.eq_ignore_ascii_case(unit))
            .map(|i| i.name.clone());
    }
    let (kind, _) = db.split_once("_Par")?;
    modules
        .object_name(&format!("{kind}_S"), object)
        .map(str::to_string)
}

/// `Valve_Par_110xxx` -> `Valve_Par`, `TA100100_Par` -> `TA_Par`.
fn family(db: &str) -> String {
    let f = match db.split_once('_') {
        Some((unit, rest)) if is_tag(unit) => {
            format!(
                "{}_{rest}",
                unit.trim_end_matches(|c: char| !c.is_ascii_uppercase())
            )
        }
        _ => db
            .split_once("_Par_")
            .map_or_else(|| db.to_string(), |(d, _)| format!("{d}_Par")),
    };
    identifier(&f)
}

/// A name Skipper accepts: `Lim[1].Hi` -> `Lim_1_Hi`.
fn identifier(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_');
    if out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        out.to_string()
    } else {
        format!("P{out}")
    }
}

/// `DB414.DBW344` -> `DB{db}.DBW{base+6}`.
fn io(a: &S7Address, base: u32) -> String {
    let start = match a.start - base {
        0 => "{base}".to_string(),
        n => format!("{{base+{n}}}"),
    };
    let text = a.to_string();
    let letter = text
        .split_once(".DB")
        .and_then(|(_, r)| r.chars().next())
        .unwrap_or('B');
    match a.data_type {
        DataType::Bool => format!("DB{{db}}.DBX{start}.{}", a.bit),
        _ => format!("DB{{db}}.DB{letter}{start}"),
    }
}

/// `TA100100_Par` belongs to one unit, `Valve_Par_110xxx` to many devices.
fn is_unit_db(name: &str) -> bool {
    name.split('_').next().is_some_and(is_tag)
}

/// `ActiveRecipe`, `QueuedRecipe`, `Stack2Recipe`: copies the PLC makes for each batch.
fn is_working_copy(path: &str) -> bool {
    let first = path.split('.').next().unwrap_or(path);
    first
        .strip_suffix("Recipe")
        .is_some_and(|k| ["Active", "Queued"].contains(&k) || k.starts_with("Stack"))
}

fn is_spare(part: &str) -> bool {
    part.get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("spare"))
}

/// Plant tag: 2-4 letters and 6 digits, optionally a suffix letter (`LIC123407B`).
fn is_tag(s: &str) -> bool {
    let digits = s.trim_start_matches(|c: char| c.is_ascii_uppercase());
    let letters = s.len() - digits.len();
    let rest = digits.trim_start_matches(|c: char| c.is_ascii_digit());
    (2..=4).contains(&letters)
        && digits.len() - rest.len() == 6
        && rest.len() <= 1
        && rest.chars().all(|c| c.is_ascii_uppercase())
}

/// Text between the last pair of square brackets that closes the comment.
fn unit(comment: &str) -> String {
    comment
        .trim_end()
        .strip_suffix(']')
        .and_then(|c| c.rsplit_once('['))
        .map(|(_, u)| u.trim().to_string())
        .unwrap_or_default()
}

/// `4.000000e+04` -> `40000`, `L#12` -> `12`; other literals as written.
fn plain_value(v: &str, dt: DataType) -> String {
    match dt {
        DataType::Real => v
            .parse::<f32>()
            .map_or_else(|_| v.to_string(), |f| f.to_string()),
        DataType::DInt => v.strip_prefix("L#").unwrap_or(v).to_string(),
        _ => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layouts, symbols, Source};
    use skipper_model::Access;

    const AWL: &str = r#"
TYPE "_STD_Valve_Par"
  STRUCT
   SMP : BOOL ;	//SMP  valve
   Main_op_count : INT ;	//Main operations counter since last reset
   Act_Del : INT  := 2;	//Delay to activate [s]
   SpareInt1 : INT ;
  END_STRUCT ;
END_TYPE
DATA_BLOCK "Valve_Par_300-302"
  STRUCT
   PV300621 : "_STD_Valve_Par";
   Reset_227K1 : "_STD_Valve_Par";
   Spare1 : "_STD_Valve_Par";
  END_STRUCT ;
BEGIN
   PV300621.SMP := TRUE;
   PV300621.Main_op_count := 141;
   PV300621.Act_Del := 10;
   PV300621.SpareInt1 := 0;
   Spare1.Act_Del := 2;
END_DATA_BLOCK
DATA_BLOCK "TA100100_Par"
  STRUCT
   Level : REAL  := 1.0e+00;	//High level limit [l]
   Lim : ARRAY  [1 .. 2 ] OF DINT ;
  END_STRUCT ;
BEGIN
   Level := 4.000000e+04;
   Lim[1] := L#-7;
END_DATA_BLOCK
DATA_BLOCK "WW200500_Recipes"
  STRUCT
   ActiveRecipe : STRUCT
    Temp : REAL ;	//Setpoint [C]
   END_STRUCT ;
   Recipe01 : STRUCT
    Temp : REAL ;	//Setpoint [C]
   END_STRUCT ;
  END_STRUCT ;
BEGIN
   Recipe01.Temp := 7.250000e+01;
END_DATA_BLOCK
DATA_BLOCK "Other"
  STRUCT
   X : INT ;
  END_STRUCT ;
BEGIN
   X := 1;
END_DATA_BLOCK
"#;

    fn params(wanted: fn(&DbLayout) -> bool) -> Vec<Parameter> {
        let syms = symbols::parse(
            "126,Valve_Par_300-302       DB    414   DB    414\n\
             126,TA100100_Par            DB   1202   DB   1202\n\
             126,WW200500_Recipes        DB   5504   DB   5504\n\
             126,Other                   DB      9   DB      9\n",
        );
        let (dbs, problems) = layouts(&Source::parse(AWL).expect("valid AWL"), &syms);
        assert!(problems.is_empty(), "{problems:?}");
        list(&dbs, &values(AWL), wanted)
    }

    #[test]
    fn lists_parameters_with_object_unit_and_value() {
        let p: Vec<_> = params(|d| is_parameter_db(&d.name) && !d.name.ends_with("Recipes"))
            .into_iter()
            .filter(|p| p.object != "Reset_227K1")
            .collect();
        let short: Vec<_> = p
            .iter()
            .map(|p| {
                (
                    p.object.as_str(),
                    p.name.as_str(),
                    p.value.as_deref(),
                    p.unit.as_str(),
                )
            })
            .collect();
        assert_eq!(
            short,
            [
                ("PV300621", "SMP", Some("TRUE"), ""),
                ("PV300621", "Main_op_count", Some("141"), ""),
                ("PV300621", "Act_Del", Some("10"), "s"),
                ("TA100100", "Level", Some("40000"), "l"),
                ("TA100100", "Lim[1]", Some("-7"), ""),
                // Not in the BEGIN part: no value rather than a guess.
                ("TA100100", "Lim[2]", None, ""),
            ]
        );
        assert_eq!(p[2].address, "DB414.DBW4:INT");
        assert_eq!(
            p.iter().map(|p| p.counter).collect::<Vec<_>>(),
            [false, true, false, false, false, false]
        );
    }

    #[test]
    fn object_is_the_unit_or_the_device_struct() {
        let first = |db: fn(&DbLayout) -> bool, name: &str| {
            let p = params(db).into_iter().find(|p| p.name == name);
            p.map(|p| p.object)
        };
        // A device whose name is not a plant tag.
        let all = params(|d| d.name.starts_with("Valve"));
        assert!(all.iter().any(|p| p.object == "Reset_227K1"));
        // Recipes of a unit stay under the unit.
        assert_eq!(
            first(|d| d.name.ends_with("Recipes"), "Recipe01.Temp").as_deref(),
            Some("WW200500_Recipes")
        );
    }

    #[test]
    fn library_resolves_to_the_addresses_in_the_plc() {
        let list = params(|d| is_parameter_db(&d.name));
        let lib = library(
            &list,
            &Options {
                device: "PLC1".into(),
                area: None,
            },
            |_, _| None,
        );
        // Both valves share one template.
        let names: Vec<_> = lib.templates.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["TP_TA_Par", "TP_Valve_Par", "TP_WW_Recipes"]);
        assert!(!list.iter().any(|p| p.name.starts_with("ActiveRecipe")));
        let r = skipper_model::Resolver::new(&lib.templates, &lib.instances)
            .unwrap_or_else(|e| panic!("{e}"));
        let tags = r.all_tags().unwrap_or_else(|e| panic!("{e}"));
        assert!(tags.iter().all(|t| t.parameter));
        // Recipes can be written in a simulation; every other setting is read-only.
        for t in &lib.templates {
            let access = match t.name.as_str() {
                "TP_WW_Recipes" => Access::Simulation,
                _ => Access::Read,
            };
            assert!(
                t.attributes.iter().all(|a| a.access == access),
                "{}",
                t.name
            );
        }
        let got: std::collections::BTreeSet<String> = tags
            .iter()
            .filter_map(|t| t.address.as_ref().map(ToString::to_string))
            .collect();
        let want = list.iter().filter(|p| !p.counter);
        assert_eq!(got, want.map(|p| p.address.clone()).collect());
        assert!(tags.iter().any(|t| t.name == "TA100100_Par.Lim_2"));
        assert!(!tags.iter().any(|t| t.name.contains("op_count")));
    }

    #[test]
    fn parameters_go_under_the_object_with_the_status() {
        let mut modules = control_modules::Conversion::default();
        for (db, tag, name) in [
            ("Valve_S", "PV300621", "pv300621"),
            ("AI_S", "FT100101", "FT100101"),
            ("FQ_S", "FT100101", "FT100101_FQ"),
        ] {
            modules.report.push(control_modules::KindReport {
                db: db.into(),
                names: [(tag.to_string(), name.to_string())].into(),
                ..Default::default()
            });
        }
        let units = [Instance::new("TA100100", "TP_Tank")];
        let under = |db: &str, object: &str| status_object(&units, &modules, db, object);
        assert_eq!(
            under("Valve_Par_300-302", "PV300621").as_deref(),
            Some("pv300621")
        );
        assert_eq!(under("AI_Par", "FT100101").as_deref(), Some("FT100101"));
        assert_eq!(under("FQ_Par", "FT100101").as_deref(), Some("FT100101_FQ"));
        assert_eq!(
            under("TA100100_Par", "TA100100").as_deref(),
            Some("TA100100")
        );
        assert_eq!(under("WW200500_Recipes", "WW200500"), None);
        assert_eq!(under("Valve_Par_300-302", "Reset_227K1"), None);

        let list = params(|d| is_parameter_db(&d.name));
        let opts = Options {
            device: "PLC1".into(),
            area: Some("Hall".into()),
        };
        let loose = library(&list, &opts, |_, _| None);
        let lib = library(&list, &opts, under);
        let names = |c: &Conversion| -> Vec<String> {
            c.instances.iter().map(|i| i.name.clone()).collect()
        };
        assert_eq!(names(&loose), names(&lib));
        let parent = |n: &str| {
            let i = lib.instances.iter().find(|i| i.name == n);
            i.and_then(|i| i.parent.clone())
        };
        assert_eq!(parent("PV300621_Par").as_deref(), Some("pv300621"));
        assert_eq!(parent("Reset_227K1_Par").as_deref(), Some("Hall"));
    }

    #[test]
    fn recognises_plant_tags() {
        for t in ["PV300621", "LIC123407B", "PU110110"] {
            assert!(is_tag(t), "{t}");
        }
        for t in ["Recipe00", "Tank", "PV1746", "PV3006211", "pv174621"] {
            assert!(!is_tag(t), "{t}");
        }
    }
}
