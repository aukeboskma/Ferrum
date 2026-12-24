//! Where a tag lives in its device, for every kind of device.
//!
//! The text itself shows which kind of address it is, so templates and the I/O list need no
//! extra field for it. What no other kind recognises is a STEP 7 address. That the kind
//! fits the device is checked by [`crate::runtime::check_devices`].

use crate::fetch::{self, FetchAddress};
use crate::opcua::OpcUaAddress;
use serde::Serialize;
use skipper_core::DataType;
use skipper_dali::DaliAddress;
use skipper_modbus::ModbusAddress;
use skipper_s7::S7Address;
use skipper_snmp::SnmpAddress;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressKind {
    Mqtt,
    Dali,
    Modbus,
    Snmp,
    S7,
    OpcUa,
    Rest,
    Sql,
}

type Recognise = fn(&str) -> bool;

/// How to recognise the text of each kind.
const KINDS: &[(AddressKind, Recognise)] = &[
    (AddressKind::Mqtt, crate::mqtt::is_address),
    (AddressKind::Dali, skipper_dali::address::recognise),
    (AddressKind::Modbus, skipper_modbus::address::recognise),
    (AddressKind::Snmp, skipper_snmp::address::recognise),
    // The rest is S7, see `AddressKind::of`.
    (AddressKind::S7, |_| false),
    (AddressKind::OpcUa, crate::opcua::is_address),
    (AddressKind::Rest, fetch::is_rest),
    (AddressKind::Sql, fetch::is_sql),
];

impl AddressKind {
    pub fn of(text: &str) -> AddressKind {
        let text = text.trim();
        KINDS
            .iter()
            .find(|(_, is)| is(text))
            .map_or(AddressKind::S7, |(k, _)| *k)
    }

    /// Text without its data type, and that type as written.
    fn split(self, text: &str) -> (&str, Option<&str>) {
        let parts = match self {
            AddressKind::Mqtt => split_last_type(text),
            AddressKind::Dali => split_last_type(text),
            AddressKind::Modbus => text.split_once(':'),
            AddressKind::Snmp => return skipper_snmp::address::split(text),
            AddressKind::S7 => text.split_once(':'),
            AddressKind::OpcUa => split_last_type(text),
            AddressKind::Rest | AddressKind::Sql => split_last_type(text),
        };
        match parts {
            Some((a, t)) => (a.trim(), Some(t)),
            None => (text.trim(), None),
        }
    }

    /// As an engineer would write it, without the data type.
    pub fn tidy(self, text: &str) -> String {
        let base = self.split(text).0;
        match self {
            AddressKind::Mqtt => crate::mqtt::tidy(base),
            AddressKind::Dali => skipper_dali::address::tidy(base),
            AddressKind::Modbus => base.to_ascii_uppercase().replace(char::is_whitespace, ""),
            AddressKind::Snmp => skipper_snmp::address::tidy(base),
            AddressKind::S7 => base.to_ascii_uppercase().replace(char::is_whitespace, ""),
            AddressKind::OpcUa => base.to_string(),
            AddressKind::Rest | AddressKind::Sql => base.to_string(),
        }
    }
}

impl fmt::Display for AddressKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AddressKind::Mqtt => "MQTT",
            AddressKind::Dali => "DALI",
            AddressKind::Modbus => "Modbus",
            AddressKind::Snmp => "SNMP",
            AddressKind::S7 => "S7",
            AddressKind::OpcUa => "OPC UA",
            AddressKind::Rest => "REST",
            AddressKind::Sql => "SQL",
        })
    }
}

/// Split off the last `:TYPE`, for addresses that may contain a colon themselves.
#[allow(dead_code)] // for kinds whose addresses may contain a colon
fn split_last_type(text: &str) -> Option<(&str, &str)> {
    text.rsplit_once(':')
        .filter(|(_, t)| t.parse::<DataType>().is_ok())
}

/// An address with its data type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(untagged)]
pub enum TagAddress {
    Mqtt(crate::mqtt::MqttAddress),
    Dali(DaliAddress),
    Modbus(ModbusAddress),
    Snmp(SnmpAddress),
    S7(S7Address),
    OpcUa(OpcUaAddress),
    Fetch(FetchAddress),
}

