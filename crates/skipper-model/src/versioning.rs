//! Which version comes next when an object changes.
//!
//! The rules (see also `docs/versioning.md`):
//!
//! | Change                                                         | Step  |
//! |----------------------------------------------------------------|-------|
//! | attribute/tag removed, data type changed, template or level changed, parameter added | MAJOR |
//! | attribute/tag added                                            | MINOR |
//! | anything else (address, description, unit, historise, ...)     | PATCH |

use crate::object::{Instance, Template};
use crate::resolve::ResolvedTag;
use semver::Version;
use skipper_core::version::{bump, ChangeKind};
use std::collections::BTreeMap;

/// Result of comparing two versions of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub kind: ChangeKind,
    /// Human-readable list of changes, for the audit trail and the deploy dialog.
    pub details: Vec<String>,
}

impl Change {
    pub fn next_version(&self, current: &Version) -> Version {
        bump(current, self.kind)
    }
}

struct Acc {
    kind: Option<ChangeKind>,
    details: Vec<String>,
}

impl Acc {
    fn new() -> Self {
        Acc {
            kind: None,
            details: Vec::new(),
        }
    }
    fn add(&mut self, kind: ChangeKind, msg: String) {
        self.kind = Some(self.kind.map_or(kind, |k| k.max(kind)));
        self.details.push(msg);
    }
    fn done(self) -> Option<Change> {
        self.kind.map(|kind| Change {
            kind,
            details: self.details,
        })
    }
}

/// Compare two definitions of a template. `None` when nothing changed.
pub fn template_change(old: &Template, new: &Template) -> Option<Change> {
    let mut acc = Acc::new();
    if old.level != new.level {
        acc.add(
            ChangeKind::Major,
            format!("level {} -> {}", old.level, new.level),
        );
    }
    if old.parent != new.parent {
        acc.add(
            ChangeKind::Major,
            format!("derives from {:?} -> {:?}", old.parent, new.parent),
        );
    }
    for p in &new.parameters {
        if !old.parameters.contains(p) {
            acc.add(ChangeKind::Major, format!("parameter `{p}` added"));
        }
    }
    for p in &old.parameters {
        if !new.parameters.contains(p) {
            acc.add(ChangeKind::Patch, format!("parameter `{p}` removed"));
        }
    }
    for a in &old.attributes {
        match new.attributes.iter().find(|b| b.name == a.name) {
            None => acc.add(ChangeKind::Major, format!("attribute `{}` removed", a.name)),
            Some(b) if b.data_type != a.data_type => acc.add(
                ChangeKind::Major,
                format!(
                    "attribute `{}`: type {} -> {}",
                    a.name, a.data_type, b.data_type
                ),
            ),
            Some(b) if b.alarms.len() > a.alarms.len() => acc.add(
                ChangeKind::Minor,
                format!("attribute `{}`: alarm added", a.name),
            ),
            Some(b) if b != a => {
                acc.add(ChangeKind::Patch, format!("attribute `{}` changed", a.name))
            }
            _ => {}
        }
    }
    for b in &new.attributes {
        if !old.attributes.iter().any(|a| a.name == b.name) {
            acc.add(ChangeKind::Minor, format!("attribute `{}` added", b.name));
        }
    }
    for s in &old.scripts {
        match new.scripts.iter().find(|b| b.name == s.name) {
            None => acc.add(ChangeKind::Minor, format!("script `{}` removed", s.name)),
            Some(b) if b != s => acc.add(ChangeKind::Patch, format!("script `{}` changed", s.name)),
            _ => {}
        }
    }
    for b in &new.scripts {
        if !old.scripts.iter().any(|s| s.name == b.name) {
            acc.add(ChangeKind::Minor, format!("script `{}` added", b.name));
        }
    }
    if old.batch != new.batch {
        let kind = if old.batch.is_none() {
            ChangeKind::Minor
        } else {
            ChangeKind::Patch
        };
        acc.add(kind, "batch binding changed".into());
    }
    if old.description != new.description {
        acc.add(ChangeKind::Patch, "description changed".into());
    }
    if old.description_i18n != new.description_i18n {
        acc.add(ChangeKind::Patch, "description translations changed".into());
    }
    acc.done()
}

