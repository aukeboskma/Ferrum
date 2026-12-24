//! Turn a (deployed) model into driver configurations.

use crate::deploy::Model;
use crate::object::DeviceKind;
use crate::resolve::{ModelError, ResolvedScript, ResolvedTag, Resolver};
use crate::{AddressKind, Device, TagAddress};
use skipper_driver::{ScanGroup, TagDef};
use skipper_s7::LinkConfig;
use std::collections::{BTreeMap, HashMap};
use std::net::{SocketAddr, ToSocketAddrs};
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

/// How to reach a device: one variant per kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Mqtt(crate::mqtt::MqttSettings),
    Dali(skipper_dali::LinkConfig),
    Modbus(skipper_modbus::LinkConfig),
    Snmp(skipper_snmp::SnmpSettings),
    S7 { link: LinkConfig, max_gap: u32 },
    OpcUa(crate::opcua::OpcUaSettings),
    Fetch(crate::fetch::Source),
}

impl Link {
    fn of(dev: &Device) -> Result<Link, RuntimeError> {
        Ok(match &dev.kind {
            DeviceKind::Mqtt(s) => Link::Mqtt(s.clone()),
            DeviceKind::Dali(s) => Link::Dali(s.link()),
            DeviceKind::Modbus {
                address,
                unit,
                order,
                max_registers,
                max_gap,
                timeout_ms,
                pause_ms,
            } => {
                let mut link = skipper_modbus::LinkConfig::new(address);
                link.unit = *unit;
                link.order = *order;
                link.max_registers = *max_registers;
                link.max_gap = *max_gap;
                link.request_timeout = Duration::from_millis((*timeout_ms).max(50));
                link.pause = Duration::from_millis(*pause_ms);
                Link::Modbus(link)
            }
            DeviceKind::Snmp(s) => Link::Snmp(s.clone()),
            DeviceKind::S7 {
                address,
                rack,
                slot,
                pdu_size,
            } => {
                let sock = resolve(dev, address, 102)?;
                let mut link = LinkConfig::new(sock, *rack, *slot);
                if let Some(p) = pdu_size {
                    link.pdu_size = *p;
                }
                Link::s7(link)
            }
            DeviceKind::OpcUa(s) => Link::OpcUa(s.clone()),
            DeviceKind::Rest(s) => Link::Fetch(crate::fetch::Source::Rest(s.clone())),
            DeviceKind::Sql(s) => Link::Fetch(crate::fetch::Source::Sql(s.clone())),
        })
    }

    pub fn s7(link: LinkConfig) -> Link {
        Link::S7 { link, max_gap: 32 }
    }

    pub fn address_kind(&self) -> AddressKind {
        match self {
            Link::Mqtt(_) => AddressKind::Mqtt,
            Link::Dali(_) => AddressKind::Dali,
            Link::Modbus(_) => AddressKind::Modbus,
            Link::Snmp(_) => AddressKind::Snmp,
            Link::S7 { .. } => AddressKind::S7,
            Link::OpcUa(_) => AddressKind::OpcUa,
            Link::Fetch(s) => s.address_kind(),
        }
    }

    /// For people: where the device is.
    pub fn address(&self) -> String {
        match self {
            Link::Mqtt(s) => s.address.clone(),
            Link::Dali(link) => link.host(),
            Link::Modbus(link) => link.host(),
            Link::Snmp(s) => s.host(),
            Link::S7 { link, .. } => link.addr.to_string(),
            Link::OpcUa(s) => s.address.clone(),
            Link::Fetch(s) => s.address().to_string(),
        }
    }
}

/// What the driver of one device needs, whatever kind it is.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceConfig {
    pub name: String,
    pub link: Link,
    pub groups: Vec<ScanGroup<TagAddress>>,
}

fn resolve(dev: &Device, address: &str, port: u16) -> Result<SocketAddr, RuntimeError> {
    let host = if address.contains(':') {
        address.to_string()
    } else {
        format!("{address}:{port}")
    };
    host.to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .ok_or_else(|| RuntimeError::Address {
            device: dev.name.clone(),
            address: address.to_string(),
        })
}

/// Tags with an address that their device does not understand. Devices that do not exist
/// (yet) are not looked at.
pub fn check_devices<'a>(
    devices: &[Device],
    tags: impl IntoIterator<Item = &'a ResolvedTag>,
) -> Vec<ModelError> {
    let kinds: HashMap<&str, AddressKind> = devices
        .iter()
        .map(|d| (d.name.as_str(), d.kind.address_kind()))
        .collect();
    let mut out = Vec::new();
    for t in tags {
        let (Some(a), Some(d)) = (&t.address, &t.device) else {
            continue;
        };
        match kinds.get(d.as_str()) {
            Some(k) if *k != a.kind() => out.push(ModelError::Io {
                instance: t.instance.clone(),
                attribute: t.attribute.clone(),
                msg: format!(
                    "`{}` is an address for {}, but `{d}` is a device for {k}",
                    a.text(),
                    a.kind()
                ),
            }),
            _ => out.extend(crate::fetch::unknown_request(devices, t)),
        }
    }
    out
}

