//! Settings and addresses of a device whose values arrive as MQTT messages: a broker that
//! sensors, cameras and gateways publish to.

use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use std::fmt;

/// How every MQTT address starts, so that no other kind of address looks like it.
const START: &str = "mqtt:";

/// A connection to a broker. One device stands for one connection, whatever the number of
/// sensors behind it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MqttSettings {
    /// Broker: IP address or host name, optionally with `:port`.
    pub address: String,
    #[serde(default = "yes")]
    pub tls: bool,
    /// Certificate(s) in PEM that sign the certificate of the broker. Empty: the ones the
    /// operating system trusts.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ca: String,
    /// Empty: log in without a user name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    /// The runtime stores it encrypted, for this address and user only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    /// Seconds without a message after which a value is bad; 0 = never.
    #[serde(default)]
    pub silence_s: u32,
}

fn yes() -> bool {
    true
}

/// `mqtt:hall1/sensor3#temperature`: a topic and, for a message in JSON, the field in it.
/// Upper and lower case matter, and colons and spaces may be part of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MqttAddress {
    pub topic: String,
    /// Path with dots: `sensors.0.temperature`. `None` = the whole message is the value.
    pub field: Option<String>,
    pub data_type: DataType,
}

pub(crate) fn is_address(text: &str) -> bool {
    text.get(..START.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(START))
}

/// `mqtt:` in small letters, the rest as it is.
pub(crate) fn tidy(text: &str) -> String {
    match text.get(START.len()..) {
        Some(rest) if is_address(text) => format!("{START}{}", rest.trim()),
        _ => text.to_string(),
    }
}

impl MqttAddress {
    pub fn new(text: &str, data_type: Option<DataType>) -> Result<MqttAddress, String> {
        let data_type = data_type.ok_or_else(|| format!("`{text}`: the data type is missing"))?;
        let text = tidy(text);
        let rest = text.strip_prefix(START).unwrap_or_default();
        // `#` is a wildcard in MQTT, so it is never part of the topic of a message.
        let (topic, field) = match rest.split_once('#') {
            Some((t, f)) => (t.trim(), Some(f.trim())),
            None => (rest, None),
        };
        if topic.is_empty() || field == Some("") {
            return Err(format!(
                "`{text}` is not an MQTT address, such as mqtt:hall1/sensor3 or mqtt:hall1/sensor3#temperature"
            ));
        }
        if topic.contains('+') || field.is_some_and(|f| f.starts_with('/')) {
            return Err(format!(
                "`{text}`: a tag needs one topic, without the wildcards + and #"
            ));
        }
        Ok(MqttAddress {
            topic: topic.to_string(),
            field: field.map(str::to_string),
            data_type,
        })
    }

    pub fn text(&self) -> String {
        match &self.field {
            Some(f) => format!("{START}{}#{f}", self.topic),
            None => format!("{START}{}", self.topic),
        }
    }
}

impl fmt::Display for MqttAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.text(), self.data_type)
    }
}

impl Serialize for MqttAddress {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::Model;
    use crate::runtime::{driver_configs, Link};
    use crate::{
        AddressKind, Attribute, Device, DeviceKind, EquipmentLevel, Instance, TagAddress, Template,
    };

    #[test]
    fn addresses_keep_their_spelling() {
        for (text, clean) in [
            ("mqtt:hall1/Sensor 3", "mqtt:hall1/Sensor 3"),
            ("MQTT: hall1/s3#Temp.0.v", "mqtt:hall1/s3#Temp.0.v"),
            ("mqtt:a:b/c#x:INT:REAL", "mqtt:a:b/c#x:INT"),
        ] {
            assert_eq!(AddressKind::of(text), AddressKind::Mqtt, "{text}");
            let a = TagAddress::parse(text, Some(DataType::Real));
            let a = a.unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(a.text(), clean);
            assert_eq!(a.to_string(), format!("{clean}:REAL"));
            // What is shown can be read back.
            assert_eq!(TagAddress::parse(&a.to_string(), None), Ok(a));
        }
        for text in ["mqtt:", "mqtt:#x", "mqtt:a#", "mqtt:a/+/b", "mqtt:a/#/b"] {
            let a = TagAddress::parse(text, Some(DataType::Int));
            assert!(a.is_err(), "{text}: {a:?}");
        }
        assert!(TagAddress::parse("mqtt:a", None).is_err(), "no type");
        // The I/O list, where a type may be written behind the address.
        assert_eq!(AddressKind::Mqtt.tidy("mqtt:A/b#c:REAL"), "mqtt:A/b#c");
        assert_eq!(AddressKind::of("DB10.DBD4"), AddressKind::S7);
    }

    #[test]
    fn a_template_for_a_kind_of_sensor() {
        let device: Device = serde_json::from_str(
            r#"{"name":"BROKER1","kind":"mqtt","address":"192.0.2.30","user":"a","silence_s":60}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let DeviceKind::Mqtt(s) = &device.kind else {
            panic!("{device:?}")
        };
        assert!(s.tls, "encrypted unless switched off");
        let model = Model {
            templates: vec![Template::new("Sensor", EquipmentLevel::ControlModule)
                .attr(Attribute::new("PV", DataType::Real).io("mqtt:{hall}/{name}#temp"))],
            instances: vec![Instance::new("TT100100", "Sensor")
                .on_device("BROKER1")
                .param("hall", "hall1")],
            devices: vec![device],
        };
        let (cfgs, _) = driver_configs(&model).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(&cfgs[0].link, Link::Mqtt(s) if s.silence_s == 60));
        let address = &cfgs[0].groups[0].tags[0].address;
        assert_eq!(address.to_string(), "mqtt:hall1/TT100100#temp:REAL");
    }
}
