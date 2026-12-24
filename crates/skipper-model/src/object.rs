//! Templates, attributes and instances.

use crate::hierarchy::EquipmentLevel;
use semver::Version;
use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use std::collections::BTreeMap;

/// Access mode of an attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    #[default]
    Read,
    ReadWrite,
    /// Writable in a simulation environment only; everywhere else the runtime refuses it.
    /// For commands that have not been released for the real PLC. Releasing them is a
    /// separate, versioned step: change the attribute to [`Access::ReadWrite`].
    Simulation,
}

/// One attribute of a template, e.g. `PV`, `Running`, `SP`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attribute {
    pub name: String,
    pub data_type: DataType,
    #[serde(default)]
    pub description: String,
    /// `description` in other languages, keyed by language tag.
    #[serde(
        default,
        skip_serializing_if = "skipper_core::i18n::Translations::is_empty"
    )]
    pub description_i18n: skipper_core::i18n::Translations,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub access: Access,
    /// Right, confirmation and allowed values when operators write it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operate: Option<crate::operate::Operate>,
    /// Store changes in the historian.
    #[serde(default)]
    pub historize: bool,
    /// What kind of signal this is, for reporting and the data warehouse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TagRole>,
    /// Historian deadband in engineering units: a numeric change smaller than this is
    /// not stored (the runtime's maximum interval still stores it eventually).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_deadband: Option<f64>,
    /// Publish changes (and the attribute's alarms) via MQTT, for cameras, dashboards
    /// and other systems that read the plant's unified namespace.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub publish: bool,
    /// MQTT deadband in engineering units: a numeric change smaller than this is not
    /// published. Independent of the historian deadband.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish_deadband: Option<f64>,
    /// A setting (delay, limit, recipe value) rather than a process value: the runtime
    /// backs it up every day and records when it differs from the previous backup.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parameter: bool,
    /// PLC address pattern, e.g. `DB{db}.DBD{base+4}`. Placeholders are
    /// instance parameters; `{name+N}` adds N. The data type is appended
    /// automatically. `@TAG` links to the central I/O list instead (see [`crate::io`]).
    /// `None` for attributes not connected to the PLC.
    #[serde(default)]
    pub io: Option<String>,
    /// Calculated from other tags instead of read from a PLC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calc: Option<crate::calc::Calc>,
    /// Kept by Skipper itself instead of read from a PLC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal: Option<crate::internal::Internal>,
    /// Scan group (e.g. `fast`, `slow`) when connected.
    #[serde(default)]
    pub scan_group: Option<String>,
    #[serde(default)]
    pub alarms: Vec<skipper_core::alarm::AlarmDef>,
}

impl Attribute {
    pub fn new(name: impl Into<String>, data_type: DataType) -> Self {
        Self {
            name: name.into(),
            data_type,
            description: String::new(),
            description_i18n: Default::default(),
            unit: None,
            access: Access::Read,
            operate: None,
            historize: false,
            log_deadband: None,
            publish: false,
            publish_deadband: None,
            role: None,
            parameter: false,
            io: None,
            calc: None,
            internal: None,
            scan_group: None,
            alarms: Vec::new(),
        }
    }

    pub fn io(mut self, pattern: impl Into<String>) -> Self {
        self.io = Some(pattern.into());
        self
    }

    pub fn historize(mut self) -> Self {
        self.historize = true;
        self
    }

    /// Publish via MQTT, optionally with a deadband (see [`Attribute::publish_deadband`]).
    pub fn publish(mut self, deadband: Option<f64>) -> Self {
        self.publish = true;
        self.publish_deadband = deadband;
        self
    }

    /// Mark as a parameter (see [`Attribute::parameter`]).
    pub fn parameter(mut self) -> Self {
        self.parameter = true;
        self
    }

    pub fn role(mut self, r: TagRole) -> Self {
        self.role = Some(r);
        self
    }

    /// Historize with a deadband (see [`Attribute::log_deadband`]).
    pub fn deadband(mut self, d: f64) -> Self {
        self.historize = true;
        self.log_deadband = Some(d);
        self
    }

    pub fn writable(mut self) -> Self {
        self.access = Access::ReadWrite;
        self
    }

    /// A command that works in a simulation environment only (see [`Access::Simulation`]).
    pub fn simulated_command(mut self, o: crate::operate::Operate) -> Self {
        self.access = Access::Simulation;
        self.operate = Some(o);
        self
    }

    pub fn unit(mut self, u: impl Into<String>) -> Self {
        self.unit = Some(u.into());
        self
    }

    pub fn alarm(mut self, a: skipper_core::alarm::AlarmDef) -> Self {
        self.alarms.push(a);
        self
    }

    pub fn scan_group(mut self, g: impl Into<String>) -> Self {
        self.scan_group = Some(g.into());
        self
    }
}

