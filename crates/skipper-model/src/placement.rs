//! Which node reads which PLC, when the PLCs are spread over several nodes.
//!
//! A node is a server or a redundant pair of servers. Every PLC belongs to one node; the
//! *default* node has every PLC that is not assigned. Tags follow their PLC. An object
//! lives on the node that has most of its tags; its batch runs there, and its scripts too
//! unless there is a script server.

use crate::deploy::Model;
use crate::resolve::{ModelError, ResolvedTag, Resolver};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The assignment as it was at a deployment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub default_node: String,
    /// PLC -> node, only for PLCs that are not on the default node.
    #[serde(default)]
    pub devices: BTreeMap<String, String>,
    /// Script server (or pair) that runs the scripts of all objects, with the values of all
    /// nodes. `None`: every node runs the scripts of its own objects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts: Option<String>,
}

impl Placement {
    /// The node that reads `device`.
    pub fn owner(&self, device: &str) -> &str {
        self.devices
            .get(device)
            .map_or(self.default_node.as_str(), String::as_str)
    }

    /// The node of a tag; a tag without a PLC goes with its object, unless it is calculated.
    fn owner_of<'a>(&'a self, t: &ResolvedTag) -> Option<&'a str> {
        t.device
            .as_deref()
            .filter(|_| t.address.is_some() || t.calc.is_some())
            .map(|d| self.owner(d))
    }

    /// The node of every object: where most of its tags are, or else the node of the
    /// object it is part of, or else the default node.
    pub fn homes<'a>(
        &'a self,
        model: &'a Model,
        tags: &[ResolvedTag],
    ) -> HashMap<&'a str, &'a str> {
        let mut count: HashMap<&str, BTreeMap<&str, usize>> = HashMap::new();
        // Where its values are calculated says nothing about where an object lives.
        for t in tags.iter().filter(|t| t.calc.is_none()) {
            if let Some(o) = self.owner_of(t) {
                *count
                    .entry(t.instance.as_str())
                    .or_default()
                    .entry(o)
                    .or_default() += 1;
            }
        }
        // On a tie the first name, so that every node comes to the same answer.
        let own = |name: &str| {
            count.get(name).and_then(|c| {
                c.iter()
                    .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                    .map(|(node, _)| self.interned(node))
            })
        };
        let parents: HashMap<&str, Option<&str>> = model
            .instances
            .iter()
            .map(|i| (i.name.as_str(), i.parent.as_deref()))
            .collect();
        model
            .instances
            .iter()
            .map(|i| {
                let (mut at, mut steps) = (Some(i.name.as_str()), 0);
                let mut home = None;
                while let (Some(name), None, true) = (at, home, steps < 64) {
                    home = own(name);
                    at = parents.get(name).copied().flatten();
                    steps += 1;
                }
                (i.name.as_str(), home.unwrap_or(self.default_node.as_str()))
            })
            .collect()
    }

    /// The same name with the lifetime of the placement.
    fn interned(&self, node: &str) -> &str {
        self.devices
            .values()
            .find(|n| *n == node)
            .map_or(self.default_node.as_str(), String::as_str)
    }

    /// The node of a tag, given [`Self::homes`].
    pub fn node_of<'a>(&'a self, t: &ResolvedTag, homes: &HashMap<&str, &'a str>) -> &'a str {
        self.owner_of(t)
            .or_else(|| homes.get(t.instance.as_str()).copied())
            .unwrap_or(self.default_node.as_str())
    }
}

/// A script or a batch that needs a tag of a PLC that another node reads: it gets no value there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Crossing {
    pub object: String,
    /// Script name; `None` for the batch binding.
    pub script: Option<String>,
    pub node: String,
    pub tag: String,
    pub tag_node: String,
}

