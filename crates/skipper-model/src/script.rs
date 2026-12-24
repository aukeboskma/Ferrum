//! What starts a script, and the functions that scripts share.
//!
//! A script with the trigger [`Trigger::Shared`] never runs. Its code is a module that every
//! script can use, whatever template it is on: `from shared.Dosing import dose`. It is
//! versioned and deployed with the template it is on, also when nothing is made from that.

use crate::object::{Script, Template, Trigger};
use crate::resolve::{ModelError, ResolvedScript, Resolver};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Python name of the package that the shared functions are in.
pub const PACKAGE: &str = "shared";
const DAY_S: u32 = 86_400;

/// Moments of the day, on the clock of the plant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    /// Seconds since midnight, in order.
    pub at: Vec<u32>,
    /// 1 = Monday to 7 = Sunday, in order; empty: every day.
    pub days: Vec<u8>,
}

impl Clock {
    pub(crate) fn new(at: &[String], days: &[u8]) -> Result<Clock, String> {
        let mut c = Clock {
            at: Vec::new(),
            days: days.to_vec(),
        };
        for t in at {
            let s = crate::procedure::time_of_day(t);
            c.at.push(s.ok_or_else(|| format!("`{t}` is not a time such as 06:00"))?);
        }
        if c.at.is_empty() {
            return Err("give a time to start at, such as 06:00".into());
        }
        if days.iter().any(|d| !(1..=7).contains(d)) {
            return Err("days are 1 (Monday) to 7 (Sunday)".into());
        }
        c.at.sort_unstable();
        c.at.dedup();
        c.days.sort_unstable();
        c.days.dedup();
        Ok(c)
    }
}

impl std::fmt::Display for Clock {
    /// `06:00, 14:00 on days 1 2 3`
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, t) in self.at.iter().map(|t| t % DAY_S).enumerate() {
            let sep = if i > 0 { ", " } else { "" };
            write!(f, "{sep}{:02}:{:02}", t / 3600, t % 3600 / 60)?;
            if t % 60 > 0 {
                write!(f, ":{:02}", t % 60)?;
            }
        }
        if !self.days.is_empty() {
            f.write_str(" on days")?;
            for d in &self.days {
                write!(f, " {d}")?;
            }
        }
        Ok(())
    }
}

fn shared(t: &Template) -> impl Iterator<Item = &Script> {
    t.scripts.iter().filter(|s| s.trigger == Trigger::Shared)
}

/// Whether this template has functions for others, so that it matters without objects.
pub(crate) fn shares(t: &Template) -> bool {
    shared(t).next().is_some()
}

/// Names in the code, as far as a reader without a Python parser can tell.
fn words(code: &str) -> BTreeSet<&str> {
    code.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect()
}

/// Templates with functions that the scripts of `t` use.
pub(crate) fn uses<'a>(t: &Template, all: impl Iterator<Item = &'a Template>) -> Vec<&'a str> {
    let mut names: BTreeSet<&str> = BTreeSet::new();
    for s in &t.scripts {
        let w = words(&s.code);
        if w.contains(PACKAGE) {
            names.extend(w);
        }
    }
    if names.is_empty() {
        return Vec::new();
    }
    all.filter(|x| x.name != t.name && shared(x).any(|s| names.contains(s.name.as_str())))
        .map(|x| x.name.as_str())
        .collect()
}

/// The shared functions as modules, sorted by name.
pub(crate) fn modules<'a>(all: impl Iterator<Item = &'a Template>) -> Vec<ResolvedScript> {
    let mut out: BTreeMap<&str, ResolvedScript> = BTreeMap::new();
    for s in all.flat_map(shared) {
        out.entry(&s.name).or_insert_with(|| ResolvedScript {
            id: format!("{PACKAGE}.{}", s.name),
            instance: String::new(),
            code: s.code.clone(),
            interval_ms: None,
            on_change: None,
            on_start: false,
            clock: None,
            shared: true,
            version: String::new(),
            timeout_ms: s.timeout_ms,
        });
    }
    out.into_values().collect()
}

/// Two modules with one name, or a name that Python cannot import.
pub(crate) fn check<'a>(all: impl Iterator<Item = &'a Template>) -> Vec<ModelError> {
    let mut found: BTreeMap<&str, &str> = BTreeMap::new();
    let mut errors = Vec::new();
    let mut all: Vec<&Template> = all.collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    for t in all {
        for s in shared(t) {
            let mut fail = |msg: String| {
                errors.push(ModelError::Script {
                    template: t.name.clone(),
                    script: s.name.clone(),
                    msg,
                });
            };
            let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
            if !s.name.starts_with(|c: char| c.is_ascii_alphabetic()) || !s.name.chars().all(plain)
            {
                fail("shared functions need a name of letters, digits and `_`".into());
            }
            if let Some(other) = found.insert(&s.name, &t.name) {
                fail(format!(
                    "template `{other}` already has shared functions with this name"
                ));
            }
        }
    }
    errors
}

