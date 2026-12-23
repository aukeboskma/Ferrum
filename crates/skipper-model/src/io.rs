//! The central I/O list: every PLC address once, under a tag name.
//!
//! An attribute that is linked to the list has `@<tag name>` as its `io` instead of an
//! address, on the template or as an override. `{name}` is the name of the object and the
//! object's parameters work as in addresses, so one template attribute with `@{name}.PV`
//! links every object of that template.
//!
//! The list is not part of a deployment. When an object is saved, the device and address
//! behind each of its links are copied into [`Instance::io_links`]; that copy is versioned
//! and deployed with the object, so a changed address in the list goes live by deploying,
//! like every other change.

use crate::object::{Instance, Template};
use crate::resolve::{expand, ModelError, Resolver};
use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use skipper_s7::S7Address;
use std::collections::{BTreeMap, HashMap};

/// Marks an `io` text as a link to the I/O list.
pub const LINK_PREFIX: char = '@';

/// Longest tag name in the list.
const MAX_NAME: usize = 200;

/// One line of the I/O list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IoPoint {
    pub name: String,
    /// PLC the address is in.
    pub device: String,
    /// STEP 7 address without a data type, e.g. `DB10.DBD4`.
    pub address: String,
    pub data_type: DataType,
    #[serde(default)]
    pub description: String,
}

/// What a linked attribute pointed at when its object was saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoLink {
    pub tag: String,
    pub device: String,
    /// Address with the data type of the I/O point, e.g. `DB10.DBD4:REAL`.
    pub address: String,
}

impl IoPoint {
    /// Trim the texts, bring the address in its usual spelling and check everything.
    pub fn normalized(&self) -> Result<IoPoint, String> {
        let name = self.name.trim().to_string();
        check_name(&name)?;
        let device = self.device.trim().to_string();
        if !crate::resolve::valid_name(&device) {
            return Err(format!("I/O tag `{name}`: `{device}` is not a PLC name"));
        }
        let address = self
            .address
            .split(':')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase()
            .replace(char::is_whitespace, "");
        let p = IoPoint {
            name,
            device,
            address,
            data_type: self.data_type,
            description: self.description.trim().to_string(),
        };
        p.parsed()
            .map_err(|e| format!("I/O tag `{}`: {e}", p.name))?;
        Ok(p)
    }

    /// The address together with the data type.
    pub fn parsed(&self) -> Result<S7Address, skipper_s7::AddressError> {
        format!("{}:{}", self.address, self.data_type).parse()
    }

    fn link(&self) -> IoLink {
        IoLink {
            tag: self.name.clone(),
            device: self.device.clone(),
            address: format!("{}:{}", self.address, self.data_type),
        }
    }
}

/// Tag names may hold everything STEP 7 symbols do (dots, brackets, spaces), except the
/// characters that mean something in an `io` text.
pub fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("an I/O tag has no name".into());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!(
            "I/O tag `{name}`: the name is longer than {MAX_NAME} characters"
        ));
    }
    if name.starts_with(LINK_PREFIX) || name.contains(|c: char| c.is_control() || "{}".contains(c))
    {
        return Err(format!(
            "I/O tag `{name}`: a name cannot start with `@` or contain `{{` or `}}`"
        ));
    }
    Ok(())
}

/// The tag (pattern) when `io` is a link to the I/O list.
pub fn link_pattern(io: &str) -> Option<&str> {
    io.trim().strip_prefix(LINK_PREFIX).map(str::trim)
}

/// Whether an attribute of type `attribute` can be linked to a point of type `point`.
/// The attribute's type decides how the bytes are read, so a WORD may be shown as INT.
pub fn compatible(point: DataType, attribute: DataType) -> bool {
    use DataType::*;
    match (point, attribute) {
        (Bool, Bool) | (String(_), String(_)) => true,
        (Bool | String(_), _) | (_, Bool | String(_)) => false,
        (a, b) => a.byte_size() == b.byte_size(),
    }
}

/// A link of one attribute, before it is looked up in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Index in the list of instances.
    pub instance: usize,
    pub attribute: String,
    pub tag: String,
}

/// All links to the I/O list in a model.
pub fn wanted(templates: &[Template], instances: &[Instance]) -> Result<Vec<Wanted>, ModelError> {
    let r = Resolver::new(templates, &[])?;
    // Per template: attributes whose own `io` is a link.
    let mut linked: HashMap<&str, Vec<(String, String)>> = HashMap::new();
    let mut out = Vec::new();
    for (n, inst) in instances.iter().enumerate() {
        let from_template = match linked.get(inst.template.as_str()) {
            Some(l) => l,
            None => {
                let (attrs, _) = r.effective(&inst.template)?;
                let l = attrs
                    .into_iter()
                    .filter_map(|a| {
                        let tag = a.io.as_deref().and_then(link_pattern)?.to_string();
                        Some((a.name, tag))
                    })
                    .collect();
                linked.entry(inst.template.as_str()).or_insert(l)
            }
        };
        let own: Vec<(&String, &str)> = inst
            .overrides
            .iter()
            .filter_map(|(a, o)| Some((a, link_pattern(o.io.as_deref()?)?)))
            .collect();
        if from_template.is_empty() && own.is_empty() {
            continue;
        }
        let mut params = inst.parameters.clone();
        params
            .entry("name".to_string())
            .or_insert_with(|| inst.name.clone());
        let inherited = from_template
            .iter()
            .filter(|(a, _)| inst.overrides.get(a).is_none_or(|o| o.io.is_none()))
            .map(|(a, t)| (a, t.as_str()));
        for (attribute, pattern) in own.into_iter().chain(inherited) {
            let tag = expand(pattern, &params).map_err(|msg| ModelError::Io {
                instance: inst.name.clone(),
                attribute: attribute.clone(),
                msg,
            })?;
            out.push(Wanted {
                instance: n,
                attribute: attribute.clone(),
                tag,
            });
        }
    }
    Ok(out)
}