/// Everything that would need values of another node.
pub fn crossings(model: &Model, placement: &Placement) -> Result<Vec<Crossing>, ModelError> {
    let r = Resolver::new(&model.templates, &model.instances)?;
    let tags = r.all_tags()?;
    let homes = placement.homes(model, &tags);
    let nodes: HashMap<&str, &str> = tags
        .iter()
        .map(|t| (t.name.as_str(), placement.node_of(t, &homes)))
        .collect();
    let mut out = BTreeSet::new();
    let mut check = |object: &str, script: Option<&str>, tag: &str| {
        let home = homes.get(object).copied().unwrap_or_default();
        if let Some(other) = nodes.get(tag).filter(|n| **n != home) {
            out.insert(Crossing {
                object: object.to_string(),
                script: script.map(str::to_string),
                node: home.to_string(),
                tag: tag.to_string(),
                tag_node: other.to_string(),
            });
        }
    };
    // A script server has the values of all nodes.
    let scripts = match &placement.scripts {
        Some(_) => Vec::new(),
        None => r.all_scripts()?,
    };
    for s in scripts {
        let name = s.id.strip_prefix(&format!("{}.", s.instance));
        for tag in s
            .on_change
            .iter()
            .map(String::as_str)
            .chain(quoted(&s.code))
        {
            // In a script an object can name its own attributes without the object.
            check(&s.instance, name, tag);
            check(&s.instance, name, &format!("{}.{tag}", s.instance));
        }
    }
    for (unit, tags) in crate::runtime::batch_units(model)? {
        for (_, tag) in tags {
            check(&unit, None, &tag);
        }
    }
    Ok(out.into_iter().collect())
}

/// Texts between quotes in a script: the names of tags are among them.
fn quoted(code: &str) -> impl Iterator<Item = &str> {
    code.lines().flat_map(|line| {
        ['"', '\'']
            .into_iter()
            .flat_map(move |q| line.split(q).skip(1).step_by(2))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribute, EquipmentLevel as L, Instance, Script, Template, Trigger};
    use skipper_core::DataType;

    fn model() -> Model {
        let mut tank = Template::new("Tank", L::Unit)
            .param("db")
            .attr(Attribute::new("Level", DataType::Real).io("DB{db}.DBD0"))
            .attr(Attribute::new("Temp", DataType::Real).io("DB{db}.DBD4"));
        tank.scripts.push(Script::new(
            "Sum",
            Trigger::Interval { ms: 1000 },
            "x = read('TA100200.Level') + read(\"Level\")",
        ));
        let tank_at = |n: &str, d: &str| {
            Instance::new(n, "Tank")
                .in_parent("Tanks")
                .param("db", 1)
                .on_device(d)
        };
        Model {
            templates: vec![Template::new("Area", L::Area), tank],
            instances: vec![
                Instance::new("Tanks", "Area"),
                tank_at("TA100100", "PLC1"),
                tank_at("TA100200", "PLC2"),
            ],
            devices: Vec::new(),
        }
    }

    fn placement() -> Placement {
        Placement {
            default_node: "plc-1".into(),
            devices: [("PLC2".to_string(), "plc-2".to_string())].into(),
            scripts: None,
        }
    }

    #[test]
    fn objects_follow_their_plc() {
        let (m, p) = (model(), placement());
        let r = Resolver::new(&m.templates, &m.instances).expect("model");
        let tags = r.all_tags().expect("tags");
        let homes = p.homes(&m, &tags);
        assert_eq!(homes["TA100100"], "plc-1");
        assert_eq!(homes["TA100200"], "plc-2");
        assert_eq!(homes["Tanks"], "plc-1");
        assert_eq!(p.owner("PLC9"), "plc-1");
        for t in &tags {
            assert_eq!(p.node_of(t, &homes), homes[t.instance.as_str()]);
        }
    }

    #[test]
    fn a_script_that_needs_another_node_is_reported() {
        let c = crossings(&model(), &placement()).expect("crossings");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].object, "TA100100");
        assert_eq!(c[0].script.as_deref(), Some("Sum"));
        assert_eq!(c[0].tag, "TA100200.Level");
        assert_eq!(c[0].tag_node, "plc-2");
        let apart = Placement {
            scripts: Some("script-1".into()),
            ..placement()
        };
        assert!(crossings(&model(), &apart).expect("crossings").is_empty());
        let alone = Placement {
            default_node: "plc-1".into(),
            ..Default::default()
        };
        assert!(crossings(&model(), &alone).expect("crossings").is_empty());
    }
}