/// Compare two definitions of an instance, including the tags they resolve to.
pub fn instance_change(
    old: &Instance,
    old_tags: &[ResolvedTag],
    new: &Instance,
    new_tags: &[ResolvedTag],
) -> Option<Change> {
    let mut acc = Acc::new();
    if old.template != new.template {
        acc.add(
            ChangeKind::Major,
            format!("template {} -> {}", old.template, new.template),
        );
    }
    let o: BTreeMap<&str, &ResolvedTag> =
        old_tags.iter().map(|t| (t.attribute.as_str(), t)).collect();
    let n: BTreeMap<&str, &ResolvedTag> =
        new_tags.iter().map(|t| (t.attribute.as_str(), t)).collect();
    for (k, a) in &o {
        match n.get(k) {
            None => acc.add(ChangeKind::Major, format!("tag `{}` removed", a.name)),
            Some(b) if b.data_type != a.data_type => acc.add(
                ChangeKind::Major,
                format!("tag `{}`: type {} -> {}", a.name, a.data_type, b.data_type),
            ),
            Some(b) => {
                if a.address != b.address {
                    let f = |x: &Option<crate::TagAddress>| {
                        x.as_ref().map_or("-".to_string(), ToString::to_string)
                    };
                    acc.add(
                        ChangeKind::Patch,
                        format!(
                            "tag `{}`: address {} -> {}",
                            a.name,
                            f(&a.address),
                            f(&b.address)
                        ),
                    );
                }
                if a.device != b.device && b.io_tag.is_some() {
                    acc.add(
                        ChangeKind::Patch,
                        format!("tag `{}`: PLC {:?} -> {:?}", a.name, a.device, b.device),
                    );
                }
                if a.alarms != b.alarms {
                    let k = if b.alarms.len() > a.alarms.len() {
                        ChangeKind::Minor
                    } else {
                        ChangeKind::Patch
                    };
                    acc.add(k, format!("tag `{}`: alarms changed", a.name));
                }
                if a.calc != b.calc {
                    acc.add(
                        ChangeKind::Patch,
                        format!("tag `{}`: calculation changed", a.name),
                    );
                }
                if a.historize != b.historize
                    || a.log_deadband != b.log_deadband
                    || a.publish != b.publish
                    || a.publish_deadband != b.publish_deadband
                    || a.role != b.role
                    || a.parameter != b.parameter
                    || a.unit != b.unit
                    || a.scan_group != b.scan_group
                    || a.description != b.description
                    || a.description_i18n != b.description_i18n
                    || a.access != b.access
                    || a.operate != b.operate
                    || a.internal != b.internal
                {
                    acc.add(
                        ChangeKind::Patch,
                        format!("tag `{}`: settings changed", a.name),
                    );
                }
            }
        }
    }
    for (k, b) in &n {
        if !o.contains_key(k) {
            acc.add(ChangeKind::Minor, format!("tag `{}` added", b.name));
        }
    }
    if old.parent != new.parent {
        acc.add(
            ChangeKind::Patch,
            format!("moved {:?} -> {:?}", old.parent, new.parent),
        );
    }
    if old.device != new.device {
        acc.add(
            ChangeKind::Patch,
            format!("device {:?} -> {:?}", old.device, new.device),
        );
    }
    if old.description != new.description {
        acc.add(ChangeKind::Patch, "description changed".into());
    }
    if old.description_i18n != new.description_i18n {
        acc.add(ChangeKind::Patch, "description translations changed".into());
    }
    if acc.kind.is_none() && old.io_links != new.io_links {
        // Same addresses, but now by way of the I/O list or under another tag name.
        acc.add(ChangeKind::Patch, "I/O links changed".into());
    }
    if acc.kind.is_none() && (old.parameters != new.parameters || old.overrides != new.overrides) {
        // Parameters changed but resolved to the same tags (e.g. an unused parameter).
        acc.add(ChangeKind::Patch, "parameters changed".into());
    }
    acc.done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::Attribute;
    use crate::resolve::tests::{library, plant};
    use crate::resolve::{resolve_instance, Resolver};
    use skipper_core::DataType;

    #[test]
    fn script_rules() {
        use crate::object::{Script, Trigger};
        let a = Template::new("T", crate::EquipmentLevel::ControlModule);
        let b = a
            .clone()
            .script(Script::new("S", Trigger::Interval { ms: 1000 }, "pass"));
        assert_eq!(
            template_change(&a, &b).map(|c| c.kind),
            Some(ChangeKind::Minor)
        );
        let mut c = b.clone();
        c.scripts[0].code = "me.X = 1".into();
        assert_eq!(
            template_change(&b, &c).map(|c| c.kind),
            Some(ChangeKind::Patch)
        );
        assert_eq!(
            template_change(&c, &a).map(|c| c.kind),
            Some(ChangeKind::Minor)
        );
    }

    #[test]
    fn template_rules() {
        let old = library()[2].clone();
        assert_eq!(template_change(&old, &old), None);

        let mut added = old.clone();
        added
            .attributes
            .push(Attribute::new("Hours", DataType::DInt));
        assert_eq!(
            template_change(&old, &added).map(|c| c.kind),
            Some(ChangeKind::Minor)
        );

        let mut retyped = old.clone();
        retyped.attributes[2].data_type = DataType::Int;
        let c = template_change(&old, &retyped);
        assert_eq!(c.as_ref().map(|c| c.kind), Some(ChangeKind::Major));
        assert_eq!(
            c.map(|c| c.next_version(&Version::new(1, 4, 2))),
            Some(Version::new(2, 0, 0))
        );

        let mut unit = old.clone();
        unit.attributes[2].unit = Some("Hz".into());
        assert_eq!(
            template_change(&old, &unit).map(|c| c.kind),
            Some(ChangeKind::Patch)
        );
    }

    #[test]
    fn instance_rules() {
        let t = library();
        let i = plant();
        let mut moved = i.clone();
        moved[2] = moved[2].clone().param("base", 40);
        let r_old = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let r_new = Resolver::new(&t, &moved).unwrap_or_else(|e| panic!("{e}"));
        let a = resolve_instance(&r_old, &i[2]).unwrap_or_default();
        let b = resolve_instance(&r_new, &moved[2]).unwrap_or_default();
        let c =
            instance_change(&i[2], &a, &moved[2], &b).unwrap_or_else(|| panic!("change expected"));
        assert_eq!(c.kind, ChangeKind::Patch);
        assert!(
            c.details
                .iter()
                .any(|d| d.contains("DB10.DBX0.0") && d.contains("DB10.DBX40.0")),
            "{:?}",
            c.details
        );

        let mut other = i.clone();
        other[2].template = "Motor".into();
        let r = Resolver::new(&t, &other).unwrap_or_else(|e| panic!("{e}"));
        let b = resolve_instance(&r, &other[2]).unwrap_or_default();
        assert_eq!(
            instance_change(&i[2], &a, &other[2], &b).map(|c| c.kind),
            Some(ChangeKind::Major)
        );
        assert_eq!(instance_change(&i[2], &a, &i[2], &a), None);
    }
}
