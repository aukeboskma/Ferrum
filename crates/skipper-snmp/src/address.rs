//! Addresses: `snmp:` and a number (OID) or a name of [`crate::names`] with its index, and
//! between brackets what to do with the value.
//!
//! | Address                               | Value in Skipper                              |
//! |---------------------------------------|-----------------------------------------------|
//! | `snmp:ifOperStatus.3` as BOOL         | true when port 3 is up                        |
//! | `snmp:1.3.6.1.2.1.33.1.2.4.0`         | a number, as the device gives it              |
//! | `snmp:upsBatteryVoltage.0(*0.1)`      | times 0.1                                     |
//! | `snmp:ifHCInOctets.3(rate*8)`         | how fast a counter runs, per second, times 8  |
//! | `snmp:upsOutputSource.0(=5)`          | BOOL: true when the device gives 5            |

use crate::names;
use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// How every SNMP address starts, so that no other kind of address looks like it.
const START: &str = "snmp:";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct AddressError(String);

/// What to do with the value of the device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    None,
    Factor(f64),
    /// Per second, times this.
    Rate(f64),
    /// Whether it is this number.
    Is(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SnmpAddress {
    /// As written, without `snmp:`, brackets and data type.
    pub object: String,
    /// The number it stands for.
    pub oid: Vec<u64>,
    /// Between the brackets, tidy; see [`SnmpAddress::change`].
    change: Option<String>,
    pub data_type: DataType,
}

pub fn recognise(text: &str) -> bool {
    text.trim()
        .get(..START.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(START))
}

/// `snmp:` in small letters and no spaces; the spelling of a name counts.
pub fn tidy(text: &str) -> String {
    let t = text.replace(char::is_whitespace, "");
    match t.get(START.len()..) {
        Some(rest) if recognise(&t) => format!("{START}{}", rest.trim_start_matches('.')),
        _ => t,
    }
}

/// A number with dots.
pub fn parse_oid(text: &str) -> Option<Vec<u64>> {
    let parts: Vec<u64> = text
        .trim()
        .trim_start_matches('.')
        .split('.')
        .map(|p| p.parse::<u32>().ok().map(u64::from))
        .collect::<Option<_>>()?;
    // The first two numbers share one byte in the message.
    let fits = parts.len() >= 2 && parts[0] <= 2 && (parts[0] == 2 || parts[1] < 40);
    (fits && parts.len() <= 128).then_some(parts)
}

pub fn oid_text(oid: &[u64]) -> String {
    let parts: Vec<String> = oid.iter().map(u64::to_string).collect();
    parts.join(".")
}

fn parse_change(text: &str) -> Option<Change> {
    let factor = |t: &str| {
        let f = t.strip_prefix('*')?.parse::<f64>().ok()?;
        (f.is_finite() && f != 0.0).then_some(f)
    };
    let small = text.to_ascii_lowercase();
    if let Some(n) = small.strip_prefix('=') {
        return n.parse().ok().map(Change::Is);
    }
    match small.strip_prefix("rate") {
        Some("") => Some(Change::Rate(1.0)),
        Some(f) => factor(f).map(Change::Rate),
        None => factor(&small).map(Change::Factor),
    }
}

impl SnmpAddress {
    /// `text` without a data type. Without `data_type` the brackets decide: BOOL for a
    /// comparison, REAL for a factor or a rate, DINT otherwise.
    pub fn new(text: &str, data_type: Option<DataType>) -> Result<SnmpAddress, AddressError> {
        let wrong = |why: &str| AddressError(format!("`{}`: {why}", text.trim()));
        let clean = tidy(text);
        let rest = clean
            .strip_prefix(START)
            .ok_or_else(|| wrong("an SNMP address starts with snmp:"))?;
        let (object, change) = match rest.split_once('(') {
            Some((o, c)) => {
                let c = c.strip_suffix(')').ok_or_else(|| wrong("a ) is missing"))?;
                (o, Some(c.to_ascii_lowercase()))
            }
            None => (rest, None),
        };
        let kind = match &change {
            Some(c) => parse_change(c).ok_or_else(|| {
                wrong("between brackets goes a factor (*0.1), a speed (rate or rate*8) or a comparison (=5)")
            })?,
            None => Change::None,
        };
        let oid = if object.starts_with(|c: char| c.is_ascii_digit()) {
            parse_oid(object)
                .ok_or_else(|| wrong("this is not a number such as 1.3.6.1.2.1.1.3.0"))?
        } else {
            let (name, index) = object.split_once('.').ok_or_else(|| {
                wrong("the index is missing, such as .0 or the number of the port")
            })?;
            let base = names::number(name)
                .ok_or_else(|| wrong("unknown name; use the number (OID) instead"))?;
            parse_oid(&format!("{base}.{index}")).ok_or_else(|| {
                wrong("the index is a number, such as .0 or the number of the port")
            })?
        };
        let data_type = data_type.unwrap_or(match kind {
            Change::Is(_) => DataType::Bool,
            Change::Factor(_) | Change::Rate(_) => DataType::Real,
            Change::None => DataType::DInt,
        });
        match (kind, data_type) {
            (Change::Is(_), t) if t != DataType::Bool => {
                return Err(wrong("a comparison gives a BOOL"));
            }
            (Change::Factor(_) | Change::Rate(_), DataType::Bool | DataType::String(_)) => {
                return Err(wrong("a factor or speed gives a number"));
            }
            (
                _,
                DataType::Char
                | DataType::S5Time
                | DataType::Date
                | DataType::TimeOfDay
                | DataType::DateTime,
            ) => {
                return Err(wrong(&format!("SNMP has no {data_type}")));
            }
            _ => {}
        }
        Ok(SnmpAddress {
            object: object.to_string(),
            oid,
            change,
            data_type,
        })
    }

    pub fn change(&self) -> Change {
        self.change
            .as_deref()
            .and_then(parse_change)
            .unwrap_or(Change::None)
    }

    pub fn with_data_type(self, data_type: DataType) -> SnmpAddress {
        SnmpAddress { data_type, ..self }
    }

    /// Without the data type.
    pub fn text(&self) -> String {
        match &self.change {
            Some(c) => format!("{START}{}({c})", self.object),
            None => format!("{START}{}", self.object),
        }
    }
}

impl fmt::Display for SnmpAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.text(), self.data_type)
    }
}

