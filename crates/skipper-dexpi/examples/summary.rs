//! Print what a DEXPI file contains: `cargo run -p skipper-dexpi --example summary -- file.xml`
use std::collections::BTreeMap;

use skipper_dexpi::Inventory;

fn count<'a>(it: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut m = BTreeMap::new();
    for k in it {
        *m.entry(k).or_default() += 1;
    }
    m
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: summary <file.xml>")?;
    let t = std::time::Instant::now();
    let inv = Inventory::parse(&std::fs::read_to_string(path)?)?;
    println!(
        "{} (DEXPI {}) parsed in {:?}",
        inv.name,
        inv.version.as_deref().unwrap_or("?"),
        t.elapsed()
    );
    println!(
        "equipment {} (+{} untagged): {:?}",
        inv.equipment.len(),
        inv.untagged_equipment,
        count(inv.equipment.iter().map(|e| e.class.as_str()))
    );
    println!(
        "instruments {} (+{} untagged): {:?}",
        inv.instruments.len(),
        inv.untagged_instruments,
        count(inv.instruments.iter().map(|e| e.letters.as_str()))
    );
    println!(
        "  on equipment: {}",
        inv.instruments
            .iter()
            .filter(|i| i.equipment.is_some())
            .count()
    );
    println!(
        "components {} (+{} named by description): {:?}",
        inv.components.len(),
        inv.untagged_components,
        count(inv.components.iter().map(|e| e.class.as_str()))
    );
    Ok(())
}
