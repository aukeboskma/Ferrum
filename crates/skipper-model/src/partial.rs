//! Deploying or undeploying a few objects instead of everything.
//!
//! The runtime always runs one complete, valid [`Model`]. Deploying a selection therefore
//! means: take what runs now, replace only the selected objects by their configured version,
//! and add what they cannot run without. A template exists only once in a running model, so
//! when a changed template goes along, the running objects that are made from it do too.

use crate::deploy::Model;
use crate::object::{Instance, Template};
use crate::resolve::{resolve_instance, ModelError, Resolver};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Deploy,
    Undeploy,
}

/// What the engineer selected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub op: Op,
    #[serde(default)]
    pub instances: Vec<String>,
    /// Only for a deploy: the template, for the running objects that are made from it.
    #[serde(default)]
    pub templates: Vec<String>,
    #[serde(default)]
    pub devices: Vec<String>,
    /// Deploy everything below the instances too. An undeploy always does: an object cannot
    /// run without the object it is part of.
    #[serde(default)]
    pub below: bool,
}

/// Why a selection cannot be deployed or undeployed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Refused {
    /// Deleted from (or never in) the configuration, or for an undeploy: not running.
    Unknown { names: Vec<String> },
    /// Running objects still use this PLC.
    DeviceInUse { device: String, names: Vec<String> },
    /// These run and use a changed template that has to go along, but were deleted from the
    /// configuration: there is no new version of them.
    DeletedInUse { names: Vec<String> },
    /// Something was saved or deployed after the engineer saw the plan.
    Changed,
}

#[derive(Debug)]
pub enum Error {
    Refused(Refused),
    Invalid(Vec<ModelError>),
}

impl From<ModelError> for Error {
    fn from(e: ModelError) -> Self {
        Error::Invalid(vec![e])
    }
}

/// The model to run, and which objects in it are not as they run now.
#[derive(Debug, Default)]
pub struct Composed {
    pub model: Model,
    /// Taken from the configuration.
    pub taken: Taken,
    /// No longer running.
    pub removed: Taken,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Taken {
    pub instances: BTreeSet<String>,
    pub templates: BTreeSet<String>,
    pub devices: BTreeSet<String>,
}

impl Taken {
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty() && self.templates.is_empty() && self.devices.is_empty()
    }
}

pub fn compose(
    running: &Model,
    configured: &Model,
    selection: &Selection,
) -> Result<Composed, Error> {
    match selection.op {
        Op::Deploy => deploy(running, configured, selection),
        Op::Undeploy => undeploy(running, selection),
    }
}

fn by_name<T>(list: &[T], name: impl Fn(&T) -> &str) -> HashMap<&str, &T> {
    list.iter().map(|x| (name(x), x)).collect()
}

/// `names` and every instance below them.
fn with_children(instances: &[Instance], names: &[String]) -> BTreeSet<String> {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for i in instances {
        if let Some(p) = &i.parent {
            children.entry(p).or_default().push(&i.name);
        }
    }
    let mut out = BTreeSet::new();
    let mut todo: Vec<&str> = names.iter().map(String::as_str).collect();
    while let Some(n) = todo.pop() {
        if out.insert(n.to_string()) {
            todo.extend(children.get(n).into_iter().flatten());
        }
    }
    out
}

fn unknown<'a>(
    names: impl IntoIterator<Item = &'a String>,
    known: impl Fn(&str) -> bool,
) -> Result<(), Error> {
    let names: Vec<String> = names.into_iter().filter(|n| !known(n)).cloned().collect();
    match names.is_empty() {
        true => Ok(()),
        false => Err(Error::Refused(Refused::Unknown { names })),
    }
}

fn undeploy(running: &Model, selection: &Selection) -> Result<Composed, Error> {
    let instances = by_name(&running.instances, |i| &i.name);
    unknown(&selection.instances, |n| instances.contains_key(n))?;
    unknown(&selection.devices, |n| {
        running.devices.iter().any(|d| d.name == n)
    })?;
    // A template has nothing running of its own.
    unknown(&selection.templates, |_| false)?;

    let removed = with_children(&running.instances, &selection.instances);
    let mut model = running.clone();
    model.instances.retain(|i| !removed.contains(&i.name));
    let resolver = Resolver::new(&model.templates, &model.instances)?;
    for device in &selection.devices {
        let mut names = Vec::new();
        for i in &model.instances {
            let tags = resolve_instance(&resolver, i)?;
            if tags
                .iter()
                .any(|t| t.address.is_some() && t.device.as_ref() == Some(device))
            {
                names.push(i.name.clone());
            }
        }
        if !names.is_empty() {
            return Err(Error::Refused(Refused::DeviceInUse {
                device: device.clone(),
                names,
            }));
        }
    }
    model
        .devices
        .retain(|d| !selection.devices.contains(&d.name));
    Ok(Composed {
        model,
        taken: Taken::default(),
        removed: Taken {
            instances: removed,
            devices: selection.devices.iter().cloned().collect(),
            ..Default::default()
        },
    })
}

