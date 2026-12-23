//! Which objects belong to the report of a unit.
//!
//! * the unit and everything below it in the plant model (its phases);
//! * transfers from or to the unit: `<from>_<to>_Xfer`;
//! * control and equipment modules with the same section number (the first four digits of
//!   the tag). Valves and motors hang below the area, not below their unit.

use crate::api::ObjectInfo;
use std::collections::{HashMap, HashSet};

/// The section of a tag such as `PV100101`: 2 to 4 letters, then 6 digits of which the
/// first 4 are the section.
fn section(name: &str) -> Option<&str> {
    let letters = name.bytes().take_while(u8::is_ascii_alphabetic).count();
    let digits = name[letters..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    ((2..=4).contains(&letters) && digits == 6).then(|| &name[letters..letters + 4])
}

pub struct Scope {
    unit: String,
    all: HashSet<String>,
    inside: HashSet<String>,
}

impl Scope {
    pub fn new(objects: &[ObjectInfo], unit: &str) -> Scope {
        let by_name: HashMap<&str, &ObjectInfo> =
            objects.iter().map(|o| (o.name.as_str(), o)).collect();
        // The nearest unit above an object, or the object itself when it is one.
        let owner = |o: &ObjectInfo| {
            let mut at = Some(o);
            // The limit guards against a loop in the hierarchy.
            for _ in 0..32 {
                let Some(o) = at else { break };
                if o.name == unit || o.level == "unit" {
                    return Some(o.name.clone());
                }
                at = o.parent.as_deref().and_then(|p| by_name.get(p).copied());
            }
            None
        };
        let own_section = section(unit);
        let inside = objects
            .iter()
            .filter(|o| match owner(o) {
                Some(u) if u == unit => true,
                // A transfer hangs below one of its two units and belongs to both.
                _ if o.name.contains('_') => o.name.split('_').any(|part| part == unit),
                Some(_) => false,
                None => {
                    matches!(o.level.as_str(), "control_module" | "equipment_module")
                        && own_section.is_some()
                        && section(&o.name) == own_section
                }
            })
            .map(|o| o.name.clone())
            .chain([unit.to_string()])
            .collect();
        Scope {
            unit: unit.to_string(),
            all: objects.iter().map(|o| o.name.clone()).collect(),
            inside,
        }
    }

    /// Does the tag belong to the report? A tag without an object in the model (removed, or
    /// from a `[[plc]]` section) counts when its name starts with the unit.
    pub fn has(&self, tag: &str) -> bool {
        let mut name = tag;
        while let Some((object, _)) = name.rsplit_once('.') {
            if self.all.contains(object) {
                return self.inside.contains(object);
            }
            name = object;
        }
        self.is_own(tag)
    }

    /// An attribute of the unit itself.
    pub fn is_own(&self, tag: &str) -> bool {
        tag.strip_prefix(&self.unit)
            .is_some_and(|rest| rest.starts_with('.'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(name: &str, level: &str, parent: Option<&str>) -> ObjectInfo {
        ObjectInfo {
            name: name.into(),
            template: "T".into(),
            templates: vec![],
            template_version: "1.0.0".into(),
            version: "1.0.0".into(),
            parent: parent.map(Into::into),
            level: level.into(),
            description: String::new(),
            description_i18n: Default::default(),
        }
    }

    #[test]
    fn unit_phases_transfers_and_section() {
        let s = Scope::new(
            &[
                object("PLC1", "area", None),
                object("WW100100", "unit", Some("PLC1")),
                object("WW100100_Prod", "equipment_module", Some("WW100100")),
                object("WW100100_TA100200_Xfer", "equipment_module", Some("PLC1")),
                object(
                    "WW100101_WW100100_Xfer",
                    "equipment_module",
                    Some("WW100101"),
                ),
                object("PV100101", "control_module", Some("PLC1")),
                object("PV100201", "control_module", Some("PLC1")),
                // Same section, but it belongs to the other unit in that section.
                object("WW100101", "unit", Some("PLC1")),
                object("WW100101_Prod", "equipment_module", Some("WW100101")),
                object("PV100109", "control_module", Some("WW100101")),
                object("WW100101_TA100200_Xfer", "equipment_module", Some("PLC1")),
            ],
            "WW100100",
        );
        for t in [
            "WW100100.BatchID",
            "WW100100.Old.PV",
            "WW100100_Prod.State",
            "WW100100_TA100200_Xfer.Status",
            "WW100101_WW100100_Xfer.Status",
            "PV100101.Storing",
        ] {
            assert!(s.has(t), "{t}");
        }
        for t in [
            "PV100201.Storing",
            "WW100101.BatchID",
            "WW100101_Prod.State",
            "PV100109.Storing",
            "WW100101_TA100200_Xfer.Status",
            "PLC1.X",
            "WW1001001.X",
            "WW100100",
        ] {
            assert!(!s.has(t), "{t}");
        }
    }

    #[test]
    fn unit_without_a_model() {
        let s = Scope::new(&[], "FT01");
        assert!(s.has("FT01.TT.PV"));
        assert!(!s.has("FT02.TT.PV"));
    }

    #[test]
    fn sections() {
        assert_eq!(section("PV100101"), Some("1001"));
        assert_eq!(section("PV100101_X"), Some("1001"));
        assert_eq!(section("PV1001012"), None);
        assert_eq!(section("FT01"), None);
        assert_eq!(section("éé"), None);
    }
}
