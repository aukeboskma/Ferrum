//! The deployed object model as context for the data warehouse.
//!
//! The model says what each tag is (the `role` of its attribute: analog, flow, ...) and
//! where it sits in the ISA-95 hierarchy. From it come:
//!
//! * `model_tag`: per tag its kind and its unit. Every run applies it to `dim_tag`, so tags
//!   that reach the historian later get it too. A kind set by hand (`kind_source =
//!   'manual'`) stays; `skipper-dwh kind <pattern> auto` hands a tag back to the model.
//! * `dim_equipment`: one row per instance and version (slowly changing dimension, type 2).
//!
//! [`ModelSnapshot::from_model`] does the work that needs no database, so the loader itself
//! does not depend on the configuration database: the caller fetches the model.

use chrono::{DateTime, Utc};
use skipper_model::deploy::Model;
use skipper_model::{EquipmentLevel, Resolver};
use std::collections::{BTreeMap, HashMap};
use tokio_postgres::{Client, GenericClient};

/// What the data warehouse needs of a model.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelSnapshot {
    /// Tag name -> (kind from the attribute role or, for BOOL, STRING and CHAR, its data
    /// type; unit).
    pub tags: BTreeMap<String, (Option<&'static str>, Option<String>)>,
    pub equipment: Vec<Equipment>,
}

/// One instance in the equipment hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Equipment {
    pub name: String,
    pub template: String,
    pub level: &'static str,
    pub parent: Option<String>,
    pub area: Option<String>,
    pub process_cell: Option<String>,
    pub unit: Option<String>,
    pub version: String,
}

/// What [`apply`] changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelReport {
    pub tags: usize,
    pub equipment_new: usize,
    pub equipment_closed: usize,
}

fn role_kind(role: skipper_model::TagRole) -> &'static str {
    use skipper_model::TagRole::*;
    match role {
        Analog => "analog",
        Flow => "flow",
        Counter => "counter",
        Digital => "digital",
        State => "state",
        Identity => "identity",
    }
}

impl ModelSnapshot {
    pub fn from_model(model: &Model) -> Result<ModelSnapshot, skipper_model::resolve::ModelError> {
        let levels: HashMap<&str, EquipmentLevel> = model
            .templates
            .iter()
            .map(|t| (t.name.as_str(), t.level))
            .collect();
        let parents: HashMap<&str, (Option<&str>, Option<EquipmentLevel>)> = model
            .instances
            .iter()
            .map(|i| {
                (
                    i.name.as_str(),
                    (
                        i.parent.as_deref(),
                        levels.get(i.template.as_str()).copied(),
                    ),
                )
            })
            .collect();
        let equipment: Vec<Equipment> = model
            .instances
            .iter()
            .map(|i| {
                let level = levels
                    .get(i.template.as_str())
                    .copied()
                    .unwrap_or(EquipmentLevel::ControlModule);
                Equipment {
                    name: i.name.clone(),
                    template: i.template.clone(),
                    level: level.as_str(),
                    parent: i.parent.clone(),
                    area: ancestor(&parents, &i.name, EquipmentLevel::Area),
                    process_cell: ancestor(&parents, &i.name, EquipmentLevel::ProcessCell),
                    unit: ancestor(&parents, &i.name, EquipmentLevel::Unit),
                    version: i.version.to_string(),
                }
            })
            .collect();
        let units: HashMap<&str, Option<String>> = equipment
            .iter()
            .map(|e| (e.name.as_str(), e.unit.clone()))
            .collect();
        let mut tags = BTreeMap::new();
        for t in Resolver::new(&model.templates, &model.instances)?.all_tags()? {
            let unit = units.get(t.instance.as_str()).cloned().flatten();
            // Without a role the data type decides, as for tags outside the model.
            let kind = t.role.map(role_kind).or(match t.data_type {
                skipper_core::DataType::Bool => Some("digital"),
                skipper_core::DataType::String(_) | skipper_core::DataType::Char => {
                    Some("identity")
                }
                _ => None,
            });
            tags.insert(t.name, (kind, unit));
        }
        Ok(ModelSnapshot { tags, equipment })
    }
}

/// The nearest instance at `level`, `name` itself included, going up through `parent`.
pub fn ancestor(
    parents: &HashMap<&str, (Option<&str>, Option<EquipmentLevel>)>,
    name: &str,
    level: EquipmentLevel,
) -> Option<String> {
    let mut cur = Some(name);
    let mut hops = 0;
    while let Some(n) = cur {
        let (parent, l) = parents.get(n)?;
        if *l == Some(level) {
            return Some(n.to_string());
        }
        cur = *parent;
        hops += 1;
        if hops > 64 {
            return None; // a loop in the hierarchy
        }
    }
    None
}

