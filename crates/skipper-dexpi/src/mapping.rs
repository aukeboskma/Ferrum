//! Turn an [`Inventory`] into Skipper instances using a [`Mapping`]: which template a DEXPI
//! class or ISA letter code becomes, and how the area/process cell hierarchy follows from tag numbers.
//!
//! The result has no PLC addresses (a P&ID does not know them); the engineer completes
//! `device` and the template parameters afterwards, e.g. in the CSV export.

use std::collections::{BTreeMap, HashMap, HashSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use skipper_model::{EquipmentLevel, Instance};

use crate::inventory::Inventory;

/// How DEXPI items become Skipper objects. Stored as TOML or JSON; the engineering GUI
/// edits the same structure.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    #[serde(default)]
    pub hierarchy: Option<Hierarchy>,
    /// DEXPI equipment class (e.g. `Tank`, `CentrifugalPump`) -> template.
    #[serde(default)]
    pub equipment: BTreeMap<String, String>,
    /// ISA letter code (e.g. `TT`, `LSHH`) -> template.
    #[serde(default)]
    pub instruments: BTreeMap<String, String>,
    /// DEXPI piping class (e.g. `OperatedValve`) -> template.
    #[serde(default)]
    pub components: BTreeMap<String, String>,
    /// Put an instrument below the equipment it measures on, when the template levels allow.
    #[serde(default = "yes")]
    pub instruments_below_equipment: bool,
    /// Parameter that records the DEXPI object id on each instance (empty: don't record).
    #[serde(default = "default_id_param")]
    pub id_parameter: String,
    /// Remove `-` from tag numbers, so `YV-110311` on the P&ID becomes object `YV110311`,
    /// the name used in the PLC, EPLAN and SCADA. The hierarchy pattern sees the result.
    #[serde(default = "yes")]
    pub strip_dashes: bool,
}

fn yes() -> bool {
    true
}

fn default_id_param() -> String {
    "dexpi_id".into()
}

/// Area and process cell instances (ISA-95) derived from the tag number with a regex.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hierarchy {
    /// Regex with named groups, e.g. `^[A-Z]+-(?P<area>\d{2})(?P<cell>\d{2})`.
    pub pattern: String,
    /// Name of the area instance; `{group}` is replaced by the regex group.
    pub area: String,
    pub area_template: String,
    /// Name of the process cell instance (optional: only areas when absent).
    #[serde(default)]
    pub cell: Option<String>,
    #[serde(default)]
    pub cell_template: Option<String>,
    /// Instance everything is placed below (e.g. the site), must already exist.
    #[serde(default)]
    pub root: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct ImportPlan {
    pub instances: Vec<Instance>,
    /// DEXPI classes / letter codes without a template, with their count.
    pub unmapped: BTreeMap<String, usize>,
    /// Tags that appeared more than once (first one kept).
    pub duplicates: Vec<String>,
    /// Templates named in the mapping that do not exist.
    pub unknown_templates: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum MappingError {
    #[error("hierarchy pattern: {0}")]
    Pattern(#[from] regex::Error),
}

fn fill(pattern: &str, caps: &regex::Captures, re: &Regex) -> String {
    let mut s = pattern.to_string();
    for name in re.capture_names().flatten() {
        if let Some(m) = caps.name(name) {
            s = s.replace(&format!("{{{name}}}"), m.as_str());
        }
    }
    s
}

struct Builder<'a> {
    levels: &'a HashMap<String, EquipmentLevel>,
    plan: ImportPlan,
    names: HashSet<String>,
    index: HashMap<String, usize>,
}

impl Builder<'_> {
    fn level(&mut self, template: &str) -> Option<EquipmentLevel> {
        let l = self.levels.get(template).copied();
        if l.is_none() && !self.plan.unknown_templates.iter().any(|t| t == template) {
            self.plan.unknown_templates.push(template.to_string());
        }
        l
    }

    fn level_of_instance(&self, name: &str) -> Option<EquipmentLevel> {
        let i = *self.index.get(name)?;
        self.levels.get(&self.plan.instances[i].template).copied()
    }

    /// First candidate on a higher level than `level`.
    fn parent_for(&self, level: EquipmentLevel, candidates: &[Option<&str>]) -> Option<String> {
        candidates.iter().flatten().find_map(|c| {
            let pl = self.level_of_instance(c)?;
            (pl < level).then(|| c.to_string())
        })
    }

    fn push(&mut self, inst: Instance) -> bool {
        if !self.names.insert(inst.name.clone()) {
            self.plan.duplicates.push(inst.name);
            return false;
        }
        self.index
            .insert(inst.name.clone(), self.plan.instances.len());
        self.plan.instances.push(inst);
        true
    }
}

