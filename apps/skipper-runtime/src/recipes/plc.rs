//! Recipes in the PLC: which places there are, what is in them, and how that compares.
//!
//! A program with standard unit blocks keeps its recipes in a DB `<unit>_Recipes` with a
//! numbered struct per recipe. `skipper step7 --parameters` makes an object of it with the
//! attributes `Recipe01_HeatTemp_SP`, `Recipe01_Flow_SP`, ... Those names are recognised here;
//! nothing else about the PLC is assumed.

use super::definition::{Definition, Parameter};
use crate::api::{plain, Live, TagInfo};
use serde::Serialize;
use serde_json::Value as Json;
use skipper_core::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The value in the PLC next to the one in the recipe.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub recipe: Option<Json>,
    pub plc: Option<Json>,
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Equal,
    Differs,
    /// The PLC has not been read, or not well.
    Unknown,
    /// The recipe value does not fit the data type in the PLC.
    Invalid,
    /// Only the recipe has this parameter.
    NotInPlc,
    /// Only the PLC has this parameter.
    NotInRecipe,
}

/// One place for a recipe in the PLC.
#[derive(Debug, Clone, Default)]
pub struct Slot {
    /// Parameter name to tag.
    pub tags: BTreeMap<String, TagInfo>,
}

/// Unit, then number.
pub type Slots = BTreeMap<String, BTreeMap<i32, Slot>>;

/// `WW200500_Recipes.Recipe01_Temp_SP` -> (`WW200500`, 1, `Temp_SP`).
fn split(tag: &str) -> Option<(&str, i32, &str)> {
    let (object, attribute) = tag.split_once('.')?;
    let (number, name) = attribute.strip_prefix("Recipe")?.split_once('_')?;
    if number.is_empty() || name.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let unit = object.strip_suffix("_Recipes").unwrap_or(object);
    Some((unit, number.parse().ok()?, name))
}

pub fn slots(live: &Live) -> Slots {
    let mut out = Slots::new();
    if let Ok(tags) = live.tags.read() {
        for t in tags.values().filter(|t| t.parameter) {
            if let Some((unit, n, name)) = split(&t.name) {
                out.entry(unit.to_string())
                    .or_default()
                    .entry(n)
                    .or_default()
                    .tags
                    .insert(name.to_string(), t.clone());
            }
        }
    }
    out
}

/// The last value read, when it is a good one.
fn current(live: &Live, tag: &str) -> Option<Value> {
    let v = live.values.read().ok()?;
    let s = v.get(tag)?;
    s.value.clone().filter(|_| s.quality.is_good())
}

/// A REAL as the shortest number that is the same REAL (`72.4`, not `72.4000015`), and whole
/// numbers without a decimal point.
fn json(v: &Value) -> Json {
    let shortest = match v {
        Value::Real(f) => f.to_string().parse::<f64>().ok().map(Json::from),
        _ => None,
    };
    match shortest.unwrap_or_else(|| plain(v)) {
        Json::Number(n) => whole(&n).map_or(Json::Number(n), Json::from),
        other => other,
    }
}

fn whole(n: &serde_json::Number) -> Option<i64> {
    let f = n.as_f64()?;
    (f.fract() == 0.0 && f.abs() < 1e15).then_some(f as i64)
}

/// A recipe value as the text that the PLC data type is read from.
pub fn text(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Number(n) => whole(n).map_or_else(|| n.to_string(), |i| i.to_string()),
        other => other.to_string(),
    }
}

pub fn text_of(v: &Option<Json>) -> Option<String> {
    v.as_ref().map(text)
}