/// The rows of `dim_equipment` to close (by key) and to add, so that the current rows
/// match `new`. A row changes when anything but its key changes.
pub fn equipment_diff(
    current: &[(i64, Equipment)],
    new: &[Equipment],
) -> (Vec<i64>, Vec<Equipment>) {
    let cur: HashMap<&str, &(i64, Equipment)> =
        current.iter().map(|c| (c.1.name.as_str(), c)).collect();
    let mut close = Vec::new();
    let mut add = Vec::new();
    for e in new {
        match cur.get(e.name.as_str()) {
            Some((_, c)) if c == e => {}
            Some((key, _)) => {
                close.push(*key);
                add.push(e.clone());
            }
            None => add.push(e.clone()),
        }
    }
    let names: std::collections::HashSet<&str> = new.iter().map(|e| e.name.as_str()).collect();
    for (key, c) in current {
        if !names.contains(c.name.as_str()) {
            close.push(*key);
        }
    }
    (close, add)
}

/// Store a snapshot: replace `model_tag`, bring `dim_equipment` up to date (changes take
/// effect at `at`) and apply the kinds and units to `dim_tag`.
pub async fn apply(
    dwh: &mut Client,
    snap: &ModelSnapshot,
    deployment: i64,
    at: DateTime<Utc>,
) -> Result<ModelReport, tokio_postgres::Error> {
    let tx = dwh.transaction().await?;
    tx.execute("DELETE FROM model_tag", &[]).await?;
    let names: Vec<&str> = snap.tags.keys().map(String::as_str).collect();
    let kinds: Vec<Option<&str>> = snap.tags.values().map(|v| v.0).collect();
    let units: Vec<Option<&str>> = snap.tags.values().map(|v| v.1.as_deref()).collect();
    tx.execute(
        "INSERT INTO model_tag (tag_name, kind, unit_name)
         SELECT * FROM unnest($1::text[], $2::text[], $3::text[])",
        &[&names, &kinds, &units],
    )
    .await?;

    let current: Vec<(i64, Equipment)> = tx
        .query(
            "SELECT equipment_key, name, template, level, parent, area, process_cell, unit, version
               FROM dim_equipment WHERE valid_to IS NULL",
            &[],
        )
        .await?
        .iter()
        .map(|r| {
            let level: String = r.get(3);
            (
                r.get(0),
                Equipment {
                    name: r.get(1),
                    template: r.get(2),
                    level: level_str(&level),
                    parent: r.get(4),
                    area: r.get(5),
                    process_cell: r.get(6),
                    unit: r.get(7),
                    version: r.get(8),
                },
            )
        })
        .collect();
    let (close, add) = equipment_diff(&current, &snap.equipment);
    tx.execute(
        "UPDATE dim_equipment SET valid_to = $2 WHERE equipment_key = ANY($1)",
        &[&close, &at],
    )
    .await?;
    for e in &add {
        tx.execute(
            "INSERT INTO dim_equipment (name, template, level, parent, area, process_cell, unit, version, valid_from)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            &[&e.name, &e.template, &e.level, &e.parent, &e.area, &e.process_cell, &e.unit, &e.version, &at],
        )
        .await?;
    }
    tx.execute(
        "INSERT INTO load_state (source, watermark, last_id) VALUES ('model', $1, $2)
         ON CONFLICT (source) DO UPDATE SET watermark = $1, last_id = $2, updated_at = now()",
        &[&at, &deployment],
    )
    .await?;
    apply_tags(&tx).await?;
    crate::alarms::relink_units(&tx).await?;
    tx.commit().await?;
    Ok(ModelReport {
        tags: snap.tags.len(),
        equipment_new: add.len(),
        equipment_closed: close.len(),
    })
}

fn level_str(s: &str) -> &'static str {
    [
        EquipmentLevel::Enterprise,
        EquipmentLevel::Site,
        EquipmentLevel::Area,
        EquipmentLevel::ProcessCell,
        EquipmentLevel::Unit,
        EquipmentLevel::EquipmentModule,
        EquipmentLevel::ControlModule,
    ]
    .into_iter()
    .map(EquipmentLevel::as_str)
    .find(|l| *l == s)
    .unwrap_or("control_module")
}

/// The kind a tag gets without the model or a hand-set kind, by its data type.
pub(crate) const DEFAULT_KIND_SQL: &str = "CASE WHEN data_type = 'BOOL' THEN 'digital'
     WHEN data_type IN ('STRING', 'CHAR') THEN 'identity' ELSE 'analog' END";