impl Mapping {
    /// The object name for a P&ID tag number.
    pub fn tag_name(&self, tag: &str) -> String {
        if self.strip_dashes {
            tag.replace('-', "")
        } else {
            tag.to_string()
        }
    }

    /// Build the instances. `levels` gives the ISA-88/95 level of every known template;
    /// `root_level` that of `hierarchy.root` when it is set.
    pub fn plan(
        &self,
        inv: &Inventory,
        levels: &HashMap<String, EquipmentLevel>,
        root_level: Option<EquipmentLevel>,
    ) -> Result<ImportPlan, MappingError> {
        let mut b = Builder {
            levels,
            plan: ImportPlan::default(),
            names: HashSet::new(),
            index: HashMap::new(),
        };
        let hier = match &self.hierarchy {
            Some(h) => Some((h, Regex::new(&h.pattern)?)),
            None => None,
        };

        // Area/cell for a tag, created on first use. Returns (cell, area).
        let place = |b: &mut Builder, tag: &str| -> (Option<String>, Option<String>) {
            let Some((h, re)) = &hier else {
                return (None, None);
            };
            let Some(caps) = re.captures(tag) else {
                return (None, None);
            };
            let area = fill(&h.area, &caps, re);
            if !b.names.contains(&area) {
                let mut a = Instance::new(area.clone(), h.area_template.clone());
                a.parent = h.root.clone();
                if let (Some(lvl), Some(rl)) = (b.level(&h.area_template), root_level) {
                    if !rl.may_contain(lvl) {
                        a.parent = None;
                    }
                }
                b.push(a);
            }
            let cell = match (&h.cell, &h.cell_template) {
                (Some(u), Some(t)) => {
                    let cell = fill(u, &caps, re);
                    if !b.names.contains(&cell) {
                        let mut i = Instance::new(cell.clone(), t.clone());
                        if let Some(l) = b.level(t) {
                            i.parent = b.parent_for(l, &[Some(&area)]);
                        }
                        b.push(i);
                    }
                    Some(cell)
                }
                _ => None,
            };
            (cell, Some(area))
        };

        let id_param = |inst: &mut Instance, id: &str| {
            if !self.id_parameter.is_empty() && !id.is_empty() {
                inst.parameters
                    .insert(self.id_parameter.clone(), id.to_string());
            }
        };

        let groups = [
            (&inv.equipment, &self.equipment),
            (&inv.components, &self.components),
        ];
        for (items, map) in groups {
            for it in items {
                let Some(tpl) = map.get(&it.class) else {
                    *b.plan.unmapped.entry(it.class.clone()).or_default() += 1;
                    continue;
                };
                let name = self.tag_name(&it.tag);
                let (cell, area) = place(&mut b, &name);
                let mut inst = Instance::new(name, tpl.clone());
                inst.description = if it.description.is_empty() {
                    it.class.clone()
                } else {
                    it.description.clone()
                };
                if let Some(l) = b.level(tpl) {
                    inst.parent = b.parent_for(l, &[cell.as_deref(), area.as_deref()]);
                }
                id_param(&mut inst, &it.id);
                b.push(inst);
            }
        }

        for f in &inv.instruments {
            let Some(tpl) = self.instruments.get(&f.letters) else {
                *b.plan.unmapped.entry(f.letters.clone()).or_default() += 1;
                continue;
            };
            let name = self.tag_name(&f.number);
            let (cell, area) = place(&mut b, &name);
            let mut inst = Instance::new(name, tpl.clone());
            inst.description = f.letters.clone();
            if let Some(l) = b.level(tpl) {
                let eq = f
                    .equipment
                    .as_deref()
                    .filter(|_| self.instruments_below_equipment)
                    .map(|e| self.tag_name(e));
                inst.parent = b.parent_for(l, &[eq.as_deref(), cell.as_deref(), area.as_deref()]);
            }
            id_param(&mut inst, &f.id);
            b.push(inst);
        }
        Ok(b.plan)
    }
}
