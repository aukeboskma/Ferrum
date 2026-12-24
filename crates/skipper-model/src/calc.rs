//! Calculated attributes: a formula over other tags instead of a PLC address.
//!
//! A bare name in the formula is an attribute of the same object, `OBJECT.Attribute` is one of
//! another object, and `{parameter}` is replaced by the value of the object's parameter, so
//! that a template can say `{meter}.Energy / Volume`. The language itself is in
//! [`skipper_analytics::formula`].
//!
//! The tags belong to a device of their own, [`DEVICE`], so that they are spread over the
//! servers like the tags of a PLC.

use crate::object::{Access, Attribute, Instance};
use crate::resolve::{ModelError, ResolvedTag};
use serde::{Deserialize, Serialize};
use skipper_analytics::formula::quote;
use skipper_analytics::Formula;
use skipper_core::DataType;
use std::collections::{BTreeMap, HashMap};

/// "PLC" of all calculated tags. No real one can be called this, see
/// [`crate::resolve::valid_name`].
pub const DEVICE: &str = "@calc";
/// Longest time between two results: a day.
const MAX_EVERY_S: u32 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calc {
    pub formula: String,
    /// Seconds between two results.
    #[serde(default = "default_every")]
    pub every_s: u32,
    /// The result is a condition: keep the periods in which it is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<EventDef>,
}

/// Periods to keep as events, with a reason that someone chooses afterwards.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDef {
    /// A shorter one does not count.
    #[serde(default)]
    pub min_s: u32,
    /// Name of the list of reasons to choose from.
    #[serde(default)]
    pub reasons: String,
}

fn default_every() -> u32 {
    10
}

impl Calc {
    pub fn new(formula: impl Into<String>) -> Self {
        Calc {
            formula: formula.into(),
            every_s: default_every(),
            event: None,
        }
    }

    /// The formula of one object, with full tag names.
    pub(crate) fn resolve(
        &self,
        a: &Attribute,
        has_address: bool,
        inst: &Instance,
        own: impl Fn(&str) -> bool,
    ) -> Result<Calc, String> {
        self.check_attribute(a)?;
        if has_address {
            return Err("has both a formula and a PLC address".into());
        }
        let text = with_parameters(&self.formula, &inst.parameters);
        let f = Formula::parse(&text).map_err(|e| format!("formula: {e}"))?;
        Ok(Calc {
            formula: f.renamed(|n| own(n).then(|| format!("{}.{n}", inst.name))),
            every_s: self.every_s,
            event: self.event.clone(),
        })
    }

    /// What can be said without an object.
    pub(crate) fn check_template(&self, a: &Attribute, params: &[String]) -> Result<(), String> {
        self.check_attribute(a)?;
        let any = params.iter().map(|p| (p.clone(), "x".into())).collect();
        Formula::parse(&with_parameters(&self.formula, &any))
            .map(|_| ())
            .map_err(|e| format!("formula: {e}"))
    }

    fn check_attribute(&self, a: &Attribute) -> Result<(), String> {
        if !numeric(a.data_type) {
            return Err(format!("a formula cannot give a {}", a.data_type));
        }
        if a.access != Access::Read {
            return Err("a calculated attribute is read only".into());
        }
        if !(1..=MAX_EVERY_S).contains(&self.every_s) {
            return Err(format!("is calculated every 1 to {MAX_EVERY_S} seconds"));
        }
        if self.event.as_ref().is_some_and(|e| e.min_s > MAX_EVERY_S) {
            return Err(format!(
                "an event counts after at most {MAX_EVERY_S} seconds"
            ));
        }
        Ok(())
    }
}

/// Can be used in, and be the result of, a formula.
pub fn numeric(t: DataType) -> bool {
    matches!(
        t,
        DataType::Bool
            | DataType::Byte
            | DataType::Word
            | DataType::DWord
            | DataType::Int
            | DataType::DInt
            | DataType::Real
    )
}

