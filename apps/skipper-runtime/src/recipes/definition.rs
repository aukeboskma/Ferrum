//! What a recipe says: header, formula and procedure (ISA-88), and the rules it must meet.

use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::HashSet;

/// One version of a master recipe. The unit it is for and its place in the PLC belong to the
/// recipe itself, see [`super`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Definition {
    /// What it makes, e.g. `Skimmed milk`.
    pub product: String,
    /// Material number in the ERP or MES.
    pub material: String,
    pub description: String,
    /// The formula.
    pub parameters: Vec<Parameter>,
    /// The procedure. The PLC runs the phases; this records which, and in which order.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Parameter {
    /// As in the PLC, e.g. `HeatTemp_SP`.
    pub name: String,
    pub text: String,
    pub unit: String,
    /// Number, boolean or text; `None` while it is not filled in.
    pub value: Option<Json>,
    /// Limits for whoever changes the recipe.
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Step {
    pub operation: String,
    pub phase: String,
    pub text: String,
}

const MAX_TEXT: usize = 2000;

impl Definition {
    /// Whether it can be stored. A draft may be incomplete, see [`Definition::problems`].
    pub fn check(&self) -> Result<(), String> {
        if self.parameters.len() > 500 || self.steps.len() > 200 {
            return Err("at most 500 parameters and 200 steps".into());
        }
        let texts = [&self.product, &self.material, &self.description];
        let of_parameters = self
            .parameters
            .iter()
            .flat_map(|p| [&p.name, &p.text, &p.unit]);
        let of_steps = self
            .steps
            .iter()
            .flat_map(|s| [&s.operation, &s.phase, &s.text]);
        if texts
            .into_iter()
            .chain(of_parameters)
            .chain(of_steps)
            .any(|t| t.len() > MAX_TEXT)
        {
            return Err(format!("a text is longer than {MAX_TEXT} bytes"));
        }
        let mut seen = HashSet::new();
        for p in &self.parameters {
            if p.name.trim().is_empty() || p.name.trim() != p.name {
                return Err("every parameter needs a name, without spaces around it".into());
            }
            if !seen.insert(p.name.to_lowercase()) {
                return Err(format!("parameter {} is there twice", p.name));
            }
            if matches!(p.value, Some(Json::Array(_) | Json::Object(_))) {
                return Err(format!(
                    "{}: the value must be a number, yes/no or text",
                    p.name
                ));
            }
            if matches!((p.min, p.max), (Some(a), Some(b)) if a > b) {
                return Err(format!("{}: the minimum exceeds the maximum", p.name));
            }
        }
        if self
            .steps
            .iter()
            .any(|s| s.operation.trim().is_empty() && s.phase.trim().is_empty())
        {
            return Err("every step needs an operation or a phase".into());
        }
        Ok(())
    }

    /// What must be solved before it can go for approval.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.parameters.is_empty() {
            out.push("there are no parameters".to_string());
        }
        for p in &self.parameters {
            let n = p.value.as_ref().and_then(Json::as_f64);
            match &p.value {
                None | Some(Json::Null) => out.push(format!("{} has no value", p.name)),
                Some(_) if p.min.is_none() && p.max.is_none() => {}
                Some(_) => match n {
                    None => out.push(format!("{} has limits but is not a number", p.name)),
                    Some(n) if p.min.is_some_and(|m| n < m) || p.max.is_some_and(|m| n > m) => {
                        out.push(format!("{} is outside its limits", p.name));
                    }
                    Some(_) => {}
                },
            }
        }
        out
    }

    /// Version number of `self` when `previous` was the last approved one.
    ///
    /// Major: parameters or steps were added, removed or put in another order. Minor: another
    /// value, limit, unit, product or material. Patch: only texts.
    pub fn next_version(&self, previous: Option<(&Version, &Definition)>) -> Version {
        let Some((v, old)) = previous else {
            return Version::new(1, 0, 0);
        };
        let names = |d: &Definition| -> HashSet<String> {
            d.parameters.iter().map(|p| p.name.clone()).collect()
        };
        let steps = |d: &Definition| -> Vec<(String, String)> {
            d.steps
                .iter()
                .map(|s| (s.operation.clone(), s.phase.clone()))
                .collect()
        };
        if names(self) != names(old) || steps(self) != steps(old) {
            return Version::new(v.major + 1, 0, 0);
        }
        let same_values = self.product == old.product
            && self.material == old.material
            && self.parameters.iter().all(|p| {
                old.parameters.iter().any(|o| {
                    o.name == p.name
                        && same(o.value.as_ref(), p.value.as_ref())
                        && o.unit == p.unit
                        && o.min == p.min
                        && o.max == p.max
                })
            });
        if same_values {
            Version::new(v.major, v.minor, v.patch + 1)
        } else {
            Version::new(v.major, v.minor + 1, 0)
        }
    }
}

/// `40` and `40.0` are the same setting.
fn same(a: Option<&Json>, b: Option<&Json>) -> bool {
    a == b
        || matches!(
            (a.and_then(Json::as_f64), b.and_then(Json::as_f64)),
            (Some(x), Some(y)) if x == y
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recipe() -> Definition {
        Definition {
            parameters: vec![
                Parameter {
                    name: "Temp_SP".into(),
                    value: Some(json!(72.5)),
                    min: Some(60.0),
                    max: Some(80.0),
                    ..Default::default()
                },
                Parameter {
                    name: "Skim".into(),
                    value: Some(json!(true)),
                    ..Default::default()
                },
            ],
            steps: vec![Step {
                operation: "Heat".into(),
                phase: "Prod".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn version_follows_the_kind_of_change() {
        let old = recipe();
        let v = Version::new(2, 3, 4);
        let next = |f: &dyn Fn(&mut Definition)| {
            let mut d = recipe();
            f(&mut d);
            d.next_version(Some((&v, &old))).to_string()
        };
        assert_eq!(recipe().next_version(None).to_string(), "1.0.0");
        assert_eq!(next(&|d| d.description = "New text".into()), "2.3.5");
        assert_eq!(next(&|d| d.parameters.swap(0, 1)), "2.3.5");
        assert_eq!(next(&|d| d.parameters[0].value = Some(json!(73))), "2.4.0");
        assert_eq!(next(&|d| d.parameters[0].max = None), "2.4.0");
        assert_eq!(next(&|d| d.parameters[1].name = "Skimmer".into()), "3.0.0");
        assert_eq!(next(&|d| d.steps.clear()), "3.0.0");
    }

    #[test]
    fn a_draft_may_be_incomplete_but_not_go_for_approval() {
        let mut d = recipe();
        assert!(d.check().is_ok() && d.problems().is_empty());
        d.parameters[0].value = Some(json!(81));
        assert!(d.check().is_ok());
        assert_eq!(d.problems(), ["Temp_SP is outside its limits"]);
        d.parameters[0].value = None;
        assert_eq!(d.problems(), ["Temp_SP has no value"]);
        assert_eq!(
            Definition::default().problems(),
            ["there are no parameters"]
        );
        d.parameters[1].name = "temp_sp".into();
        assert!(d.check().is_err(), "names differ in case only");
    }
}
