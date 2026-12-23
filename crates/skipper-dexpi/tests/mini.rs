use std::collections::HashMap;

use skipper_dexpi::{Inventory, Mapping};
use skipper_model::EquipmentLevel;

fn inventory() -> Inventory {
    Inventory::parse(include_str!("data/mini.xml")).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn reads_items() {
    let inv = inventory();
    assert_eq!(inv.name, "mini");
    assert_eq!(inv.version.as_deref(), Some("2.0.1"));
    assert_eq!(inv.equipment.len(), 3);
    assert_eq!(inv.untagged_equipment, 1);
    assert_eq!(inv.equipment[0].description, "melktank");
    assert_eq!(inv.instruments.len(), 2);
    assert_eq!(inv.untagged_instruments, 1);
    let lt = &inv.instruments[0];
    assert_eq!(
        (lt.letters.as_str(), lt.equipment.as_deref()),
        ("LT", Some("TA-110129"))
    );
    assert_eq!(lt.location.as_deref(), Some("Field"));
    assert_eq!(inv.components.len(), 2);
    assert_eq!(inv.untagged_components, 1);
}

const MAPPING: &str = r#"
    [hierarchy]
    pattern = '^[A-Za-z]{2,4}(?P<area>\d{2})(?P<cell>\d{2})\d{2}'
    area = "Gebied_{area}"
    area_template = "Area"
    cell = "Lijn_{area}{cell}"
    cell_template = "Proceslijn"

    [equipment]
    Tank = "Tank"
    CentrifugalPump = "Pomp"

    [instruments]
    LT = "Meting"
    PT = "Meting"

    [components]
    OperatedValve = "Klep"
"#;

fn levels() -> HashMap<String, EquipmentLevel> {
    [
        ("Area", EquipmentLevel::Area),
        ("Proceslijn", EquipmentLevel::ProcessCell),
        ("Tank", EquipmentLevel::Unit),
        ("Pomp", EquipmentLevel::ControlModule),
        ("Meting", EquipmentLevel::ControlModule),
        ("Klep", EquipmentLevel::ControlModule),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

#[test]
fn proposes_instances_in_hierarchy() {
    let map: Mapping = toml::from_str(MAPPING).unwrap_or_else(|e| panic!("{e}"));
    let plan = map
        .plan(&inventory(), &levels(), None)
        .unwrap_or_else(|e| panic!("{e}"));
    let parent = |n: &str| {
        plan.instances
            .iter()
            .find(|i| i.name == n)
            .unwrap_or_else(|| panic!("{n} missing"))
            .parent
            .clone()
    };
    assert_eq!(parent("Gebied_11"), None);
    assert_eq!(parent("Lijn_1101").as_deref(), Some("Gebied_11"));
    assert_eq!(parent("TA110129").as_deref(), Some("Lijn_1101"));
    // Measures on the tank -> below the tank.
    assert_eq!(parent("LT110130").as_deref(), Some("TA110129"));
    // No sensing location -> below the process cell from its number.
    assert_eq!(parent("PT110120").as_deref(), Some("Lijn_1101"));
    assert_eq!(parent("YV110111").as_deref(), Some("Lijn_1101"));
    assert_eq!(plan.duplicates, vec!["YV110111".to_string()]);
    assert_eq!(plan.unmapped.get("HeatExchanger"), Some(&1));
    assert!(plan.unknown_templates.is_empty());
    let tank = plan.instances.iter().find(|i| i.name == "TA110129");
    assert_eq!(
        tank.and_then(|t| t.parameters.get("dexpi_id"))
            .map(String::as_str),
        Some("Tank_TA_110129")
    );
}

#[test]
fn reports_unknown_templates_and_respects_levels() {
    let map: Mapping = toml::from_str(MAPPING).unwrap_or_else(|e| panic!("{e}"));
    let mut lv = levels();
    lv.remove("Klep");
    // A measurement template at unit level cannot sit below a tank (also unit).
    lv.insert("Meting".into(), EquipmentLevel::Unit);
    let plan = map
        .plan(&inventory(), &lv, None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(plan.unknown_templates, vec!["Klep".to_string()]);
    let lt = plan.instances.iter().find(|i| i.name == "LT110130");
    assert_eq!(lt.and_then(|i| i.parent.as_deref()), Some("Lijn_1101"));
}

#[test]
fn example_mapping_in_repo_parses() {
    let text = include_str!("../../../deploy/examples/dexpi-mapping.toml");
    let map: Mapping = toml::from_str(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(map.hierarchy.is_some());
}

#[test]
fn dashes_can_be_kept() {
    let text = MAPPING
        .replace("[hierarchy]", "strip_dashes = false\n[hierarchy]")
        .replace("{2,4}(?P<area>", "{2,4}-(?P<area>");
    let map: Mapping = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    let plan = map
        .plan(&inventory(), &levels(), None)
        .unwrap_or_else(|e| panic!("{e}"));
    let lt = plan.instances.iter().find(|i| i.name == "LT-110130");
    assert_eq!(lt.and_then(|i| i.parent.as_deref()), Some("TA-110129"));
}