pub fn compare(live: &Live, d: &Definition, slot: &Slot) -> Vec<Row> {
    let mut names: BTreeSet<&str> = slot.tags.keys().map(String::as_str).collect();
    let mut rows: Vec<Row> = d
        .parameters
        .iter()
        .map(|p| {
            names.remove(p.name.as_str());
            let Some(t) = slot.tags.get(&p.name) else {
                return Row {
                    name: p.name.clone(),
                    tag: None,
                    recipe: p.value.clone(),
                    plc: None,
                    state: State::NotInPlc,
                };
            };
            let wanted = p
                .value
                .as_ref()
                .and_then(|v| Value::parse_as(&text(v), t.data_type).ok());
            let now = current(live, &t.name);
            let state = match (&wanted, &now) {
                (None, _) => State::Invalid,
                (_, None) => State::Unknown,
                (Some(a), Some(b)) if a == b => State::Equal,
                _ => State::Differs,
            };
            Row {
                name: p.name.clone(),
                tag: Some(t.name.clone()),
                recipe: p.value.clone(),
                plc: now.as_ref().map(json),
                state,
            }
        })
        .collect();
    rows.extend(names.into_iter().map(|n| {
        let t = &slot.tags[n];
        Row {
            name: n.to_string(),
            tag: Some(t.name.clone()),
            recipe: None,
            plc: current(live, &t.name).as_ref().map(json),
            state: State::NotInRecipe,
        }
    }));
    rows
}

/// Worst case of a comparison, for the list: how many differ, and whether all are known.
pub fn summary(rows: &[Row]) -> (usize, bool) {
    let known = rows.iter().all(|r| r.state != State::Unknown);
    let differ = rows
        .iter()
        .filter(|r| !matches!(r.state, State::Equal | State::Unknown))
        .count();
    (differ, known)
}

/// Whether nothing was ever filled in here: every value is zero, off or empty.
/// `None` when not everything has been read.
pub fn empty(live: &Live, slot: &Slot) -> Option<bool> {
    let mut empty = true;
    for t in slot.tags.values() {
        let v = json(&current(live, &t.name)?);
        empty &= v.as_f64() == Some(0.0) || v == Json::Bool(false) || v == "";
    }
    Some(empty)
}

/// The formula as it is in the PLC now, in the order of the addresses.
pub fn read(live: &Live, slot: &Slot) -> Result<Vec<Parameter>, String> {
    let mut tags: Vec<_> = slot.tags.iter().collect();
    tags.sort_by_key(|(name, t)| {
        let a = t.address.parse::<skipper_s7::S7Address>().ok();
        (a.map(|a| (a.db, a.start, a.bit)), name.as_str())
    });
    tags.into_iter()
        .map(|(name, t)| {
            let v = current(live, &t.name)
                .ok_or_else(|| format!("{} has no good value from the PLC", t.name))?;
            Ok(Parameter {
                name: name.clone(),
                text: t.description.clone(),
                unit: t.unit.clone().unwrap_or_default(),
                value: Some(json(&v)),
                min: None,
                max: None,
            })
        })
        .collect()
}

/// The rows that must be written, as tag and value. Refuses a recipe that does not fit: a
/// parameter that it leaves out would keep the value of whatever was there before.
pub fn to_write(rows: &[Row]) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for r in rows {
        match (r.state, &r.tag, &r.recipe) {
            (State::Equal, _, _) => {}
            (State::NotInRecipe, _, _) => return Err(format!("the recipe lacks {}", r.name)),
            (State::Differs, Some(tag), Some(v)) => out.push((tag.clone(), text(v))),
            (State::NotInPlc, _, _) => return Err(format!("{} is not in the PLC", r.name)),
            (State::Invalid, _, _) => {
                return Err(format!("{}: the value does not fit in the PLC", r.name))
            }
            _ => return Err(format!("{} has no good value from the PLC", r.name)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json as j;

    #[test]
    fn recognises_the_places_of_a_recipe_db() {
        assert_eq!(
            split("WW200500_Recipes.Recipe01_Temp_SP"),
            Some(("WW200500", 1, "Temp_SP"))
        );
        assert_eq!(split("Mixer.Recipe12_Speed"), Some(("Mixer", 12, "Speed")));
        for t in [
            "WW200500.Recipe",
            "WW200500.RecipeQue_Temp",
            "WW200500.Recipe01",
            "WW200500_Par.Lim_2",
        ] {
            assert_eq!(split(t), None, "{t}");
        }
    }

    #[test]
    fn numbers_keep_their_meaning_between_recipe_and_plc() {
        assert_eq!(json(&Value::Real(72.4)), j!(72.4));
        assert_eq!(json(&Value::DInt(3_031_101)), j!(3_031_101));
        assert_eq!(text(&j!(70.0)), "70");
        assert_eq!(text(&j!(4.5)), "4.5");
        assert_eq!(text(&j!(true)), "true");
    }
}