/// Fill [`Instance::io_links`] of every instance from the list. Returns the links whose tag
/// is not in the list; those attributes stay without an address.
pub fn link(
    instances: &mut [Instance],
    wanted: Vec<Wanted>,
    points: &HashMap<String, IoPoint>,
) -> Vec<Wanted> {
    for i in instances.iter_mut() {
        i.io_links = BTreeMap::new();
    }
    let mut missing = Vec::new();
    for w in wanted {
        match points.get(&w.tag) {
            Some(p) => {
                instances[w.instance].io_links.insert(w.attribute, p.link());
            }
            None => missing.push(w),
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{Attribute, AttributeOverride};
    use crate::resolve::resolve_instance;
    use crate::EquipmentLevel as L;

    fn point(name: &str, device: &str, address: &str, data_type: DataType) -> IoPoint {
        IoPoint {
            name: name.into(),
            device: device.into(),
            address: address.into(),
            data_type,
            description: String::new(),
        }
    }

    fn model() -> (Vec<Template>, Vec<Instance>) {
        let t = Template::new("Valve", L::ControlModule)
            .attr(Attribute::new("Open", DataType::Bool).io("@{name}.Open"))
            .attr(Attribute::new("Pos", DataType::Int).io("@{name}.Pos"))
            .attr(Attribute::new("Direct", DataType::Bool).io("DB1.DBX0.0"));
        let mut b = Instance::new("YV2", "Valve").on_device("PLC1");
        for (a, io) in [("Pos", "@Elsewhere [2]"), ("Open", "")] {
            b.overrides.insert(
                a.into(),
                AttributeOverride {
                    io: Some(io.into()),
                    ..Default::default()
                },
            );
        }
        (
            vec![t],
            vec![Instance::new("YV1", "Valve").on_device("PLC1"), b],
        )
    }

    fn list(p: &[IoPoint]) -> HashMap<String, IoPoint> {
        p.iter().map(|p| (p.name.clone(), p.clone())).collect()
    }

    #[test]
    fn normalizes_and_checks() {
        let p = point(" YV1.Open ", "PLC1", "db10.dbx 4.0:BOOL", DataType::Bool);
        let n = p.normalized().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            (n.name.as_str(), n.address.as_str()),
            ("YV1.Open", "DB10.DBX4.0")
        );
        for bad in [
            point("", "PLC1", "MW0", DataType::Word),
            point("@a", "PLC1", "MW0", DataType::Word),
            point("a{b}", "PLC1", "MW0", DataType::Word),
            point("a", "", "MW0", DataType::Word),
            point("a", "PLC1", "MW0", DataType::Real),
            point("a", "PLC1", "", DataType::Bool),
        ] {
            assert!(bad.normalized().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn links_by_pattern_and_override() {
        let (t, mut i) = model();
        let w = wanted(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let points = list(&[
            point("YV1.Open", "PLC1", "DB5.DBX0.1", DataType::Bool),
            point("Elsewhere [2]", "PLC2", "DB6.DBW2", DataType::Word),
        ]);
        let missing = link(&mut i, w, &points);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].tag, "YV1.Pos");

        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let at = |n: usize| -> Vec<(Option<String>, Option<String>)> {
            resolve_instance(&r, &i[n])
                .unwrap_or_else(|e| panic!("{e}"))
                .iter()
                .map(|t| {
                    (
                        t.device.clone(),
                        t.address.as_ref().map(ToString::to_string),
                    )
                })
                .collect()
        };
        let some = |d: &str, a: &str| (Some(d.to_string()), Some(a.to_string()));
        let one = at(0);
        assert_eq!(one[0], some("PLC1", "DB5.DBX0.1"));
        assert_eq!(one[1].1, None, "not in the list: no address");
        assert_eq!(one[2], some("PLC1", "DB1.DBX0.0"), "direct addresses stay");
        let two = at(1);
        assert_eq!(two[0].1, None, "disconnected on this object");
        assert_eq!(two[1], some("PLC2", "DB6.DBW2:INT"), "own PLC, own type");
    }

    #[test]
    fn refuses_another_size() {
        let (t, mut i) = model();
        let w = wanted(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let points = list(&[point("YV1.Pos", "PLC1", "DB5.DBD0", DataType::Real)]);
        link(&mut i, w, &points);
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            resolve_instance(&r, &i[0]),
            Err(ModelError::Io { attribute, .. }) if attribute == "Pos"
        ));
    }

    #[test]
    fn needs_no_device_on_the_object() {
        let t = vec![Template::new("T", L::ControlModule)
            .attr(Attribute::new("A", DataType::Bool).io("@{name}"))];
        let mut i = vec![Instance::new("X1", "T")];
        let w = wanted(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        link(
            &mut i,
            w,
            &list(&[point("X1", "PLC3", "M1.0", DataType::Bool)]),
        );
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let tags = resolve_instance(&r, &i[0]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(tags[0].device.as_deref(), Some("PLC3"));
    }
}