/// The address and, after the last colon, its data type.
pub fn split(text: &str) -> (&str, Option<&str>) {
    let from = if recognise(text) {
        text.find(':').map_or(0, |i| i + 1)
    } else {
        0
    };
    match text[from..].rfind(':') {
        Some(i) => (text[..from + i].trim(), Some(&text[from + i + 1..])),
        None => (text.trim(), None),
    }
}

impl FromStr for SnmpAddress {
    type Err = AddressError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (base, ty) = split(s);
        let ty = ty
            .map(|t| {
                t.parse::<DataType>()
                    .map_err(|_| AddressError(format!("unknown data type in `{s}`")))
            })
            .transpose()?;
        SnmpAddress::new(base, ty)
    }
}

impl Serialize for SnmpAddress {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SnmpAddress {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(text: &str) -> SnmpAddress {
        text.parse().unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn names_and_numbers() {
        let named = a("SNMP: ifOperStatus.3 : BOOL");
        assert_eq!(oid_text(&named.oid), "1.3.6.1.2.1.2.2.1.8.3");
        assert_eq!(named.to_string(), "snmp:ifOperStatus.3:BOOL");
        assert_eq!(a(&named.to_string()), named);
        assert_eq!(a("snmp:.1.3.6.1.4.1.9999.1.0").data_type, DataType::DInt);
        assert_eq!(
            a("snmp:1.3.6.1.2.1.1.5.0:STRING[40]").data_type,
            DataType::String(40)
        );
    }

    #[test]
    fn what_is_between_the_brackets() {
        assert_eq!(a("snmp:ifHCInOctets.3(rate*8)").change(), Change::Rate(8.0));
        assert_eq!(
            a("snmp:ifInErrors.3(Rate)").to_string(),
            "snmp:ifInErrors.3(rate):REAL"
        );
        assert_eq!(
            a("snmp:upsBatteryVoltage.0( * 0.1 )").change(),
            Change::Factor(0.1)
        );
        assert_eq!(
            a("snmp:upsOutputSource.0(=5)").to_string(),
            "snmp:upsOutputSource.0(=5):BOOL"
        );
    }

    #[test]
    fn refused() {
        for t in [
            "snmp:",
            "snmp:ifOperStatus",
            "snmp:ifOperStatus.x",
            "snmp:ifoperstatus.3",
            "snmp:1.3.6.1.x",
            "snmp:1.99.1",
            "snmp:1.3.6.1.2.1.1.3.0(",
            "snmp:1.3.6.1.2.1.1.3.0(/10)",
            "snmp:1.3.6.1.2.1.1.3.0(*0)",
            "snmp:1.3.6.1.2.1.1.3.0(=5):REAL",
            "snmp:1.3.6.1.2.1.1.3.0(rate):BOOL",
            "snmp:1.3.6.1.2.1.1.3.0:DATE",
            "snmp:1.3.6.1.2.1.1.3.0:FOO",
        ] {
            assert!(t.parse::<SnmpAddress>().is_err(), "{t}");
        }
        assert!(recognise(" Snmp:1.3"));
        assert!(!recognise("DB1.DBD0"));
    }
}
