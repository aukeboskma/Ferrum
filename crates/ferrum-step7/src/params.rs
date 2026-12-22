//! Parameter list of a Tetra Pak PlantMaster program: every member of the parameter DBs
//! (`Valve_Par_110xxx`, `Motor_Par`, `TA111100_Par`, ...) with its address and the value
//! it has in the AWL source.
//!
//! The values are those of the offline project (or of the last upload), not live ones.

use std::collections::HashMap;

use ferrum_core::DataType;
use serde::Serialize;

use crate::awl::DbLayout;

/// One parameter of one object.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Parameter {
    pub db: String,
    /// `PV110204` in a DB shared by many devices, `TA111100` for `TA111100_Par`.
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
}

/// Is this a parameter DB by the PlantMaster naming?
pub fn is_parameter_db(name: &str) -> bool {
    name.ends_with("Par") || name.contains("_Par_")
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
        // `TA111100_Par` belongs to one unit; `DI_Par` has a struct per device.
        let of_unit = db.name.split('_').next().is_some_and(is_tag);
        for m in &db.members {
            if m.path.split('.').any(is_spare) {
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
            });
        }
    }
    out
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

    const AWL: &str = r#"
TYPE "_STD_Valve_Par"
  STRUCT
   SMP : BOOL ;	//SMP  valve
   Main_op_count : INT ;	//Main operations counter since last reset
   Act_Del : INT  := 2;	//Delay to activate [s]
   SpareInt1 : INT ;
  END_STRUCT ;
END_TYPE
DATA_BLOCK "Valve_Par_174-176"
  STRUCT
   PV174621 : "_STD_Valve_Par";
   Reset_227K1 : "_STD_Valve_Par";
   Spare1 : "_STD_Valve_Par";
  END_STRUCT ;
BEGIN
   PV174621.SMP := TRUE;
   PV174621.Main_op_count := 141;
   PV174621.Act_Del := 10;
   PV174621.SpareInt1 := 0;
   Spare1.Act_Del := 2;
END_DATA_BLOCK
DATA_BLOCK "TA111100_Par"
  STRUCT
   Level : REAL  := 1.0e+00;	//High level limit [l]
   Lim : ARRAY  [1 .. 2 ] OF DINT ;
  END_STRUCT ;
BEGIN
   Level := 4.000000e+04;
   Lim[1] := L#-7;
END_DATA_BLOCK
DATA_BLOCK "WW123500_Recipes"
  STRUCT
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
            "126,Valve_Par_174-176       DB    414   DB    414\n\
             126,TA111100_Par            DB   1202   DB   1202\n\
             126,WW123500_Recipes        DB   5504   DB   5504\n\
             126,Other                   DB      9   DB      9\n",
        );
        let (dbs, problems) = layouts(&Source::parse(AWL).expect("valid AWL"), &syms);
        assert!(problems.is_empty(), "{problems:?}");
        list(&dbs, &values(AWL), wanted)
    }

    #[test]
    fn lists_parameters_with_object_unit_and_value() {
        let p: Vec<_> = params(|d| is_parameter_db(&d.name))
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
                ("PV174621", "SMP", Some("TRUE"), ""),
                ("PV174621", "Main_op_count", Some("141"), ""),
                ("PV174621", "Act_Del", Some("10"), "s"),
                ("TA111100", "Level", Some("40000"), "l"),
                ("TA111100", "Lim[1]", Some("-7"), ""),
                // Not in the BEGIN part: no value rather than a guess.
                ("TA111100", "Lim[2]", None, ""),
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
            Some("WW123500_Recipes")
        );
    }

    #[test]
    fn recognises_plant_tags() {
        for t in ["PV174621", "LIC123407B", "PU110110"] {
            assert!(is_tag(t), "{t}");
        }
        for t in ["Recipe00", "Tank", "PV1746", "PV1746211", "pv174621"] {
            assert!(!is_tag(t), "{t}");
        }
    }
}
