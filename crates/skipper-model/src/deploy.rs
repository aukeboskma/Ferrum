//! Deploy planning: what changes when the configured model goes live.
//!
//! The configuration database holds the *configured* model; the runtime runs
//! a *deployed* snapshot. A deploy plan lists, per instance, whether it is
//! added, changed (with its old and new version and the reasons) or removed.
//! Applying the plan is the runtime's job; this module only decides.

use crate::object::{Instance, Template};
use crate::resolve::{resolve_instance, ModelError, ResolvedTag, Resolver};
use crate::versioning::{instance_change, Change};
use semver::Version;
use serde::Serialize;
use std::collections::BTreeMap;

/// A full, consistent model: what is configured or what is deployed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct Model {
    pub templates: Vec<Template>,
    pub instances: Vec<Instance>,
    #[serde(default)]
    pub devices: Vec<crate::object::Device>,
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DeployStep {
    Add {
        instance: String,
        version: Version,
        tags: usize,
    },
    Change {
        instance: String,
        from: Version,
        to: Version,
        details: Vec<String>,
    },
    Remove {
        instance: String,
        version: Version,
    },
    /// A template that is new or has another version than the deployed one, e.g. because
    /// a script changed. `from` is `None` for a new template.
    Template {
        template: String,
        from: Option<Version>,
        to: Version,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize, Default)]
pub struct DeployPlan {
    pub steps: Vec<DeployStep>,
    /// Instances whose definition changed but whose version was not bumped yet,
    /// with the version they should get. The engineering layer bumps them on save;
    /// a plan with entries here is refused.
    pub unversioned: Vec<(String, Version, Version)>,
}

impl DeployPlan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

fn tags_by_instance(
    r: &Resolver<'_>,
    instances: &[Instance],
) -> Result<BTreeMap<String, Vec<ResolvedTag>>, ModelError> {
    instances
        .iter()
        .map(|i| Ok((i.name.clone(), resolve_instance(r, i)?)))
        .collect()
}

/// Compare the deployed model with the configured one.
pub fn plan(deployed: &Model, configured: &Model) -> Result<DeployPlan, Vec<ModelError>> {
    let rc = Resolver::new(&configured.templates, &configured.instances).map_err(|e| vec![e])?;
    rc.validate()?;
    let rd = Resolver::new(&deployed.templates, &deployed.instances).map_err(|e| vec![e])?;
    let new_tags = tags_by_instance(&rc, &configured.instances).map_err(|e| vec![e])?;
    let errors = crate::runtime::check_devices(&configured.devices, new_tags.values().flatten());
    if !errors.is_empty() {
        return Err(errors);
    }
    let old_tags = tags_by_instance(&rd, &deployed.instances).map_err(|e| vec![e])?;

    let old: BTreeMap<&str, &Instance> = deployed
        .instances
        .iter()
        .map(|i| (i.name.as_str(), i))
        .collect();
    let new: BTreeMap<&str, &Instance> = configured
        .instances
        .iter()
        .map(|i| (i.name.as_str(), i))
        .collect();
    let mut p = DeployPlan::default();
    for (name, n) in &new {
        match old.get(name) {
            None => p.steps.push(DeployStep::Add {
                instance: name.to_string(),
                version: n.version.clone(),
                tags: new_tags.get(*name).map_or(0, Vec::len),
            }),
            Some(o) => {
                let empty = Vec::new();
                let change: Option<Change> = instance_change(
                    o,
                    old_tags.get(*name).unwrap_or(&empty),
                    n,
                    new_tags.get(*name).unwrap_or(&empty),
                );
                if let Some(c) = change {
                    let expected = c.next_version(&o.version);
                    if n.version <= o.version {
                        p.unversioned
                            .push((name.to_string(), o.version.clone(), expected));
                    }
                    p.steps.push(DeployStep::Change {
                        instance: name.to_string(),
                        from: o.version.clone(),
                        to: n.version.clone(),
                        details: c.details,
                    });
                }
            }
        }
    }
    for (name, o) in &old {
        if !new.contains_key(name) {
            p.steps.push(DeployStep::Remove {
                instance: name.to_string(),
                version: o.version.clone(),
            });
        }
    }
    // Only templates that are in use matter to the runtime: directly, or as the
    // ancestor of a template in use; and those with functions that scripts share.
    let mut used: std::collections::HashSet<&str> = configured
        .templates
        .iter()
        .filter(|t| crate::script::shares(t))
        .map(|t| t.name.as_str())
        .collect();
    for i in &configured.instances {
        let mut t = Some(i.template.as_str());
        while let Some(name) = t {
            if !used.insert(name) {
                break;
            }
            t = configured
                .templates
                .iter()
                .find(|x| x.name == name)
                .and_then(|x| x.parent.as_deref());
        }
    }
    for t in &configured.templates {
        let old_t = deployed.templates.iter().find(|o| o.name == t.name);
        if old_t.is_some_and(|o| o.version == t.version) {
            continue;
        }
        if old_t.is_some() || used.contains(t.name.as_str()) {
            p.steps.push(DeployStep::Template {
                template: t.name.clone(),
                from: old_t.map(|o| o.version.clone()),
                to: t.version.clone(),
            });
        }
    }
    Ok(p)
}