/// A kind of equipment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    /// Unique name, e.g. `Pomp`. By convention templates start with `$` in AVEVA;
    /// Skipper does not require that.
    pub name: String,
    #[serde(default = "initial_version")]
    pub version: Version,
    #[serde(default)]
    pub description: String,
    /// `description` in other languages, keyed by language tag.
    #[serde(
        default,
        skip_serializing_if = "skipper_core::i18n::Translations::is_empty"
    )]
    pub description_i18n: skipper_core::i18n::Translations,
    /// ISA-88/95 level of instances of this template.
    pub level: EquipmentLevel,
    /// Template this one derives from; its attributes are inherited.
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub attributes: Vec<Attribute>,
    /// Parameters every instance must supply (e.g. `db`, `base`).
    #[serde(default)]
    pub parameters: Vec<String>,
    /// Python scripts every instance runs (inherited; same name replaces).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<Script>,
    /// For unit templates: which attributes carry the batch context (ISA-88).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<BatchBinding>,
}

/// Kind of signal of an attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagRole {
    /// Continuous measurement (temperature, pressure, level).
    Analog,
    /// Flow rate.
    Flow,
    /// Totaliser / counter that only increases (resets aside).
    Counter,
    /// On/off signal (valve open, pump running).
    Digital,
    /// Enumerated state or step number.
    State,
    /// Identification such as a batch id, work id or product code.
    Identity,
}

/// Attributes of a unit that tell which batch it is running (names of attributes of the
/// same template, inherited ones included). `batch_id` and `step` are required.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchBinding {
    pub batch_id: String,
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_version: Option<String>,
    /// BOOL attribute that is true while the unit is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
}

impl BatchBinding {
    /// (field, attribute) pairs that are set.
    pub fn fields(&self) -> Vec<(&'static str, &str)> {
        let mut v = vec![
            ("batch_id", self.batch_id.as_str()),
            ("step", self.step.as_str()),
        ];
        for (k, a) in [
            ("work_id", &self.work_id),
            ("product", &self.product),
            ("recipe", &self.recipe),
            ("recipe_version", &self.recipe_version),
            ("held", &self.held),
        ] {
            if let Some(a) = a {
                v.push((k, a.as_str()));
            }
        }
        v
    }
}

/// A Python script on a template, run per instance by the runtime's script host.
///
/// In the code, `me.Attr` reads and `me.Attr = v` writes an attribute of the own
/// instance; `tag("X.Y")` and `write("X.Y", v)` reach any tag; `state` is a dict
/// that survives between runs; `log(...)` writes to the runtime log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub name: String,
    pub trigger: Trigger,
    pub code: String,
    /// A run taking longer than this stops the script host, which is then restarted.
    #[serde(default = "default_script_timeout")]
    pub timeout_ms: u64,
}

fn default_script_timeout() -> u64 {
    1000
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Trigger {
    /// Every `ms` milliseconds (minimum 100).
    Interval { ms: u64 },
    /// When a value changes: of an attribute of the own instance (`PV`), or of another one
    /// (`TA100100.Level`, `{tank}.Level`).
    Change { attribute: String },
    /// At these times (`06:00`), on these days (1 = Monday to 7 = Sunday; none: every day).
    Time {
        at: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        days: Vec<u8>,
    },
    /// In the first scan only: after a start of the server or a deployment of the object.
    Start,
    /// Never: these are functions for other scripts, see [`crate::script`].
    Shared,
}

impl Script {
    pub fn new(name: impl Into<String>, trigger: Trigger, code: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            trigger,
            code: code.into(),
            timeout_ms: default_script_timeout(),
        }
    }
}

impl Template {
    pub fn new(name: impl Into<String>, level: EquipmentLevel) -> Self {
        Self {
            name: name.into(),
            version: Version::new(1, 0, 0),
            description: String::new(),
            description_i18n: Default::default(),
            level,
            parent: None,
            attributes: Vec::new(),
            parameters: Vec::new(),
            scripts: Vec::new(),
            batch: None,
        }
    }

    pub fn script(mut self, s: Script) -> Self {
        self.scripts.push(s);
        self
    }

    pub fn attr(mut self, a: Attribute) -> Self {
        self.attributes.push(a);
        self
    }

    pub fn param(mut self, p: impl Into<String>) -> Self {
        self.parameters.push(p.into());
        self
    }

    pub fn derive_from(mut self, parent: impl Into<String>) -> Self {
        self.parent = Some(parent.into());
        self
    }
}

/// Per-instance change to one attribute.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AttributeOverride {
    #[serde(default)]
    pub io: Option<String>,
    /// Another formula for this one instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calc: Option<crate::calc::Calc>,
    /// Internal for this one instance, or with another initial value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal: Option<crate::internal::Internal>,
    #[serde(default)]
    pub historize: Option<bool>,
    /// Per-instance historian deadband; `0` turns the template's deadband off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_deadband: Option<f64>,
    /// Per-instance MQTT publishing (`None` = as on the template).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<bool>,
    /// Per-instance MQTT deadband; `0` turns the template's deadband off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish_deadband: Option<f64>,
    #[serde(default)]
    pub description: Option<String>,
    /// Per-instance translations of the description; merged over the template's.
    #[serde(
        default,
        skip_serializing_if = "skipper_core::i18n::Translations::is_empty"
    )]
    pub description_i18n: skipper_core::i18n::Translations,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub scan_group: Option<String>,
    /// Per-instance alarms that replace the template's alarms on this attribute
    /// (e.g. other limits for this one tank). `None` = the template's alarms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarms: Option<Vec<skipper_core::alarm::AlarmDef>>,
}