/// Replace `{parameter}`. A tag name that is put together with one gets the braces it needs.
fn with_parameters(formula: &str, params: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(formula.len());
    let mut word = String::new();
    let mut filled = false;
    let flush = |word: &mut String, filled: &mut bool, out: &mut String| {
        if *filled && word.parse::<f64>().is_err() {
            out.push_str(&quote(word));
        } else {
            out.push_str(word);
        }
        word.clear();
        *filled = false;
    };
    let mut rest = formula;
    while let Some(c) = rest.chars().next() {
        if c == '{' {
            let end = rest.find('}').unwrap_or(rest.len() - 1);
            if let Some(v) = params.get(rest[1..end.max(1)].trim()) {
                word.push_str(v.trim());
                filled = true;
            } else {
                flush(&mut word, &mut filled, &mut out);
                out.push_str(&rest[..=end]);
            }
            rest = &rest[end + 1..];
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            word.push(c);
        } else {
            flush(&mut word, &mut filled, &mut out);
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut word, &mut filled, &mut out);
    out
}

/// What is wrong with the calculated tags among all tags.
pub(crate) fn check(tags: &[ResolvedTag]) -> Vec<ModelError> {
    let by_name: HashMap<&str, &ResolvedTag> = tags.iter().map(|t| (t.name.as_str(), t)).collect();
    let fail = |t: &ResolvedTag, msg: String| ModelError::Io {
        instance: t.instance.clone(),
        attribute: t.attribute.clone(),
        msg,
    };
    let mut errors = Vec::new();
    for t in tags {
        let Some(f) = formula(t) else { continue };
        for n in f.tags() {
            let msg = match by_name.get(n.as_str()) {
                None => format!("formula: tag `{n}` does not exist"),
                Some(i) if !numeric(i.data_type) => {
                    format!("formula: tag `{n}` is a {}, not a number", i.data_type)
                }
                Some(i) if !i.historize => format!(
                    "formula: tag `{n}` is not logged; values are calculated from the history"
                ),
                Some(_) => continue,
            };
            errors.push(fail(t, msg));
        }
    }
    if let (true, Err(i)) = (errors.is_empty(), order(tags)) {
        errors.push(fail(&tags[i], "formula: depends on its own result".into()));
    }
    errors
}

fn formula(t: &ResolvedTag) -> Option<Formula> {
    Formula::parse(&t.calc.as_ref()?.formula).ok()
}

/// The calculated tags in the order in which they can be calculated, each with its formula:
/// a tag comes after the ones it uses. The error is a tag that depends on itself.
pub fn order(tags: &[ResolvedTag]) -> Result<Vec<(usize, Formula)>, usize> {
    let mut waiting: BTreeMap<usize, Formula> = tags
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Some((i, formula(t)?)))
        .collect();
    let index: HashMap<&str, usize> = waiting
        .keys()
        .map(|i| (tags[*i].name.as_str(), *i))
        .collect();
    let mut out = Vec::with_capacity(waiting.len());
    while !waiting.is_empty() {
        let ready: Vec<usize> = waiting
            .iter()
            .filter(|(_, f)| {
                f.tags()
                    .iter()
                    .filter_map(|n| index.get(n.as_str()))
                    .all(|i| !waiting.contains_key(i))
            })
            .map(|(i, _)| *i)
            .collect();
        if ready.is_empty() {
            // Follow what is waited for until it comes round.
            let mut at = *waiting.keys().next().unwrap_or(&0);
            for _ in 0..waiting.len() {
                let next = waiting[&at]
                    .tags()
                    .iter()
                    .filter_map(|n| index.get(n.as_str()))
                    .find(|i| waiting.contains_key(i));
                at = next.copied().unwrap_or(at);
            }
            return Err(at);
        }
        for i in ready {
            if let Some(f) = waiting.remove(&i) {
                out.push((i, f));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AttributeOverride, EquipmentLevel as L, Resolver, Template};

    fn calc(name: &str, formula: &str) -> Attribute {
        let mut a = Attribute::new(name, DataType::Real);
        a.calc = Some(Calc::new(formula));
        a
    }

    fn model(attrs: Vec<Attribute>) -> (Vec<Template>, Vec<Instance>) {
        let mut tank = Template::new("Tank", L::Unit).param("db").param("meter");
        for (i, n) in ["Volume", "Level"].into_iter().enumerate() {
            let mut a = Attribute::new(n, DataType::Real).io(format!("DB{{db}}.DBD{}", i * 4));
            a.historize = n == "Volume";
            tank = tank.attr(a);
        }
        for a in attrs {
            tank = tank.attr(a);
        }
        let mut meter = Template::new("Meter", L::Unit);
        let mut energy = Attribute::new("Energy", DataType::Real).io("DB9.DBD0");
        energy.historize = true;
        meter = meter.attr(energy);
        (
            vec![Template::new("Area", L::Area), tank, meter],
            vec![
                Instance::new("Tanks", "Area"),
                Instance::new("EQ-100", "Meter")
                    .in_parent("Tanks")
                    .on_device("PLC1"),
                Instance::new("TA100100", "Tank")
                    .in_parent("Tanks")
                    .param("db", 1)
                    .param("meter", "EQ-100")
                    .on_device("PLC1"),
            ],
        )
    }

    fn errors(attrs: Vec<Attribute>) -> String {
        let (t, i) = model(attrs);
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let e = r.validate().err().unwrap_or_default();
        e.iter().map(|e| format!("{e}\n")).collect()
    }

    #[test]
    fn a_template_formula_becomes_one_per_object() {
        let (t, mut i) = model(vec![
            calc("Use", "{meter}.Energy / Volume"),
            calc("Day", "avg(Use, day)"),
        ]);
        let other = AttributeOverride {
            calc: Some(Calc::new("Use * 2")),
            ..Default::default()
        };
        i[2].overrides.insert("Day".into(), other);
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.validate(), Ok(()));
        let tags = r.all_tags().unwrap_or_default();
        let done: Vec<_> = order(&tags)
            .unwrap_or_default()
            .into_iter()
            .map(|(i, f)| (tags[i].name.clone(), f.source().to_string()))
            .collect();
        assert_eq!(
            done,
            [
                (
                    "TA100100.Use".to_string(),
                    "{EQ-100.Energy} / TA100100.Volume".to_string()
                ),
                ("TA100100.Day".into(), "TA100100.Use * 2".into()),
            ]
        );
        let used = tags.iter().find(|t| t.name == "TA100100.Use");
        assert!(used.is_some_and(|t| t.historize && t.device.as_deref() == Some(DEVICE)));
    }

    #[test]
    fn refuses_what_cannot_be_calculated() {
        assert_eq!(errors(vec![calc("X", "Volume * 2")]), "");
        assert!(errors(vec![calc("X", "Volume * ")]).contains("not finished"));
        assert!(errors(vec![calc("X", "Nothing + 1")]).contains("`Nothing` does not exist"));
        assert!(errors(vec![calc("X", "Level + 1")]).contains("not logged"));
        assert!(errors(vec![calc("X", "Y"), calc("Y", "X + 1")]).contains("its own result"));
        assert!(errors(vec![calc("X", "X + 1")]).contains("its own result"));
        let with = |f: fn(&mut Attribute)| {
            let mut a = calc("X", "Volume");
            f(&mut a);
            errors(vec![a])
        };
        assert!(with(|a| a.io = Some("DB1.DBD0".into())).contains("both a formula"));
        assert!(with(|a| a.access = Access::ReadWrite).contains("read only"));
        assert!(with(|a| a.data_type = DataType::Date).contains("cannot give"));
        assert!(with(|a| a.calc = Some(Calc {
            every_s: 0,
            ..Calc::new("Volume")
        }))
        .contains("every 1 to"));
    }

    #[test]
    fn a_template_without_objects_is_checked_too() {
        let (mut t, i) = model(vec![]);
        t.push(
            Template::new("Spare", L::Unit)
                .param("p")
                .attr(calc("X", "{p}.A +")),
        );
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(r.validate().is_err());
    }
}