/// A template and everything it derives from.
fn chain<'a>(templates: &HashMap<&'a str, &'a Template>, name: &str) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    let mut at = templates.get(name).copied();
    while let Some(t) = at.filter(|t| !out.contains(&t.name.as_str())) {
        out.push(&t.name);
        at = t.parent.as_deref().and_then(|p| templates.get(p).copied());
    }
    out
}

fn deploy(running: &Model, configured: &Model, selection: &Selection) -> Result<Composed, Error> {
    let new_i = by_name(&configured.instances, |i| &i.name);
    let new_t = by_name(&configured.templates, |t| &t.name);
    let new_d = by_name(&configured.devices, |d| &d.name);
    let old_i = by_name(&running.instances, |i| &i.name);
    let old_t = by_name(&running.templates, |t| &t.name);
    let old_d = by_name(&running.devices, |d| &d.name);
    unknown(&selection.instances, |n| new_i.contains_key(n))?;
    unknown(&selection.templates, |n| new_t.contains_key(n))?;
    unknown(&selection.devices, |n| new_d.contains_key(n))?;

    // The running objects that each running template is part of.
    let mut made: HashMap<&str, Vec<&str>> = HashMap::new();
    for i in &running.instances {
        for t in chain(&old_t, &i.template) {
            made.entry(t).or_default().push(&i.name);
        }
    }

    let mut taken = Taken::default();
    let selected = match selection.below {
        true => with_children(&configured.instances, &selection.instances),
        false => selection.instances.iter().cloned().collect(),
    };
    let mut todo: Vec<String> = selected.into_iter().collect();
    let mut templates: Vec<&str> = selection.templates.iter().map(String::as_str).collect();
    let mut deleted = BTreeSet::new();
    loop {
        while let Some(t) = templates.pop() {
            for name in chain(&new_t, t) {
                let old = old_t.get(name);
                if old == new_t.get(name) || !taken.templates.insert(name.to_string()) {
                    continue;
                }
                templates.extend(crate::script::uses(
                    new_t[name],
                    configured.templates.iter(),
                ));
                for i in made.get(name).into_iter().flatten() {
                    match new_i.contains_key(i) {
                        true => todo.push(i.to_string()),
                        false => _ = deleted.insert(i.to_string()),
                    }
                }
            }
        }
        let Some(name) = todo.pop() else { break };
        let Some(i) = new_i.get(name.as_str()) else {
            continue;
        };
        if !taken.instances.insert(name) {
            continue;
        }
        templates.push(&i.template);
        if let Some(p) = i
            .parent
            .as_ref()
            .filter(|p| !old_i.contains_key(p.as_str()))
        {
            todo.push(p.clone());
        }
    }

    // A changed PLC only goes along when it was selected: it may stop the reading of others.
    let resolver = Resolver::new(&configured.templates, &configured.instances)?;
    let mut devices: BTreeSet<String> = selection.devices.iter().cloned().collect();
    for name in &taken.instances {
        for t in resolve_instance(&resolver, new_i[name.as_str()])? {
            devices.extend(t.device.filter(|d| !old_d.contains_key(d.as_str())));
        }
    }
    taken.devices = devices
        .into_iter()
        .filter(|d| {
            new_d.contains_key(d.as_str()) && old_d.get(d.as_str()) != new_d.get(d.as_str())
        })
        .collect();
    taken
        .instances
        .retain(|n| old_i.get(n.as_str()) != new_i.get(n.as_str()));

    let model = Model {
        templates: merge(&running.templates, &new_t, &taken.templates, |t| &t.name),
        instances: merge(&running.instances, &new_i, &taken.instances, |i| &i.name),
        devices: merge(&running.devices, &new_d, &taken.devices, |d| &d.name),
    };
    if !deleted.is_empty() {
        // Fine as long as the template change makes no difference to them.
        let before = Resolver::new(&running.templates, &running.instances)?;
        let after = Resolver::new(&model.templates, &model.instances)?;
        let mut names = Vec::new();
        for n in deleted {
            let i = old_i[n.as_str()];
            let now = resolve_instance(&before, i)?;
            if resolve_instance(&after, i).ok().as_ref() != Some(&now) {
                names.push(n);
            }
        }
        if !names.is_empty() {
            return Err(Error::Refused(Refused::DeletedInUse { names }));
        }
    }
    Ok(Composed {
        model,
        taken,
        removed: Taken::default(),
    })
}