/// Apply `model_tag` to `dim_tag`. Returns whether a kind changed.
pub(crate) async fn apply_tags<C: GenericClient>(c: &C) -> Result<bool, tokio_postgres::Error> {
    let to_model = c
        .execute(
            "UPDATE dim_tag d SET kind = m.kind, kind_source = 'model'
               FROM model_tag m
              WHERE d.tag_name = m.tag_name AND m.kind IS NOT NULL AND d.kind_source <> 'manual'
                AND (d.kind <> m.kind OR d.kind_source <> 'model')",
            &[],
        )
        .await?;
    let back = c
        .execute(
            &format!(
                "UPDATE dim_tag d SET kind = {DEFAULT_KIND_SQL}, kind_source = 'default'
                  WHERE kind_source = 'model' AND NOT EXISTS
                        (SELECT 1 FROM model_tag m WHERE m.tag_name = d.tag_name AND m.kind IS NOT NULL)"
            ),
            &[],
        )
        .await?;
    c.batch_execute(
        "UPDATE dim_tag d SET unit_name = m.unit_name FROM model_tag m
          WHERE d.tag_name = m.tag_name AND d.unit_name IS DISTINCT FROM m.unit_name;
         UPDATE dim_tag d SET unit_name = NULL
          WHERE unit_name IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM model_tag m WHERE m.tag_name = d.tag_name);",
    )
    .await?;
    let changed = to_model + back > 0;
    if changed {
        crate::load::drop_dimension_facts(c).await?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::DataType;
    use skipper_model::{Attribute, Instance, TagRole, Template};

    fn model() -> Model {
        let cell = Template::new("Cell", EquipmentLevel::ProcessCell);
        let area = Template::new("Area", EquipmentLevel::Area);
        let mut unit = Template::new("Tank", EquipmentLevel::Unit);
        let mut level = Attribute::new("Level", DataType::Real);
        level.role = Some(TagRole::Analog);
        let mut step = Attribute::new("Step", DataType::Int);
        step.role = Some(TagRole::State);
        unit.attributes = vec![level, step];
        let mut valve = Template::new("Valve", EquipmentLevel::ControlModule);
        valve.attributes = vec![Attribute::new("Open", DataType::Bool)];
        Model {
            templates: vec![area, cell, unit, valve],
            instances: vec![
                Instance::new("AR10", "Area"),
                Instance::new("PC11", "Cell").in_parent("AR10"),
                Instance::new("TA100100", "Tank").in_parent("PC11"),
                Instance::new("XV100101", "Valve").in_parent("TA100100"),
                Instance::new("XV900001", "Valve"),
            ],
            devices: vec![],
        }
    }

    #[test]
    fn units_come_from_the_parent_chain() {
        let s = ModelSnapshot::from_model(&model()).expect("snapshot");
        assert_eq!(
            s.tags.get("TA100100.Level"),
            Some(&(Some("analog"), Some("TA100100".into())))
        );
        assert_eq!(
            s.tags.get("TA100100.Step"),
            Some(&(Some("state"), Some("TA100100".into())))
        );
        assert_eq!(
            s.tags.get("XV100101.Open"),
            Some(&(Some("digital"), Some("TA100100".into())))
        );
        assert_eq!(s.tags.get("XV900001.Open"), Some(&(Some("digital"), None)));
        let v = s
            .equipment
            .iter()
            .find(|e| e.name == "XV100101")
            .expect("valve");
        assert_eq!(v.level, "control_module");
        assert_eq!(v.area.as_deref(), Some("AR10"));
        assert_eq!(v.process_cell.as_deref(), Some("PC11"));
        assert_eq!(v.unit.as_deref(), Some("TA100100"));
        let a = s.equipment.iter().find(|e| e.name == "AR10").expect("area");
        assert_eq!(a.area.as_deref(), Some("AR10"));
        assert_eq!(a.unit, None);
    }

    #[test]
    fn a_loop_in_the_hierarchy_ends() {
        let mut m = model();
        m.instances[0].parent = Some("XV100101".into());
        m.instances[0].template = "Valve".into();
        let s = ModelSnapshot::from_model(&m);
        // The resolver may reject the loop; if not, the walk must still end.
        if let Ok(s) = s {
            assert!(s.equipment.iter().all(|e| e.area.is_none()));
        }
    }

    #[test]
    fn equipment_changes_close_the_old_row() {
        let s = ModelSnapshot::from_model(&model()).expect("snapshot");
        let current: Vec<(i64, Equipment)> = s
            .equipment
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, e)| (i as i64, e))
            .collect();
        let (close, add) = equipment_diff(&current, &s.equipment);
        assert!(close.is_empty() && add.is_empty());

        let mut new = s.equipment.clone();
        let tank = new.iter_mut().find(|e| e.name == "TA100100").expect("tank");
        tank.version = "1.1.0".into();
        new.retain(|e| e.name != "XV900001");
        let mut extra = new[0].clone();
        extra.name = "AR20".into();
        extra.area = Some("AR20".into());
        new.push(extra);
        let (mut close, add) = equipment_diff(&current, &new);
        close.sort_unstable();
        let tank_key = current
            .iter()
            .find(|c| c.1.name == "TA100100")
            .expect("t")
            .0;
        let gone_key = current
            .iter()
            .find(|c| c.1.name == "XV900001")
            .expect("x")
            .0;
        let mut want = vec![tank_key, gone_key];
        want.sort_unstable();
        assert_eq!(close, want);
        let names: Vec<&str> = add.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["TA100100", "AR20"]);
    }
}