/// Bump the version of every configured instance that differs from its deployed
/// counterpart (and has not been bumped already). Returns the instances bumped.
/// Used when saving changes in the engineering environment.
pub fn bump_versions(
    deployed: &Model,
    configured: &mut Model,
) -> Result<Vec<(String, Version)>, Vec<ModelError>> {
    let p = plan(deployed, configured)?;
    let mut bumped = Vec::new();
    for (name, _, next) in p.unversioned {
        if let Some(i) = configured.instances.iter_mut().find(|i| i.name == name) {
            i.version = next.clone();
            bumped.push((name, next));
        }
    }
    Ok(bumped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::tests::{library, plant};

    fn model() -> Model {
        Model {
            templates: library(),
            instances: plant(),
            devices: Vec::new(),
        }
    }

    #[test]
    fn first_deploy_adds_everything() {
        let p = plan(&Model::default(), &model()).unwrap_or_default();
        let adds = p
            .steps
            .iter()
            .filter(|s| matches!(s, DeployStep::Add { .. }))
            .count();
        assert_eq!(adds, 4);
        // Templates in use come along; unused ones do not.
        let templates: Vec<&str> = p
            .steps
            .iter()
            .filter_map(|s| match s {
                DeployStep::Template {
                    template,
                    from: None,
                    ..
                } => Some(template.as_str()),
                _ => None,
            })
            .collect();
        assert!(templates.contains(&"Pomp") && !templates.is_empty());
    }

    #[test]
    fn change_requires_version_bump() {
        let deployed = model();
        let mut configured = model();
        configured.instances[2] = configured.instances[2].clone().param("base", 40);
        configured.instances.retain(|i| i.name != "P102");
        configured.instances.push(
            crate::object::Instance::new("P103", "Pomp")
                .on_device("PLC1")
                .param("db", 11)
                .param("base", 0),
        );

        let p = plan(&deployed, &configured).unwrap_or_default();
        assert_eq!(p.unversioned.len(), 1);
        assert!(p
            .steps
            .iter()
            .any(|s| matches!(s, DeployStep::Remove { instance, .. } if instance == "P102")));
        assert!(p
            .steps
            .iter()
            .any(|s| matches!(s, DeployStep::Add { instance, tags: 4, .. } if instance == "P103")));

        let bumped = bump_versions(&deployed, &mut configured).unwrap_or_default();
        assert_eq!(bumped, vec![("P101".to_string(), Version::new(1, 0, 1))]);
        let p = plan(&deployed, &configured).unwrap_or_default();
        assert!(p.unversioned.is_empty());
        assert!(p
            .steps
            .iter()
            .any(|s| matches!(s, DeployStep::Change { to, .. } if *to == Version::new(1, 0, 1))));
    }

    #[test]
    fn invalid_model_is_refused() {
        let mut configured = model();
        configured.instances[2].parameters.clear();
        assert!(plan(&Model::default(), &configured).is_err());
    }
}
