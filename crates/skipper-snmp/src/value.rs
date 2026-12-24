//! From what a device sends to a value in Skipper.

use crate::address::{Change, SnmpAddress};
use skipper_core::{DataType, Value};
use std::time::Instant;

/// A value as the device sends it.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    Int(i64),
    /// Runs up and starts again at 0 after the largest number of 32 bits.
    Counter32(u32),
    Counter64(u64),
    Gauge(u32),
    /// Hundredths of a second.
    Ticks(u32),
    Text(Vec<u8>),
    Oid(String),
    Ip([u8; 4]),
    /// The device does not have this.
    Missing,
}

impl Raw {
    pub fn number(&self) -> Option<f64> {
        Some(match self {
            Raw::Int(v) => *v as f64,
            Raw::Counter32(v) | Raw::Gauge(v) | Raw::Ticks(v) => f64::from(*v),
            Raw::Counter64(v) => *v as f64,
            // Some makes send their numbers as text.
            Raw::Text(_) => self
                .text()
                .trim()
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite())?,
            Raw::Oid(_) | Raw::Ip(_) | Raw::Missing => return None,
        })
    }

    pub fn integer(&self) -> Option<i64> {
        match self {
            Raw::Int(v) => Some(*v),
            Raw::Counter32(v) | Raw::Gauge(v) | Raw::Ticks(v) => Some(i64::from(*v)),
            Raw::Counter64(v) => i64::try_from(*v).ok(),
            Raw::Text(_) => self.text().trim().parse().ok(),
            Raw::Oid(_) | Raw::Ip(_) | Raw::Missing => None,
        }
    }

    /// For people. Bytes that are no text (a hardware address) become `00:1b:…`.
    pub fn text(&self) -> String {
        match self {
            Raw::Int(v) => v.to_string(),
            Raw::Counter32(v) | Raw::Gauge(v) | Raw::Ticks(v) => v.to_string(),
            Raw::Counter64(v) => v.to_string(),
            Raw::Text(b) => {
                // Some devices end a text with a zero byte.
                let b = b.strip_suffix(&[0]).unwrap_or(b);
                match std::str::from_utf8(b) {
                    Ok(t) if !t.chars().any(|c| c.is_control() && !c.is_whitespace()) => {
                        t.trim().to_string()
                    }
                    _ => {
                        let hex: Vec<String> = b.iter().map(|b| format!("{b:02x}")).collect();
                        hex.join(":")
                    }
                }
            }
            Raw::Oid(o) => o.clone(),
            Raw::Ip(a) => std::net::Ipv4Addr::from(*a).to_string(),
            Raw::Missing => String::new(),
        }
    }

    /// The data type that fits, for a proposal; `None` when there is no value.
    pub fn data_type(&self) -> Option<DataType> {
        Some(match self {
            Raw::Int(_) | Raw::Gauge(_) | Raw::Ticks(_) | Raw::Counter32(_) => DataType::DInt,
            Raw::Counter64(_) => DataType::Real,
            Raw::Text(b) if b.len() > 80 => DataType::String(254),
            Raw::Text(_) | Raw::Oid(_) | Raw::Ip(_) => DataType::String(80),
            Raw::Missing => return None,
        })
    }

    /// How much a counter ran on since `before`. `None` when it started again or is no
    /// counter.
    fn since(&self, before: &Raw) -> Option<f64> {
        match (self, before) {
            (Raw::Counter32(now), Raw::Counter32(b)) => {
                let run = now.wrapping_sub(*b);
                // Going on past the largest number takes a small step; a restart of the
                // device looks like a very large one.
                (run <= u32::MAX / 2).then_some(f64::from(run))
            }
            (Raw::Counter64(now), Raw::Counter64(b)) => now.checked_sub(*b).map(|v| v as f64),
            _ => {
                let run = self.number()? - before.number()?;
                (run >= 0.0).then_some(run)
            }
        }
    }
}

/// Per second between two readings.
pub fn rate(before: &(Instant, Raw), now: &(Instant, Raw)) -> Option<f64> {
    let s = now.0.saturating_duration_since(before.0).as_secs_f64();
    (s >= 0.001).then(|| now.1.since(&before.1).map(|run| run / s))?
}