/// The full name of the tag that starts a script. `PV` is an attribute of the own object,
/// `TA100100.Level` or `{tank}.Level` one of another object.
pub(crate) fn trigger_tag(
    r: &Resolver<'_>,
    inst: &crate::Instance,
    attrs: &[crate::Attribute],
    attribute: &str,
) -> Result<String, String> {
    let name = attribute.trim();
    if !name.contains('.') {
        if !attrs.iter().any(|a| a.name == name) {
            return Err(format!("trigger attribute `{name}` does not exist"));
        }
        return Ok(format!("{}.{name}", inst.name));
    }
    let mut params = inst.parameters.clone();
    params
        .entry("name".into())
        .or_insert_with(|| inst.name.clone());
    let tag = crate::resolve::expand(name, &params)?;
    let known = tag.split_once('.').is_some_and(|(object, attr)| {
        let of = r.instance(object).map(|i| r.effective(&i.template));
        matches!(of, Some(Ok((a, _))) if a.iter().any(|a| a.name == attr))
    });
    if !known {
        return Err(format!("trigger tag `{tag}` does not exist"));
    }
    Ok(tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::{plan, DeployStep, Model};
    use crate::partial::{compose, Op, Selection};
    use crate::resolve::tests::{library, plant};

    fn s(name: &str, trigger: Trigger, code: &str) -> Script {
        Script::new(name, trigger, code)
    }

    fn model(scripts: Vec<(usize, Script)>) -> Model {
        let mut templates = library();
        for (i, s) in scripts {
            templates[i].scripts.push(s);
        }
        Model {
            templates,
            instances: plant(),
            devices: Vec::new(),
        }
    }

    fn resolved(m: &Model) -> Result<Vec<ResolvedScript>, String> {
        let r = Resolver::new(&m.templates, &m.instances).map_err(|e| e.to_string())?;
        r.validate().map_err(|e| e[0].to_string())?;
        r.all_scripts().map_err(|e| e.to_string())
    }

    #[test]
    fn starts_at_a_time() {
        let at = |at: &[&str], days: &[u8]| Trigger::Time {
            at: at.iter().map(|s| s.to_string()).collect(),
            days: days.to_vec(),
        };
        let one = |t| resolved(&model(vec![(1, s("Shift", t, "pass"))]));
        let c = one(at(&["14:00", "06:00", "22:00:30"], &[5, 1])).map(|s| s[0].clock.clone());
        let text = c.map(|c| c.map(|c| c.to_string()));
        let want = "06:00, 14:00, 22:00:30 on days 1 5".to_string();
        assert_eq!(text, Ok(Some(want)));
        for wrong in [
            at(&["25:00"], &[]),
            at(&[], &[]),
            at(&["06:00"], &[0]),
            at(&["6"], &[]),
        ] {
            assert!(one(wrong).is_err());
        }
    }

    #[test]
    fn starts_on_a_tag_of_another_object() {
        let on = |a: &str| {
            let t = Trigger::Change {
                attribute: a.into(),
            };
            let mut m = model(vec![(1, s("Follow", t, "pass"))]);
            m.instances[1]
                .parameters
                .insert("pump".into(), "P102".into());
            resolved(&m).map(|s| s[0].on_change.clone().unwrap_or_default())
        };
        assert_eq!(on("Level"), Ok("Tank1.Level".into()));
        assert_eq!(on("P101.Running"), Ok("P101.Running".into()));
        assert_eq!(on("{pump}.Running"), Ok("P102.Running".into()));
        for wrong in ["P101.Nope", "P999.Running", "{nope}.Running", "Nope"] {
            assert!(on(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn shared_functions_belong_to_no_object() {
        // `Motor` is only used as the parent of `Pomp`.
        let lib = || s("Dosing", Trigger::Shared, "def dose(x):\n    return x * 2");
        let use_it = s(
            "Run",
            Trigger::Interval { ms: 1000 },
            "from shared.Dosing import dose",
        );
        let ids = resolved(&model(vec![(2, lib()), (1, use_it)]))
            .map(|s| s.iter().map(|s| (s.id.clone(), s.shared)).collect());
        let want: Vec<_> = vec![("Tank1.Run".into(), false), ("shared.Dosing".into(), true)];
        assert_eq!(ids, Ok(want));
        let twice = resolved(&model(vec![(1, lib()), (2, lib())]));
        assert!(twice.is_err_and(|e| e.contains("already has")));
        let name = resolved(&model(vec![(1, s("a-b", Trigger::Shared, ""))]));
        assert!(name.is_err());
    }

    #[test]
    fn deployed_without_objects_and_with_who_uses_them() {
        let running = model(vec![]);
        let mut wanted = model(vec![(
            1,
            s(
                "Run",
                Trigger::Interval { ms: 1000 },
                "import shared.Dosing",
            ),
        )]);
        wanted.templates[1].version = semver::Version::new(1, 1, 0);
        let mut lib = Template::new("Functions", crate::EquipmentLevel::ControlModule);
        lib.scripts.push(s("Dosing", Trigger::Shared, "x = 1"));
        wanted.templates.push(lib);
        let steps = plan(&running, &wanted).map(|p| p.steps).unwrap_or_default();
        let has = |n: &str| {
            steps
                .iter()
                .any(|s| matches!(s, DeployStep::Template { template, .. } if template == n))
        };
        assert!(has("Functions") && has("Tank"));
        let only = Selection {
            op: Op::Deploy,
            instances: vec!["Tank1".into()],
            templates: Vec::new(),
            devices: Vec::new(),
            below: false,
        };
        let c = compose(&running, &wanted, &only).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(c.taken.templates.contains("Functions"));
        assert!(c.model.templates.iter().any(|t| t.name == "Functions"));
    }
}