/// `running` with the `taken` ones as configured, sorted by name.
fn merge<T: Clone>(
    running: &[T],
    configured: &HashMap<&str, &T>,
    taken: &BTreeSet<String>,
    name: impl Fn(&T) -> &String,
) -> Vec<T> {
    let mut out: BTreeMap<&str, &T> = running.iter().map(|x| (name(x).as_str(), x)).collect();
    for n in taken {
        if let Some(x) = configured.get(n.as_str()) {
            out.insert(n, x);
        }
    }
    out.into_values().cloned().collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::deploy::{plan, DeployStep};
    use crate::resolve::tests::{library, plant};

    fn model() -> Model {
        Model {
            templates: library(),
            instances: plant(),
            devices: Vec::new(),
        }
    }

    fn select(op: Op, names: &[&str]) -> Selection {
        Selection {
            op,
            instances: names.iter().map(|n| n.to_string()).collect(),
            templates: Vec::new(),
            devices: Vec::new(),
            below: false,
        }
    }

    fn names(m: &Model) -> Vec<&str> {
        m.instances.iter().map(|i| i.name.as_str()).collect()
    }

    fn bump(m: &mut Model, name: &str) {
        for i in m.instances.iter_mut().filter(|i| i.name == name) {
            i.version.patch += 1;
            i.description = "changed".into();
        }
    }

    fn refusal(r: Result<Composed, Error>) -> Refused {
        match r {
            Err(Error::Refused(r)) => r,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn only_the_selected_change_goes_live() {
        let running = model();
        let mut configured = model();
        bump(&mut configured, "P101");
        bump(&mut configured, "P102");
        let c = compose(&running, &configured, &select(Op::Deploy, &["P101"])).unwrap();
        assert_eq!(c.taken.instances, ["P101".to_string()].into());
        assert!(c.taken.templates.is_empty());
        let p = plan(&running, &c.model).unwrap();
        assert_eq!(p.steps.len(), 1);
        assert!(matches!(&p.steps[0], DeployStep::Change { instance, .. } if instance == "P101"));
    }

    #[test]
    fn what_it_is_part_of_goes_along() {
        let configured = model();
        let c = compose(
            &Model::default(),
            &configured,
            &select(Op::Deploy, &["P101"]),
        )
        .unwrap();
        let mut expected = vec!["P101"];
        let mut at = configured.instances.iter().find(|i| i.name == "P101");
        while let Some(p) = at.and_then(|i| i.parent.as_deref()) {
            expected.push(p);
            at = configured.instances.iter().find(|i| i.name == p);
        }
        expected.sort_unstable();
        assert!(expected.len() > 1);
        assert_eq!(names(&c.model), expected);
        assert!(plan(&Model::default(), &c.model).is_ok());
        // Everything below the top is everything.
        let mut all = select(Op::Deploy, &[expected_top(&configured)]);
        all.below = true;
        let c = compose(&Model::default(), &configured, &all).unwrap();
        assert_eq!(c.model.instances.len(), configured.instances.len());
    }

    fn expected_top(m: &Model) -> &str {
        &m.instances
            .iter()
            .find(|i| i.parent.is_none())
            .unwrap()
            .name
    }

    #[test]
    fn a_changed_template_takes_its_running_objects_along() {
        let running = model();
        let mut configured = model();
        let t = configured
            .templates
            .iter_mut()
            .find(|t| t.name == "Pomp")
            .unwrap();
        t.version.minor += 1;
        t.description = "new".into();
        bump(&mut configured, "P101");
        bump(&mut configured, "P102");
        let c = compose(&running, &configured, &select(Op::Deploy, &["P101"])).unwrap();
        assert!(c.taken.templates.contains("Pomp"));
        assert!(c.taken.instances.contains("P102"));

        // Deleted from the configuration, but the change makes no difference to it.
        configured.instances.retain(|i| i.name != "P102");
        let c = compose(&running, &configured, &select(Op::Deploy, &["P101"])).unwrap();
        assert!(names(&c.model).contains(&"P102"));
        // Now it does.
        for t in configured.templates.iter_mut().filter(|t| t.name == "Pomp") {
            t.attributes.pop();
        }
        let r = refusal(compose(
            &running,
            &configured,
            &select(Op::Deploy, &["P101"]),
        ));
        assert_eq!(
            r,
            Refused::DeletedInUse {
                names: vec!["P102".into()]
            }
        );
    }

    #[test]
    fn undeploy_takes_everything_below_and_nothing_else() {
        let running = model();
        let c = compose(&running, &running, &select(Op::Undeploy, &["P101"])).unwrap();
        assert_eq!(c.model.instances.len(), running.instances.len() - 1);
        let top = expected_top(&running).to_string();
        let c = compose(&running, &running, &select(Op::Undeploy, &[&top])).unwrap();
        assert!(c.model.instances.is_empty());
        let r = refusal(compose(
            &running,
            &running,
            &select(Op::Undeploy, &["P999"]),
        ));
        assert_eq!(
            r,
            Refused::Unknown {
                names: vec!["P999".into()]
            }
        );
    }
}