impl TagAddress {
    /// `data_type` wins over a type in the text. Without either, the kind decides.
    pub fn parse(text: &str, data_type: Option<DataType>) -> Result<TagAddress, String> {
        let kind = AddressKind::of(text);
        let (base, written) = kind.split(text);
        let ty = match (data_type, written) {
            (Some(t), _) => Some(t),
            (None, Some(w)) => Some(
                w.parse::<DataType>()
                    .map_err(|_| format!("unknown data type in `{text}`"))?,
            ),
            (None, None) => None,
        };
        match kind {
            AddressKind::Mqtt => crate::mqtt::MqttAddress::new(base, ty).map(TagAddress::Mqtt),
            AddressKind::Dali => DaliAddress::new(base, ty).map(TagAddress::Dali),
            AddressKind::Modbus => match ty {
                Some(t) => format!("{base}:{t}").parse(),
                None => base.parse(),
            }
            .map(TagAddress::Modbus)
            .map_err(|e: skipper_modbus::AddressError| e.to_string()),
            AddressKind::Snmp => SnmpAddress::new(base, ty)
                .map(TagAddress::Snmp)
                .map_err(|e| e.to_string()),
            AddressKind::S7 => match ty {
                Some(t) => format!("{base}:{t}").parse(),
                None => base.parse(),
            }
            .map(TagAddress::S7)
            .map_err(|e: skipper_s7::AddressError| e.to_string()),
            AddressKind::OpcUa => OpcUaAddress::new(base, ty).map(TagAddress::OpcUa),
            AddressKind::Rest | AddressKind::Sql => {
                FetchAddress::new(base, ty).map(TagAddress::Fetch)
            }
        }
    }

    pub fn kind(&self) -> AddressKind {
        match self {
            TagAddress::Mqtt(_) => AddressKind::Mqtt,
            TagAddress::Dali(_) => AddressKind::Dali,
            TagAddress::Modbus(_) => AddressKind::Modbus,
            TagAddress::Snmp(_) => AddressKind::Snmp,
            TagAddress::S7(_) => AddressKind::S7,
            TagAddress::OpcUa(_) => AddressKind::OpcUa,
            TagAddress::Fetch(a) => a.kind(),
        }
    }

    pub fn data_type(&self) -> DataType {
        match self {
            TagAddress::Mqtt(a) => a.data_type,
            TagAddress::Dali(a) => a.data_type,
            TagAddress::Modbus(a) => a.data_type,
            TagAddress::Snmp(a) => a.data_type,
            TagAddress::S7(a) => a.data_type,
            TagAddress::OpcUa(a) => a.data_type,
            TagAddress::Fetch(a) => a.data_type,
        }
    }

    /// The same place read as another type.
    pub fn with_data_type(self, data_type: DataType) -> TagAddress {
        match self {
            TagAddress::Mqtt(a) => TagAddress::Mqtt(crate::mqtt::MqttAddress { data_type, ..a }),
            TagAddress::Dali(a) => TagAddress::Dali(a.with_data_type(data_type)),
            TagAddress::Modbus(a) => TagAddress::Modbus(a.with_data_type(data_type)),
            TagAddress::Snmp(a) => TagAddress::Snmp(a.with_data_type(data_type)),
            TagAddress::S7(a) => TagAddress::S7(S7Address { data_type, ..a }),
            TagAddress::OpcUa(a) => TagAddress::OpcUa(OpcUaAddress { data_type, ..a }),
            TagAddress::Fetch(a) => TagAddress::Fetch(FetchAddress { data_type, ..a }),
        }
    }

    /// Without the data type and always in the same spelling, to compare addresses.
    pub fn text(&self) -> String {
        match self {
            TagAddress::Mqtt(a) => a.text(),
            TagAddress::Dali(a) => a.text(),
            TagAddress::Modbus(a) => a.text(),
            TagAddress::Snmp(a) => a.text(),
            TagAddress::S7(a) => {
                let s = a.to_string();
                s.split(':').next().unwrap_or_default().to_string()
            }
            TagAddress::OpcUa(a) => a.node.clone(),
            TagAddress::Fetch(a) => a.text(),
        }
    }

    pub fn dali(&self) -> Option<&DaliAddress> {
        match self {
            TagAddress::Dali(a) => Some(a),
            _ => None,
        }
    }