/// Driver configs for every enabled device, plus all resolved tags.
pub fn driver_configs(
    model: &Model,
) -> Result<(Vec<DeviceConfig>, Vec<ResolvedTag>), RuntimeError> {
    let r = Resolver::new(&model.templates, &model.instances)?;
    let tags = r.all_tags()?;
    let mut per_device: BTreeMap<&str, Vec<&ResolvedTag>> = BTreeMap::new();
    for t in tags.iter().filter(|t| t.address.is_some()) {
        if let Some(d) = &t.device {
            per_device.entry(d.as_str()).or_default().push(t);
        }
    }
    // The system monitoring wants the state of these, with or without tags; and a database
    // can have procedures only.
    let monitored = |d: &&Device| match &d.kind {
        DeviceKind::Snmp(_) => true,
        DeviceKind::Sql(s) => s.requests.iter().any(|r| r.run.is_some()),
        _ => false,
    };
    for d in model.devices.iter().filter(monitored) {
        per_device.entry(d.name.as_str()).or_default();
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
        if let Some(e) = check_devices(std::slice::from_ref(dev), dtags.iter().copied()).pop() {
            return Err(e.into());
        }
        let mut cfg = DeviceConfig {
            name: dev.name.clone(),
            link: Link::of(dev)?,
            groups: Vec::new(),
        };
        let mut groups: BTreeMap<String, Vec<TagDef<TagAddress>>> = BTreeMap::new();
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

    /// A Modbus device next to the PLC, and an address on the wrong one.
    #[test]
    fn every_device_gets_its_own_kind_of_address() {
        use crate::{Attribute, EquipmentLevel, Instance, Template};
        use skipper_core::DataType;
        let device: Device = serde_json::from_value(serde_json::json!({
            "name": "METER1", "kind": "modbus", "address": "192.0.2.20", "unit": 3, "order": "cdab"
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        let mut model = Model {
            templates: vec![Template::new("Meter", EquipmentLevel::ControlModule)
                .attr(Attribute::new("U", DataType::Real).io("HR{base+1}(INT*0.1)"))],
            instances: vec![Instance::new("EM100100", "Meter")
                .on_device("METER1")
                .param("base", "10")],
            devices: vec![device],
        };
        let (cfgs, _) = driver_configs(&model).unwrap_or_else(|e| panic!("{e}"));
        let Link::Modbus(link) = &cfgs[0].link else {
            panic!("{:?}", cfgs[0].link)
        };
        assert_eq!((link.host().as_str(), link.unit), ("192.0.2.20:502", 3));
        assert_eq!(link.order, skipper_modbus::WordOrder::Cdab);
        let address = &cfgs[0].groups[0].tags[0].address;
        assert_eq!(address.to_string(), "HR11(INT*0.1):REAL");

        model.templates[0].attributes[0].io = Some("DB1.DBD0".into());
        let e = driver_configs(&model).err().map(|e| e.to_string());
        assert!(e.is_some_and(|e| e.contains("METER1")));
        assert!(crate::deploy::plan(&Model::default(), &model).is_err());
    }

    /// A switch is read for its state, also without tags; a tag goes to the port it names.
    #[test]
    fn a_switch_needs_no_tags() {
        use crate::{Attribute, EquipmentLevel, Instance, Template};
        use skipper_core::DataType;
        let device: Device = serde_json::from_value(serde_json::json!({
            "name": "SW1", "kind": "snmp", "address": "192.0.2.40", "version": "2c", "ports": "1,3"
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        let mut model = Model {
            devices: vec![device],
            ..Default::default()
        };
        let (cfgs, tags) = driver_configs(&model).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((cfgs.len(), cfgs[0].groups.len(), tags.len()), (1, 0, 0));
        assert_eq!(cfgs[0].link.address(), "192.0.2.40:161");

        model.templates = vec![Template::new("Port", EquipmentLevel::ControlModule)
            .attr(Attribute::new("Up", DataType::Bool).io("snmp:ifOperStatus.{port}"))
            .attr(Attribute::new("In", DataType::Real).io("snmp:ifHCInOctets.{port}(rate*8)"))];
        model.instances = vec![Instance::new("NP100100", "Port")
            .on_device("SW1")
            .param("port", "3")];
        let (cfgs, _) = driver_configs(&model).unwrap_or_else(|e| panic!("{e}"));
        let found: Vec<String> = cfgs[0].groups[0]
            .tags
            .iter()
            .map(|t| t.address.to_string())
            .collect();
        assert_eq!(
            found,
            [
                "snmp:ifHCInOctets.3(rate*8):REAL",
                "snmp:ifOperStatus.3:BOOL"
            ]
        );
        model.devices[0].enabled = false;
        let (cfgs, _) = driver_configs(&model).unwrap_or_else(|e| panic!("{e}"));
        assert!(cfgs.is_empty());
    }
}