fn initial_version() -> Version {
    Version::new(1, 0, 0)
}

/// One piece of equipment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    /// Unique name, used as tag prefix: `P101` gives tags `P101.Running`, ...
    pub name: String,
    #[serde(default = "initial_version")]
    pub version: Version,
    pub template: String,
    #[serde(default)]
    pub description: String,
    /// `description` in other languages, keyed by language tag.
    #[serde(
        default,
        skip_serializing_if = "skipper_core::i18n::Translations::is_empty"
    )]
    pub description_i18n: skipper_core::i18n::Translations,
    /// Containing object in the equipment hierarchy (`None` for the top).
    #[serde(default)]
    pub parent: Option<String>,
    /// PLC this instance's I/O lives in.
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
    #[serde(default)]
    pub overrides: BTreeMap<String, AttributeOverride>,
    /// PLC and address behind each attribute linked to the I/O list. Filled in on every
    /// save (see [`crate::io::link`]); what a client sends here is ignored.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub io_links: BTreeMap<String, crate::io::IoLink>,
}

impl Instance {
    pub fn new(name: impl Into<String>, template: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: Version::new(1, 0, 0),
            template: template.into(),
            description: String::new(),
            description_i18n: Default::default(),
            parent: None,
            device: None,
            parameters: BTreeMap::new(),
            overrides: BTreeMap::new(),
            io_links: BTreeMap::new(),
        }
    }

    pub fn in_parent(mut self, p: impl Into<String>) -> Self {
        self.parent = Some(p.into());
        self
    }

    pub fn on_device(mut self, d: impl Into<String>) -> Self {
        self.device = Some(d.into());
        self
    }

    pub fn param(mut self, k: impl Into<String>, v: impl ToString) -> Self {
        self.parameters.insert(k.into(), v.to_string());
        self
    }
}

/// Kind of device an instance's I/O lives in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeviceKind {
    /// Sensors, cameras and other devices that publish to an MQTT broker.
    Mqtt(crate::mqtt::MqttSettings),
    /// Lamps on DALI, behind a router.
    Dali(crate::dali::DaliSettings),
    /// Meters, drives and other devices over Modbus TCP.
    Modbus {
        /// IP address or host name, optionally with `:port`.
        address: String,
        /// Unit (slave) for addresses that do not name one.
        #[serde(default = "default_unit")]
        unit: u8,
        #[serde(default)]
        order: skipper_modbus::WordOrder,
        /// Most registers in one read.
        #[serde(default = "default_registers")]
        max_registers: u16,
        /// Registers that nobody asked for but may be read along.
        #[serde(default)]
        max_gap: u16,
        #[serde(default = "default_timeout")]
        timeout_ms: u64,
        /// Rest between two requests.
        #[serde(default)]
        pause_ms: u64,
    },
    /// Switches, UPSes and other devices over SNMP; also read when no tag uses them.
    Snmp(skipper_snmp::SnmpSettings),
    /// Siemens S7 over ISO-on-TCP.
    S7 {
        address: String,
        #[serde(default)]
        rack: u8,
        #[serde(default = "default_slot")]
        slot: u8,
        #[serde(default)]
        pdu_size: Option<u16>,
    },
    #[serde(rename = "opcua")]
    OpcUa(crate::opcua::OpcUaSettings),
    /// A web service of other software.
    Rest(crate::fetch::RestSettings),
    /// A database of other software.
    Sql(crate::fetch::SqlSettings),
}

impl DeviceKind {
    /// What the addresses in this kind of device look like.
    pub fn address_kind(&self) -> crate::AddressKind {
        match self {
            DeviceKind::Mqtt(_) => crate::AddressKind::Mqtt,
            DeviceKind::Dali(_) => crate::AddressKind::Dali,
            DeviceKind::Modbus { .. } => crate::AddressKind::Modbus,
            DeviceKind::Snmp(_) => crate::AddressKind::Snmp,
            DeviceKind::S7 { .. } => crate::AddressKind::S7,
            DeviceKind::OpcUa(_) => crate::AddressKind::OpcUa,
            DeviceKind::Rest(_) => crate::AddressKind::Rest,
            DeviceKind::Sql(_) => crate::AddressKind::Sql,
        }
    }
}

fn default_unit() -> u8 {
    1
}

fn default_registers() -> u16 {
    skipper_modbus::address::MAX_READ
}

fn default_timeout() -> u64 {
    1000
}

fn default_slot() -> u8 {
    2
}

/// A PLC (or other I/O source) and its scan groups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    #[serde(flatten)]
    pub kind: DeviceKind,
    /// Scan group name -> interval in ms. Tags with an unknown group use `default`.
    #[serde(default = "default_groups")]
    pub scan_groups: BTreeMap<String, u64>,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn default_groups() -> BTreeMap<String, u64> {
    [("default".to_string(), 1000)].into()
}

fn enabled() -> bool {
    true
}
