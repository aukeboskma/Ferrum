//! From templates and instances to concrete tags.

use crate::address::TagAddress;
use crate::object::{Access, Attribute, Instance, Script, TagRole, Template, Trigger};
use serde::Serialize;
use skipper_core::alarm::MAX_PRIORITY;
use skipper_core::DataType;
use std::collections::{BTreeMap, HashMap, HashSet};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModelError {
    #[error("template `{0}` does not exist")]
    UnknownTemplate(String),
    #[error("template `{0}` derives from itself (directly or indirectly)")]
    TemplateCycle(String),
    #[error("{0} `{1}` is defined twice")]
    Duplicate(&'static str, String),
    #[error("instance `{instance}`: parent `{parent}` does not exist")]
    UnknownParent { instance: String, parent: String },
    #[error("instance `{instance}` ({child}) cannot be placed in `{parent}` ({parent_level})")]
    Level {
        instance: String,
        child: String,
        parent: String,
        parent_level: String,
    },
    #[error("instance `{instance}` is its own ancestor")]
    ParentCycle { instance: String },
    #[error("instance `{instance}`: parameter `{param}` is missing")]
    MissingParameter { instance: String, param: String },
    #[error("instance `{instance}`, attribute `{attribute}`: {msg}")]
    Io {
        instance: String,
        attribute: String,
        msg: String,
    },
    #[error("template `{template}`, attribute `{attribute}`: {msg}")]
    Calc {
        template: String,
        attribute: String,
        msg: String,
    },
    #[error("{0}")]
    IoList(String),
    #[error("instance `{instance}` has I/O but no device")]
    NoDevice { instance: String },
    #[error("instance `{instance}`: override for unknown attribute `{attribute}`")]
    UnknownOverride { instance: String, attribute: String },
    #[error("invalid name `{0}`: use letters, digits, `_` and `-`, starting with a letter")]
    Name(String),
    #[error("template `{template}`, batch binding: {msg}")]
    Batch { template: String, msg: String },
    #[error("template `{template}`, script `{script}`: {msg}")]
    Script {
        template: String,
        script: String,
        msg: String,
    },
}

/// A script bound to one instance, ready for the script host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedScript {
    /// `<instance>.<script>`
    pub id: String,
    pub instance: String,
    pub code: String,
    /// Interval in ms, or `None` for change-triggered scripts.
    pub interval_ms: Option<u64>,
    /// Full tag name for change-triggered scripts.
    pub on_change: Option<String>,
    /// Runs in the first scan only.
    pub on_start: bool,
    /// Runs at these times.
    pub clock: Option<crate::script::Clock>,
    /// Never runs: functions for other scripts. It belongs to no instance.
    pub shared: bool,
    /// Versions of the object and its templates: another one gives a first scan.
    pub version: String,
    pub timeout_ms: u64,
}

/// A concrete tag produced from an instance attribute.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResolvedTag {
    /// `<instance>.<attribute>`
    pub name: String,
    pub instance: String,
    pub attribute: String,
    pub data_type: DataType,
    pub device: Option<String>,
    pub address: Option<TagAddress>,
    /// Formula with full tag names, for a calculated tag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calc: Option<crate::calc::Calc>,
    /// Kept by Skipper itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub internal: Option<crate::internal::Internal>,
    /// Name in the I/O list when the attribute is linked to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub io_tag: Option<String>,
    pub historize: bool,
    /// Historian deadband (absolute, engineering units); `None` = store every change.
    pub log_deadband: Option<f64>,
    /// Publish via MQTT.
    pub publish: bool,
    /// MQTT deadband (absolute, engineering units); `None` = publish every change.
    pub publish_deadband: Option<f64>,
    pub role: Option<TagRole>,
    /// Backed up daily (see [`Attribute::parameter`]).
    pub parameter: bool,
    pub access: Access,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operate: Option<crate::operate::Operate>,
    pub scan_group: String,
    pub unit: Option<String>,
    pub description: String,
    /// `description` in other languages (template, merged with the instance override).
    #[serde(skip_serializing_if = "skipper_core::i18n::Translations::is_empty")]
    pub description_i18n: skipper_core::i18n::Translations,
    pub alarms: Vec<skipper_core::alarm::AlarmDef>,
}

/// Names of objects: start with a letter; letters, digits, `_`, `-`.
pub fn valid_name(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(ch) if ch.is_ascii_alphabetic())
        && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