    pub fn modbus(&self) -> Option<&ModbusAddress> {
        match self {
            TagAddress::Modbus(a) => Some(a),
            _ => None,
        }
    }

    pub fn snmp(&self) -> Option<&SnmpAddress> {
        match self {
            TagAddress::Snmp(a) => Some(a),
            _ => None,
        }
    }

    pub fn s7(&self) -> Option<&S7Address> {
        match self {
            TagAddress::S7(a) => Some(a),
            #[allow(unreachable_patterns)] // S7 may be the only kind
            _ => None,
        }
    }

    pub fn fetch(&self) -> Option<&FetchAddress> {
        match self {
            TagAddress::Fetch(a) => Some(a),
            _ => None,
        }
    }
}

impl fmt::Display for TagAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TagAddress::Mqtt(a) => a.fmt(f),
            TagAddress::Dali(a) => a.fmt(f),
            TagAddress::Modbus(a) => a.fmt(f),
            TagAddress::Snmp(a) => a.fmt(f),
            TagAddress::S7(a) => a.fmt(f),
            TagAddress::OpcUa(a) => a.fmt(f),
            TagAddress::Fetch(a) => a.fmt(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step7_addresses_read_as_before() {
        let a = TagAddress::parse("db10.dbd 4", Some(DataType::Real));
        assert_eq!(a.map(|a| a.to_string()).as_deref(), Ok("DB10.DBD4:REAL"));
        // The type of the attribute wins.
        let a = TagAddress::parse("DB10.DBW4:INT", Some(DataType::Word));
        assert_eq!(a.map(|a| a.to_string()).as_deref(), Ok("DB10.DBW4"));
        let a = TagAddress::parse("E0.1", None);
        assert_eq!(a.map(|a| a.text()).as_deref(), Ok("IX0.1"));
        assert!(TagAddress::parse("DB10.DBW4:FOO", None).is_err());
        assert_eq!(AddressKind::S7.tidy(" e 0.1:BOOL"), "E0.1");
    }

    #[test]
    fn lighting_addresses() {
        let a = TagAddress::parse("DALI:g17.Level", None);
        assert_eq!(
            a.map(|a| a.to_string()).as_deref(),
            Ok("dali:G17.level:REAL")
        );
        let a = TagAddress::parse("dali:1.1.2.15.level:INT", None);
        assert_eq!(a.map(|a| a.text()).as_deref(), Ok("dali:1.1.2.15.level"));
        assert!(TagAddress::parse("dali:G17.on", Some(DataType::Int)).is_err());
        assert_eq!(
            AddressKind::Dali.tidy("dali:g5.faultlist:STRING[80]"),
            "dali:G5.faultlist"
        );
    }

    #[test]
    fn modbus_addresses() {
        let a = TagAddress::parse("40101", Some(DataType::Int));
        assert_eq!(a.map(|a| a.to_string()).as_deref(), Ok("HR100:INT"));
        let a = TagAddress::parse("hr100(int*0.1)", None);
        assert_eq!(
            a.map(|a| a.to_string()).as_deref(),
            Ok("HR100(INT*0.1):REAL")
        );
        // The I/O list keeps the notation of the manual.
        assert_eq!(AddressKind::Modbus.tidy(" 40101 : INT"), "40101");
        // The same register read as another type; the format in the device stays.
        let a = TagAddress::parse("HR4:DINT", None).map(|a| a.with_data_type(DataType::Real));
        assert_eq!(a.map(|a| a.to_string()).as_deref(), Ok("HR4(DINT):REAL"));
    }

    #[test]
    fn snmp_addresses() {
        let a = TagAddress::parse("snmp:ifOperStatus.3", Some(DataType::Bool));
        let a = a.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(a.to_string(), "snmp:ifOperStatus.3:BOOL");
        assert_eq!(TagAddress::parse(&a.to_string(), None), Ok(a));
        // Without a type the colon of `snmp:` is not taken for one.
        assert_eq!(AddressKind::Snmp.tidy("SNMP: sysName.0"), "snmp:sysName.0");
        assert_eq!(
            AddressKind::Snmp.tidy("snmp:sysName.0:STRING"),
            "snmp:sysName.0"
        );
    }
}
