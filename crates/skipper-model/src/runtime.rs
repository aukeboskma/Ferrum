//! Turn a (deployed) model into driver configurations.

use crate::deploy::Model;
use crate::object::DeviceKind;
use crate::resolve::{ModelError, ResolvedScript, ResolvedTag, Resolver};
use skipper_s7::{DriverConfig, LinkConfig, ScanGroup, TagDef};
use std::collections::BTreeMap;
use std::net::ToSocketAddrs;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error(transparent)]
    Model(#[from] ModelError),
    #[error("device `{0}` is used by tags but not defined")]
    UnknownDevice(String),
    #[error("device `{device}`: cannot resolve `{address}`")]
    Address { device: String, address: String },
}

/// Scan group for parameters. A PLC without its own interval for it reads it every
/// minute: there can be tens of thousands, and they rarely change.
pub const PARAMETER_GROUP: &str = "parameters";
const PARAMETER_INTERVAL_MS: u64 = 60_000;

/// All scripts the runtime's script host must run for this model.
pub fn scripts(model: &Model) -> Result<Vec<ResolvedScript>, ModelError> {
    Resolver::new(&model.templates, &model.instances)?.all_scripts()
}

/// A unit with a batch binding: instance name and (field, tag) pairs.
pub type BatchUnit = (String, Vec<(&'static str, String)>);

/// Units with a batch binding, e.g. for feeding a batch tracker.
pub fn batch_units(model: &Model) -> Result<Vec<BatchUnit>, ModelError> {
    let r = Resolver::new(&model.templates, &model.instances)?;
    let mut out = Vec::new();
    for i in &model.instances {
        if let Some(b) = r.batch_tags(i)? {
            out.push((i.name.clone(), b));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Driver configs for every enabled device, plus all resolved tags.
pub fn driver_configs(
    model: &Model,
) -> Result<(Vec<DriverConfig>, Vec<ResolvedTag>), RuntimeError> {
    let r = Resolver::new(&model.templates, &model.instances)?;
    let tags = r.all_tags()?;
    let mut per_device: BTreeMap<&str, Vec<&ResolvedTag>> = BTreeMap::new();
    for t in tags.iter().filter(|t| t.address.is_some()) {
        if let Some(d) = &t.device {
            per_device.entry(d.as_str()).or_default().push(t);
        }
    }
    let mut out = Vec::new();
    for (dev_name, dtags) in per_device {
        let dev = model
            .devices
            .iter()
            .find(|d| d.name == dev_name)
            .ok_or_else(|| RuntimeError::UnknownDevice(dev_name.to_string()))?;
        if !dev.enabled {
            continue;
        }
        let DeviceKind::S7 {
            address,
            rack,
            slot,
            pdu_size,
        } = &dev.kind;
        let host = if address.contains(':') {
            address.clone()
        } else {
            format!("{address}:102")
        };
        let sock = host
            .to_socket_addrs()
            .ok()
            .and_then(|mut a| a.next())
            .ok_or_else(|| RuntimeError::Address {
                device: dev.name.clone(),
                address: address.clone(),
            })?;
        let mut link = LinkConfig::new(sock, *rack, *slot);
        if let Some(p) = pdu_size {
            link.pdu_size = *p;
        }
        let mut cfg = DriverConfig::new(dev.name.clone(), link);
        let mut groups: BTreeMap<String, Vec<TagDef>> = BTreeMap::new();
        for t in dtags {
            let known =
                t.scan_group == PARAMETER_GROUP || dev.scan_groups.contains_key(&t.scan_group);
            let g = if known {
                t.scan_group.clone()
            } else {
                "default".to_string()
            };
            if let Some(a) = &t.address {
                groups
                    .entry(g)
                    .or_default()
                    .push(TagDef::new(t.name.clone(), a.clone()));
            }
        }
        for (name, tags) in groups {
            let fallback = if name == PARAMETER_GROUP {
                PARAMETER_INTERVAL_MS
            } else {
                1000
            };
            let ms = dev
                .scan_groups
                .get(&name)
                .copied()
                .unwrap_or(fallback)
                .max(10);
            cfg.groups.push(ScanGroup {
                name,
                interval: Duration::from_millis(ms),
                tags,
            });
        }
        out.push(cfg);
    }
    Ok((out, tags))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::Device;
    use crate::resolve::tests::{library, plant};

    #[test]
    fn builds_driver_configs() {
        let dev = Device {
            name: "PLC1".into(),
            kind: DeviceKind::S7 {
                address: "127.0.0.1".into(),
                rack: 0,
                slot: 2,
                pdu_size: None,
            },
            scan_groups: [("default".to_string(), 500)].into(),
            enabled: true,
        };
        let model = Model {
            templates: library(),
            instances: plant(),
            devices: vec![dev],
        };
        let (cfgs, tags) = driver_configs(&model).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(cfgs.len(), 1);
        assert_eq!(cfgs[0].groups[0].tags.len(), 9);
        assert_eq!(cfgs[0].groups[0].interval, Duration::from_millis(500));
        assert_eq!(tags.len(), 9);

        // Parameters never fall back to the fast default group.
        let mut slow = model.clone();
        for a in slow.templates.iter_mut().flat_map(|t| &mut t.attributes) {
            a.scan_group = Some(PARAMETER_GROUP.into());
        }
        let (cfgs, _) = driver_configs(&slow).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(cfgs[0].groups.len(), 1);
        assert_eq!(cfgs[0].groups[0].interval, Duration::from_secs(60));

        let model = Model {
            templates: library(),
            instances: plant(),
            devices: vec![],
        };
        assert!(matches!(
            driver_configs(&model),
            Err(RuntimeError::UnknownDevice(_))
        ));
    }
}