/// A number as the data type of the tag. `None` when it does not fit.
fn number(v: f64, ty: DataType) -> Option<Value> {
    let whole = |min: f64, max: f64| {
        let r = v.round();
        (min..=max).contains(&r).then_some(r)
    };
    Some(match ty {
        DataType::Bool => Value::Bool(v != 0.0),
        DataType::Byte => Value::Byte(whole(0.0, f64::from(u8::MAX))? as u8),
        DataType::Word => Value::Word(whole(0.0, f64::from(u16::MAX))? as u16),
        DataType::DWord => Value::DWord(whole(0.0, f64::from(u32::MAX))? as u32),
        DataType::Int => Value::Int(whole(f64::from(i16::MIN), f64::from(i16::MAX))? as i16),
        DataType::DInt => Value::DInt(whole(f64::from(i32::MIN), f64::from(i32::MAX))? as i32),
        DataType::Time => Value::Time(whole(f64::from(i32::MIN), f64::from(i32::MAX))? as i32),
        DataType::Real => Value::Real(v as f32),
        _ => return None,
    })
}

/// The value of a tag. `per_second` is the speed when the address asks for one.
pub fn convert(a: &SnmpAddress, raw: &Raw, per_second: Option<f64>) -> Result<Value, String> {
    if *raw == Raw::Missing {
        return Err("the device does not have this".into());
    }
    let no_number = || format!("`{}` is not a number", raw.text());
    let v = match a.change() {
        Change::Is(n) => return Ok(Value::Bool(raw.integer().ok_or_else(no_number)? == n)),
        Change::Rate(f) => per_second.ok_or("no speed yet")? * f,
        Change::Factor(f) => raw.number().ok_or_else(no_number)? * f,
        Change::None => match a.data_type {
            DataType::String(n) => {
                return Ok(Value::String(
                    raw.text().chars().take(usize::from(n)).collect(),
                ));
            }
            // In SNMP 1 is yes and 2 is no; for the state of a port 1 is up, 2 is down.
            DataType::Bool => return Ok(Value::Bool(raw.integer().ok_or_else(no_number)? == 1)),
            // Time in milliseconds.
            DataType::Time if matches!(raw, Raw::Ticks(_)) => {
                raw.number().ok_or_else(no_number)? * 10.0
            }
            _ => raw.number().ok_or_else(no_number)?,
        },
    };
    number(v, a.data_type).ok_or_else(|| format!("{v} does not fit {}", a.data_type))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn v(address: &str, raw: Raw) -> Result<Value, String> {
        convert(
            &address.parse().unwrap_or_else(|e| panic!("{e}")),
            &raw,
            None,
        )
    }

    #[test]
    fn values() {
        assert_eq!(
            v("snmp:ifOperStatus.1:BOOL", Raw::Int(1)),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            v("snmp:ifOperStatus.1:BOOL", Raw::Int(2)),
            Ok(Value::Bool(false))
        );
        assert_eq!(v("snmp:ifOperStatus.1:INT", Raw::Int(2)), Ok(Value::Int(2)));
        assert_eq!(
            v("snmp:upsOutputSource.0(=5)", Raw::Int(5)),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            v("snmp:upsBatteryVoltage.0(*0.1)", Raw::Int(273)),
            Ok(Value::Real(27.3))
        );
        assert_eq!(
            v("snmp:sysUpTime.0:TIME", Raw::Ticks(150)),
            Ok(Value::Time(1500))
        );
        assert_eq!(
            v("snmp:sysName.0:STRING[4]", Raw::Text(b"switch-1".to_vec())),
            Ok(Value::String("swit".into()))
        );
        assert_eq!(
            v("snmp:1.3.6.1.4.1.1:REAL", Raw::Text(b" 21.5 ".to_vec())),
            Ok(Value::Real(21.5))
        );
        assert!(
            v("snmp:ifSpeed.1:DINT", Raw::Gauge(u32::MAX)).is_err(),
            "does not fit"
        );
        assert!(v("snmp:ifSpeed.1:INT", Raw::Missing).is_err());
        assert!(v("snmp:sysName.0:DINT", Raw::Text(b"x".to_vec())).is_err());
    }

    #[test]
    fn bytes_that_are_no_text() {
        assert_eq!(Raw::Text(vec![0, 0x1b, 0xff]).text(), "00:1b:ff");
        assert_eq!(Raw::Text(b"port 1\0".to_vec()).text(), "port 1");
    }

    #[test]
    fn speed_of_a_counter() {
        let t = Instant::now();
        let later = t + Duration::from_secs(10);
        let r = |a: Raw, b: Raw| rate(&(t, a), &(later, b));
        assert_eq!(r(Raw::Counter32(100), Raw::Counter32(1100)), Some(100.0));
        // Past the largest number.
        assert_eq!(
            r(Raw::Counter32(u32::MAX - 9), Raw::Counter32(90)),
            Some(10.0)
        );
        // The device started again.
        assert_eq!(r(Raw::Counter32(3_000_000), Raw::Counter32(5)), None);
        assert_eq!(r(Raw::Counter64(100), Raw::Counter64(5)), None);
        assert_eq!(rate(&(t, Raw::Counter64(1)), &(t, Raw::Counter64(5))), None);
    }
}