/// Expand `{name}` and `{name+N}` / `{name-N}` placeholders.
pub fn expand(pattern: &str, params: &BTreeMap<String, String>) -> Result<String, String> {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let end = after
            .find('}')
            .ok_or_else(|| format!("unclosed `{{` in `{pattern}`"))?;
        let expr = after[..end].trim();
        let (name, delta) = match expr.find(['+', '-']) {
            Some(p) => {
                let n: i64 = expr[p + 1..]
                    .trim()
                    .parse()
                    .map_err(|_| format!("bad offset in `{{{expr}}}`"))?;
                (
                    expr[..p].trim(),
                    if &expr[p..p + 1] == "-" { -n } else { n },
                )
            }
            None => (expr, 0),
        };
        let v = params
            .get(name)
            .ok_or_else(|| format!("parameter `{name}` is not set"))?;
        if delta == 0 {
            out.push_str(v);
        } else {
            let base: i64 = v
                .trim()
                .parse()
                .map_err(|_| format!("parameter `{name}` = `{v}` is not a number"))?;
            out.push_str(&(base + delta).to_string());
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Holds a consistent set of templates and instances.
pub struct Resolver<'a> {
    templates: HashMap<&'a str, &'a Template>,
    instances: HashMap<&'a str, &'a Instance>,
}

impl<'a> Resolver<'a> {
    pub fn new(templates: &'a [Template], instances: &'a [Instance]) -> Result<Self, ModelError> {
        let mut t = HashMap::new();
        for x in templates {
            if !valid_name(&x.name) {
                return Err(ModelError::Name(x.name.clone()));
            }
            if t.insert(x.name.as_str(), x).is_some() {
                return Err(ModelError::Duplicate("template", x.name.clone()));
            }
        }
        let mut i = HashMap::new();
        for x in instances {
            if !valid_name(&x.name) {
                return Err(ModelError::Name(x.name.clone()));
            }
            if i.insert(x.name.as_str(), x).is_some() {
                return Err(ModelError::Duplicate("instance", x.name.clone()));
            }
        }
        Ok(Self {
            templates: t,
            instances: i,
        })
    }

    pub fn template(&self, name: &str) -> Result<&'a Template, ModelError> {
        self.templates
            .get(name)
            .copied()
            .ok_or_else(|| ModelError::UnknownTemplate(name.to_string()))
    }

    /// Attributes including inherited ones (a derived template replaces an attribute with the same name),
    /// and required parameters of the whole chain.
    pub fn effective(&self, template: &str) -> Result<(Vec<Attribute>, Vec<String>), ModelError> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = Some(template.to_string());
        while let Some(name) = cur {
            if !seen.insert(name.clone()) {
                return Err(ModelError::TemplateCycle(template.to_string()));
            }
            let t = self.template(&name)?;
            chain.push(t);
            cur = t.parent.clone();
        }
        let mut attrs: Vec<Attribute> = Vec::new();
        let mut params: Vec<String> = Vec::new();
        for t in chain.iter().rev() {
            for a in &t.attributes {
                match attrs.iter_mut().find(|x| x.name == a.name) {
                    Some(x) => *x = a.clone(),
                    None => attrs.push(a.clone()),
                }
            }
            for p in &t.parameters {
                if !params.contains(p) {
                    params.push(p.clone());
                }
            }
        }
        Ok((attrs, params))
    }

    /// Scripts including inherited ones (a derived template replaces a script with the same name).
    pub fn effective_scripts(&self, template: &str) -> Result<Vec<Script>, ModelError> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = Some(template.to_string());
        while let Some(name) = cur {
            if !seen.insert(name.clone()) {
                return Err(ModelError::TemplateCycle(template.to_string()));
            }
            let t = self.template(&name)?;
            chain.push(t);
            cur = t.parent.clone();
        }
        let mut out: Vec<Script> = Vec::new();
        for t in chain.iter().rev() {
            for s in &t.scripts {
                match out.iter_mut().find(|x| x.name == s.name) {
                    Some(x) => *x = s.clone(),
                    None => out.push(s.clone()),
                }
            }
        }
        Ok(out)
    }

    /// For example `1.0.2 Tank 1.3.0 Vessel 1.0.0`; the chain is without cycles here.
    fn versions(&self, inst: &Instance) -> Result<String, ModelError> {
        let mut out = inst.version.to_string();
        let mut cur = Some(inst.template.as_str());
        while let Some(name) = cur {
            let t = self.template(name)?;
            out.push_str(&format!(" {} {}", t.name, t.version));
            cur = t.parent.as_deref();
        }
        Ok(out)
    }

    /// Scripts of one instance.
    pub fn scripts(&self, inst: &Instance) -> Result<Vec<ResolvedScript>, ModelError> {
        let (attrs, _) = self.effective(&inst.template)?;
        let version = self.versions(inst)?;
        self.effective_scripts(&inst.template)?
            .into_iter()
            .filter(|s| s.trigger != Trigger::Shared)
            .map(|s| {
                let err = |msg: String| ModelError::Script {
                    template: inst.template.clone(),
                    script: s.name.clone(),
                    msg,
                };
                if !valid_name(&s.name) {
                    return Err(ModelError::Name(s.name.clone()));
                }
                let mut clock = None;
                let (interval_ms, on_change) = match &s.trigger {
                    Trigger::Interval { ms } if *ms < 100 => {
                        return Err(err(format!(
                            "interval {ms} ms is below the minimum of 100 ms"
                        )))
                    }
                    Trigger::Interval { ms } => (Some(*ms), None),
                    Trigger::Start | Trigger::Shared => (None, None),
                    Trigger::Time { at, days } => {
                        clock = Some(crate::script::Clock::new(at, days).map_err(err)?);
                        (None, None)
                    }
                    Trigger::Change { attribute } => {
                        let tag = crate::script::trigger_tag(self, inst, &attrs, attribute);
                        (None, Some(tag.map_err(err)?))
                    }
                };
                Ok(ResolvedScript {
                    id: format!("{}.{}", inst.name, s.name),
                    instance: inst.name.clone(),
                    code: s.code,
                    interval_ms,
                    on_change,
                    on_start: s.trigger == Trigger::Start,
                    clock,
                    shared: false,
                    version: version.clone(),
                    timeout_ms: s.timeout_ms.clamp(10, 60_000),
                })
            })
            .collect()
    }

    /// Batch binding of a unit instance as full tag names, e.g. `("batch_id", "TA-110129.BatchId")`.
    /// `None` when the template (chain) has no binding; the nearest template's binding wins.
    pub fn batch_tags(
        &self,
        inst: &Instance,
    ) -> Result<Option<Vec<(&'static str, String)>>, ModelError> {
        let mut cur = Some(inst.template.as_str());
        let mut binding = None;
        let mut guard = 0;
        while let Some(name) = cur {
            guard += 1;
            if guard > 64 {
                return Err(ModelError::TemplateCycle(inst.template.clone()));
            }
            let t = self.template(name)?;
            if let Some(b) = &t.batch {
                binding = Some((t.name.clone(), b.clone()));
                break;
            }
            cur = t.parent.as_deref();
        }
        let Some((tname, b)) = binding else {
            return Ok(None);
        };
        let (attrs, _) = self.effective(&inst.template)?;
        b.fields()
            .into_iter()
            .map(
                |(field, attr)| match attrs.iter().find(|a| a.name == attr) {
                    Some(a) if field == "held" && a.data_type != DataType::Bool => {
                        Err(ModelError::Batch {
                            template: tname.clone(),
                            msg: format!("`held` attribute `{attr}` must be BOOL"),
                        })
                    }
                    Some(_) => Ok((field, format!("{}.{attr}", inst.name))),
                    None => Err(ModelError::Batch {
                        template: tname.clone(),
                        msg: format!("{field}: attribute `{attr}` does not exist"),
                    }),
                },
            )
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    pub(crate) fn instance(&self, name: &str) -> Option<&'a Instance> {
        self.instances.get(name).copied()
    }

    /// All scripts of all instances and the shared functions, sorted by id.
    pub fn all_scripts(&self) -> Result<Vec<ResolvedScript>, ModelError> {
        let mut out = Vec::new();
        for inst in self.instances.values() {
            out.extend(self.scripts(inst)?);
        }
        out.extend(crate::script::modules(self.templates.values().copied()));
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    /// Check every instance: template, parameters, hierarchy and I/O.
    pub fn validate(&self) -> Result<(), Vec<ModelError>> {
        let mut errors = Vec::new();
        let mut names: Vec<&&str> = self.instances.keys().collect();
        names.sort();
        for name in names {
            let inst = self.instances[*name];
            if let Err(e) = self.check_hierarchy(inst) {
                errors.push(e);
            }
            match resolve_instance(self, inst) {
                Err(e) => errors.push(e),
                Ok(_) => {
                    if let Err(e) = self.scripts(inst) {
                        errors.push(e);
                    }
                    if let Err(e) = self.batch_tags(inst) {
                        errors.push(e);
                    }
                }
            }
        }
        errors.extend(crate::script::check(self.templates.values().copied()));
        for t in self.templates.values() {
            for a in t.attributes.iter().filter(|a| a.calc.is_some()) {
                let (_, params) = self.effective(&t.name).map_err(|e| vec![e])?;
                if let Some(Err(msg)) = a.calc.as_ref().map(|c| c.check_template(a, &params)) {
                    errors.push(ModelError::Calc {
                        template: t.name.clone(),
                        attribute: a.name.clone(),
                        msg,
                    });
                }
            }
        }
        let calculates = self
            .templates
            .values()
            .any(|t| t.attributes.iter().any(|a| a.calc.is_some()))
            || self
                .instances
                .values()
                .any(|i| i.overrides.values().any(|o| o.calc.is_some()));
        if errors.is_empty() && calculates {
            errors = crate::calc::check(&self.all_tags().map_err(|e| vec![e])?);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn check_hierarchy(&self, inst: &Instance) -> Result<(), ModelError> {
        let level = self.template(&inst.template)?.level;
        if let Some(p) = &inst.parent {
            let parent =
                self.instances
                    .get(p.as_str())
                    .ok_or_else(|| ModelError::UnknownParent {
                        instance: inst.name.clone(),
                        parent: p.clone(),
                    })?;
            let plevel = self.template(&parent.template)?.level;
            if !plevel.may_contain(level) {
                return Err(ModelError::Level {
                    instance: inst.name.clone(),
                    child: level.to_string(),
                    parent: p.clone(),
                    parent_level: plevel.to_string(),
                });
            }
        }
        // Ancestor cycle check.
        let mut seen = HashSet::new();
        let mut cur = inst.parent.as_deref();
        while let Some(p) = cur {
            if p == inst.name || !seen.insert(p) {
                return Err(ModelError::ParentCycle {
                    instance: inst.name.clone(),
                });
            }
            cur = self.instances.get(p).and_then(|i| i.parent.as_deref());
        }
        Ok(())
    }

    /// Path from the top of the hierarchy, e.g. `Fabriek/Ontvangst/Tank1/P101`.
    pub fn path(&self, instance: &str) -> String {
        let mut parts = vec![instance.to_string()];
        let mut cur = self.instances.get(instance).and_then(|i| i.parent.clone());
        let mut guard = 0;
        while let Some(p) = cur {
            guard += 1;
            if guard > 64 {
                break;
            }
            cur = self
                .instances
                .get(p.as_str())
                .and_then(|i| i.parent.clone());
            parts.push(p);
        }
        parts.reverse();
        parts.join("/")
    }

    /// All tags of all instances, sorted by name.
    pub fn all_tags(&self) -> Result<Vec<ResolvedTag>, ModelError> {
        let mut out = Vec::new();
        for inst in self.instances.values() {
            out.extend(resolve_instance(self, inst)?);
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
}

/// Address behind a link, read as the attribute's own data type.
fn linked_address(l: &crate::io::IoLink, data_type: DataType) -> Result<TagAddress, String> {
    let point =
        TagAddress::parse(&l.address, None).map_err(|e| format!("I/O tag `{}`: {e}", l.tag))?;
    if !crate::io::compatible(point.data_type(), data_type) {
        return Err(format!(
            "I/O tag `{}` is {}, the attribute is {data_type}",
            l.tag,
            point.data_type()
        ));
    }
    Ok(point.with_data_type(data_type))
}

/// Tags of one instance.
pub fn resolve_instance(r: &Resolver<'_>, inst: &Instance) -> Result<Vec<ResolvedTag>, ModelError> {
    let (attrs, params) = r.effective(&inst.template)?;
    for p in &params {
        if !inst.parameters.contains_key(p) {
            return Err(ModelError::MissingParameter {
                instance: inst.name.clone(),
                param: p.clone(),
            });
        }
    }
    for k in inst.overrides.keys() {
        if !attrs.iter().any(|a| &a.name == k) {
            return Err(ModelError::UnknownOverride {
                instance: inst.name.clone(),
                attribute: k.clone(),
            });
        }
    }
    let mut out = Vec::with_capacity(attrs.len());
    let names: HashSet<String> = attrs.iter().map(|a| a.name.clone()).collect();
    for a in attrs {
        let ov = inst.overrides.get(&a.name);
        let internal = crate::internal::Internal::of(&a, ov);
        // An object can make internal what has an address or a formula in the template.
        let replaced = ov.is_some_and(|o| o.internal.is_some());
        let io = ov
            .and_then(|o| o.io.clone())
            .or(a.io.clone().filter(|_| !replaced));
        let io_err = |msg: String| ModelError::Io {
            instance: inst.name.clone(),
            attribute: a.name.clone(),
            msg,
        };
        if let Some(o) = &a.operate {
            o.validate(a.data_type).map_err(io_err)?;
        }
        let link = inst.io_links.get(&a.name);
        let address = match io {
            Some(l) if crate::io::link_pattern(&l).is_some() => match link {
                Some(l) => Some(linked_address(l, a.data_type).map_err(io_err)?),
                None => None,
            },
            Some(pattern) if !pattern.trim().is_empty() => {
                if inst.device.is_none() {
                    return Err(ModelError::NoDevice {
                        instance: inst.name.clone(),
                    });
                }
                // `{name}` is the object itself, as in links to the I/O list.
                let text = if pattern.contains("{name") {
                    let mut params = inst.parameters.clone();
                    params
                        .entry("name".to_string())
                        .or_insert_with(|| inst.name.clone());
                    expand(&pattern, &params)
                } else {
                    expand(&pattern, &inst.parameters)
                }
                .map_err(io_err)?;
                Some(TagAddress::parse(&text, Some(a.data_type)).map_err(io_err)?)
            }
            _ => None,
        };
        let calc = match ov
            .and_then(|o| o.calc.as_ref())
            .or(a.calc.as_ref().filter(|_| !replaced))
        {
            Some(c) => Some(
                c.resolve(&a, address.is_some(), inst, |n| names.contains(n))
                    .map_err(io_err)?,
            ),
            None => None,
        };
        if let Some(i) = &internal {
            i.check(&a, address.is_some() || calc.is_some())
                .map_err(io_err)?;
        }
        let check_deadband = |d: Option<f64>, what: &str| match d {
            Some(d) if d < 0.0 || !d.is_finite() => Err(ModelError::Io {
                instance: inst.name.clone(),
                attribute: a.name.clone(),
                msg: format!("{what} deadband must be zero or positive"),
            }),
            d => Ok(d.filter(|d| *d > 0.0)),
        };
        let deadband = check_deadband(ov.and_then(|o| o.log_deadband).or(a.log_deadband), "log")?;
        let alarms = ov.and_then(|o| o.alarms.as_ref()).unwrap_or(&a.alarms);
        if let Some(d) = alarms
            .iter()
            .find(|d| !(1..=MAX_PRIORITY).contains(&d.priority))
        {
            return Err(ModelError::Io {
                instance: inst.name.clone(),
                attribute: a.name.clone(),
                msg: format!("alarm `{}`: priority must be 1 to {MAX_PRIORITY}", d.name),
            });
        }
        let publish_deadband = check_deadband(
            ov.and_then(|o| o.publish_deadband).or(a.publish_deadband),
            "publish",
        )?;
        out.push(ResolvedTag {
            name: format!("{}.{}", inst.name, a.name),
            instance: inst.name.clone(),
            attribute: a.name.clone(),
            data_type: a.data_type,
            device: match (&calc, link) {
                _ if internal.is_some() => Some(crate::internal::DEVICE.to_string()),
                (Some(_), _) => Some(crate::calc::DEVICE.to_string()),
                (None, Some(l)) => Some(l.device.clone()),
                (None, None) => inst.device.clone(),
            },
            io_tag: link.map(|l| l.tag.clone()),
            address,
            // A calculated value is there to be kept.
            historize: calc.is_some() || ov.and_then(|o| o.historize).unwrap_or(a.historize),
            calc,
            internal,
            log_deadband: deadband,
            publish: ov.and_then(|o| o.publish).unwrap_or(a.publish),
            publish_deadband,
            role: a.role,
            parameter: a.parameter,
            access: a.access,
            operate: a.operate.clone(),
            scan_group: ov
                .and_then(|o| o.scan_group.clone())
                .or(a.scan_group.clone())
                .unwrap_or_else(|| "default".into()),
            unit: ov.and_then(|o| o.unit.clone()).or(a.unit.clone()),
            description: ov
                .and_then(|o| o.description.clone())
                .unwrap_or(a.description.clone()),
            description_i18n: match ov {
                // An instance with its own base description does not inherit the
                // template's translations: they translate a different text.
                Some(o) if o.description.is_some() => o.description_i18n.clone(),
                Some(o) => {
                    let mut m = a.description_i18n.clone();
                    m.extend(o.description_i18n.clone());
                    m
                }
                None => a.description_i18n.clone(),
            },
            alarms: alarms.clone(),
        });
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::hierarchy::EquipmentLevel as L;
    use crate::object::AttributeOverride;

    pub fn library() -> Vec<Template> {
        vec![
            Template::new("Area", L::Area),
            Template::new("Tank", L::Unit).attr(
                Attribute::new("Level", DataType::Real)
                    .io("DB{db}.DBD0")
                    .historize()
                    .unit("%"),
            ),
            Template::new("Motor", L::ControlModule)
                .param("db")
                .param("base")
                .attr(
                    Attribute::new("Running", DataType::Bool)
                        .io("DB{db}.DBX{base}.0")
                        .historize(),
                )
                .attr(
                    Attribute::new("Fault", DataType::Bool)
                        .io("DB{db}.DBX{base}.1")
                        .historize(),
                )
                .attr(
                    Attribute::new("Speed", DataType::Real)
                        .io("DB{db}.DBD{base+2}")
                        .unit("rpm"),
                ),
            Template::new("Pomp", L::ControlModule)
                .derive_from("Motor")
                .attr(
                    Attribute::new("Flow", DataType::Real)
                        .io("DB{db}.DBD{base+6}")
                        .historize()
                        .unit("m3/h"),
                )
                .attr(
                    Attribute::new("Speed", DataType::Real)
                        .io("DB{db}.DBD{base+2}")
                        .unit("%")
                        .writable(),
                ),
        ]
    }

    pub fn plant() -> Vec<Instance> {
        vec![
            Instance::new("Ontvangst", "Area"),
            Instance::new("Tank1", "Tank")
                .in_parent("Ontvangst")
                .on_device("PLC1")
                .param("db", 20),
            Instance::new("P101", "Pomp")
                .in_parent("Tank1")
                .on_device("PLC1")
                .param("db", 10)
                .param("base", 0),
            Instance::new("P102", "Pomp")
                .in_parent("Tank1")
                .on_device("PLC1")
                .param("db", 10)
                .param("base", 10),
        ]
    }

    #[test]
    fn expands_placeholders() {
        let p: BTreeMap<String, String> = [
            ("db".to_string(), "10".to_string()),
            ("base".to_string(), "20".to_string()),
        ]
        .into();
        assert_eq!(
            expand("DB{db}.DBD{base+4}", &p).as_deref(),
            Ok("DB10.DBD24")
        );
        assert_eq!(
            expand("DB{db}.DBX{base - 2}.1", &p).as_deref(),
            Ok("DB10.DBX18.1")
        );
        assert!(expand("DB{nope}", &p).is_err());
        assert!(expand("DB{db", &p).is_err());
    }

    #[test]
    fn inheritance_and_resolution() {
        let (t, i) = (library(), plant());
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.validate(), Ok(()));
        let tags = resolve_instance(&r, &i[3]).unwrap_or_default();
        let names: Vec<&str> = tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["P102.Running", "P102.Fault", "P102.Speed", "P102.Flow"]
        );
        let speed = &tags[2];
        assert_eq!(
            speed.address.as_ref().map(ToString::to_string).as_deref(),
            Some("DB10.DBD12:REAL")
        );
        assert_eq!(
            speed.unit.as_deref(),
            Some("%"),
            "derived template overrides the attribute"
        );
        assert_eq!(speed.access, Access::ReadWrite);
        assert_eq!(
            tags[0].address.as_ref().map(ToString::to_string).as_deref(),
            Some("DB10.DBX10.0")
        );
        assert_eq!(r.path("P101"), "Ontvangst/Tank1/P101");
        assert_eq!(r.all_tags().map(|t| t.len()).unwrap_or(0), 9);
    }

    #[test]
    fn validation_errors() {
        let t = library();
        let mut i = plant();
        i[2].parameters.remove("base");
        i.push(
            Instance::new("Tank9", "Tank")
                .in_parent("P101")
                .on_device("PLC1")
                .param("db", 1),
        );
        i.push(Instance::new("M1", "Motor").param("db", 1).param("base", 0));
        let mut bad_override = Instance::new("P103", "Pomp")
            .on_device("PLC1")
            .param("db", 1)
            .param("base", 0);
        bad_override
            .overrides
            .insert("Nope".into(), AttributeOverride::default());
        i.push(bad_override);
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let errs = r.validate().err().unwrap_or_default();
        assert!(errs
            .iter()
            .any(|e| matches!(e, ModelError::MissingParameter { param, .. } if param == "base")));
        assert!(errs
            .iter()
            .any(|e| matches!(e, ModelError::Level { instance, .. } if instance == "Tank9")));
        assert!(errs
            .iter()
            .any(|e| matches!(e, ModelError::NoDevice { instance } if instance == "M1")));
        assert!(errs
            .iter()
            .any(|e| matches!(e, ModelError::UnknownOverride { .. })));
    }

    #[test]
    fn rejects_duplicates_cycles_and_bad_names() {
        let mut t = library();
        t.push(Template::new("Tank", L::Unit));
        assert!(matches!(
            Resolver::new(&t, &[]),
            Err(ModelError::Duplicate(..))
        ));
        let t = vec![
            Template::new("A", L::Unit).derive_from("B"),
            Template::new("B", L::Unit).derive_from("A"),
        ];
        let r = Resolver::new(&t, &[]).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            r.effective("A"),
            Err(ModelError::TemplateCycle(_))
        ));
        assert!(Resolver::new(&[Template::new("1x", L::Unit)], &[]).is_err());
    }

    #[test]
    fn io_type_must_fit() {
        let t = vec![Template::new("X", L::ControlModule)
            .attr(Attribute::new("V", DataType::Real).io("DB1.DBW0"))];
        let i = vec![Instance::new("X1", "X").on_device("PLC1")];
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            resolve_instance(&r, &i[0]),
            Err(ModelError::Io { .. })
        ));
    }

    #[test]
    fn scripts_are_inherited_and_checked() {
        let mut t = library();
        t[2] = t[2].clone().script(Script::new(
            "Watch",
            Trigger::Change {
                attribute: "Fault".into(),
            },
            "log('fault', me.Fault)",
        ));
        t[3] = t[3]
            .clone()
            .script(Script::new(
                "Ramp",
                Trigger::Interval { ms: 500 },
                "me.Speed = 1",
            ))
            .script(Script::new(
                "Watch",
                Trigger::Change {
                    attribute: "Flow".into(),
                },
                "pass",
            ));
        let i = vec![Instance::new("P1", "Pomp")
            .on_device("PLC1")
            .param("db", "1")
            .param("base", "0")];
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let s = r.scripts(&i[0]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(s.len(), 2);
        // Pomp's Watch replaces Motor's Watch.
        let watch = s.iter().find(|x| x.id == "P1.Watch");
        assert_eq!(watch.and_then(|w| w.on_change.as_deref()), Some("P1.Flow"));
        let ramp = s.iter().find(|x| x.id == "P1.Ramp");
        assert_eq!(ramp.and_then(|w| w.interval_ms), Some(500));
        // A new version of the object or any of its templates gives a first scan.
        let version = ramp.map(|w| w.version.as_str()).unwrap_or_default();
        assert!(version.starts_with("1.0.0 Pomp 1.0.0 "), "{version}");
        assert!(ramp.is_some_and(|w| !w.on_start));

        t[3].scripts[1].trigger = Trigger::Start;
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let s = r.scripts(&i[0]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(s.iter().filter(|x| x.on_start).count(), 1);

        t[3].scripts[1].trigger = Trigger::Change {
            attribute: "Nope".into(),
        };
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(r.validate(), Err(e) if matches!(&e[0], ModelError::Script { .. })));
        t[3].scripts[1].trigger = Trigger::Interval { ms: 10 };
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(r.validate().is_err());
    }

    #[test]
    fn batch_binding_resolves_and_validates() {
        use crate::object::{BatchBinding, TagRole};
        let unit = Template::new("BatchUnit", L::Unit)
            .param("db")
            .attr(
                Attribute::new("BatchId", DataType::String(20))
                    .io("DB{db}.DBB0")
                    .role(TagRole::Identity),
            )
            .attr(
                Attribute::new("Stap", DataType::Int)
                    .io("DB{db}.DBW22")
                    .role(TagRole::State),
            )
            .attr(Attribute::new("Hold", DataType::Bool).io("DB{db}.DBX24.0"));
        let mut unit = unit;
        unit.batch = Some(BatchBinding {
            batch_id: "BatchId".into(),
            step: "Stap".into(),
            work_id: None,
            product: None,
            recipe: None,
            recipe_version: None,
            held: Some("Hold".into()),
        });
        let derived = Template::new("Mixer", L::Unit).derive_from("BatchUnit");
        let t = vec![unit.clone(), derived];
        let i = vec![Instance::new("M1", "Mixer")
            .on_device("PLC1")
            .param("db", "5")];
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(r.validate().is_ok());
        let b = r.batch_tags(&i[0]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            b,
            Some(vec![
                ("batch_id", "M1.BatchId".to_string()),
                ("step", "M1.Stap".to_string()),
                ("held", "M1.Hold".to_string()),
            ])
        );
        let tags = r.all_tags().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            tags.iter()
                .find(|t| t.name == "M1.Stap")
                .and_then(|t| t.role),
            Some(TagRole::State)
        );

        // Unknown attribute and a non-BOOL `held` are rejected.
        let mut bad = unit.clone();
        if let Some(b) = bad.batch.as_mut() {
            b.step = "Nope".into();
        }
        let t2 = vec![bad];
        let i2 = vec![Instance::new("U1", "BatchUnit")
            .on_device("PLC1")
            .param("db", "5")];
        let r = Resolver::new(&t2, &i2).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(r.validate(), Err(e) if matches!(e[0], ModelError::Batch { .. })));
        let mut bad = unit;
        if let Some(b) = bad.batch.as_mut() {
            b.held = Some("Stap".into());
        }
        let t3 = vec![bad];
        let r = Resolver::new(&t3, &i2).unwrap_or_else(|e| panic!("{e}"));
        assert!(r.validate().is_err());
    }

    #[test]
    fn alarm_and_io_overrides() {
        use skipper_core::alarm::{AlarmDef, Condition};
        let t = library();
        let mut i = plant();
        let hi = AlarmDef {
            name: "HI".into(),
            condition: Condition::Above { limit: 42.0 },
            priority: 1,
            message: String::new(),
            message_i18n: Default::default(),
            deadband: 0.0,
        };
        if let Some(p) = i.iter_mut().find(|i| i.name == "P102") {
            p.overrides.insert(
                "Flow".into(),
                AttributeOverride {
                    alarms: Some(vec![hi.clone()]),
                    io: Some(String::new()),
                    ..Default::default()
                },
            );
        }
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let tags = r.all_tags().unwrap_or_else(|e| panic!("{e}"));
        let get = |n: &str| tags.iter().find(|t| t.name == n).cloned();
        let f2 = get("P102.Flow").unwrap_or_else(|| panic!("no P102.Flow"));
        assert_eq!(f2.alarms, vec![hi]);
        assert_eq!(f2.address, None, "empty io override disconnects the tag");
        let f1 = get("P101.Flow").unwrap_or_else(|| panic!("no P101.Flow"));
        assert!(f1.address.is_some());
    }

    #[test]
    fn publish_from_template_and_override() {
        let mut t = library();
        if let Some(tank) = t.iter_mut().find(|t| t.name == "Tank") {
            tank.attributes[0] = tank.attributes[0].clone().publish(Some(0.5));
        }
        let mut i = plant();
        if let Some(p) = i.iter_mut().find(|i| i.name == "P102") {
            p.overrides.insert(
                "Flow".into(),
                AttributeOverride {
                    publish: Some(true),
                    publish_deadband: Some(0.2),
                    ..Default::default()
                },
            );
        }
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        let tags = r.all_tags().unwrap_or_else(|e| panic!("{e}"));
        let get = |n: &str| tags.iter().find(|t| t.name == n).cloned();
        let level = get("Tank1.Level").unwrap_or_else(|| panic!("no Tank1.Level"));
        assert!(level.publish);
        assert_eq!(level.publish_deadband, Some(0.5));
        assert_eq!(level.log_deadband, None);
        let flow2 = get("P102.Flow").unwrap_or_else(|| panic!("no P102.Flow"));
        assert!(flow2.publish);
        assert_eq!(flow2.publish_deadband, Some(0.2));
        assert!(!get("P101.Flow").is_some_and(|t| t.publish));

        // A negative deadband is refused.
        if let Some(p) = i.iter_mut().find(|i| i.name == "P101") {
            p.overrides.insert(
                "Flow".into(),
                AttributeOverride {
                    publish_deadband: Some(-1.0),
                    ..Default::default()
                },
            );
        }
        let r = Resolver::new(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(r.all_tags().is_err());
    }
}
