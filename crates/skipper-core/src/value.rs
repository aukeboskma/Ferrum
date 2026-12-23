use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// PLC data types Skipper understands. Names follow IEC 61131-3 / STEP 7.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DataType {
    Bool,
    Byte,
    Word,
    DWord,
    Int,
    DInt,
    Real,
    Char,
    /// S7 `STRING[n]`: 2 header bytes (max len, actual len) + n characters.
    String(u8),
    /// S5TIME, a BCD duration with a time base.
    S5Time,
    /// TIME, signed milliseconds.
    Time,
    /// DATE, days since 1990-01-01.
    Date,
    /// TIME_OF_DAY, milliseconds since midnight.
    TimeOfDay,
    /// DATE_AND_TIME, 8 BCD bytes.
    DateTime,
}

impl DataType {
    /// Size in bytes in PLC memory. `Bool` occupies one bit but is read as one byte.
    pub fn byte_size(&self) -> usize {
        match self {
            DataType::Bool | DataType::Byte | DataType::Char => 1,
            DataType::Word | DataType::Int | DataType::S5Time | DataType::Date => 2,
            DataType::DWord
            | DataType::DInt
            | DataType::Real
            | DataType::Time
            | DataType::TimeOfDay => 4,
            DataType::DateTime => 8,
            DataType::String(n) => *n as usize + 2,
        }
    }
}

impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            DataType::Bool => "BOOL",
            DataType::Byte => "BYTE",
            DataType::Word => "WORD",
            DataType::DWord => "DWORD",
            DataType::Int => "INT",
            DataType::DInt => "DINT",
            DataType::Real => "REAL",
            DataType::Char => "CHAR",
            DataType::String(n) => return write!(f, "STRING[{n}]"),
            DataType::S5Time => "S5TIME",
            DataType::Time => "TIME",
            DataType::Date => "DATE",
            DataType::TimeOfDay => "TIME_OF_DAY",
            DataType::DateTime => "DATE_AND_TIME",
        };
        f.write_str(s)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown data type `{0}`")]
pub struct ParseDataTypeError(pub String);

impl FromStr for DataType {
    type Err = ParseDataTypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let u = s.trim().to_ascii_uppercase();
        if let Some(rest) = u.strip_prefix("STRING") {
            let rest = rest.trim();
            if rest.is_empty() {
                return Ok(DataType::String(254));
            }
            let n = rest
                .strip_prefix('[')
                .and_then(|r| r.strip_suffix(']'))
                .and_then(|n| n.trim().parse::<u8>().ok())
                .filter(|n| *n <= 254)
                .ok_or_else(|| ParseDataTypeError(s.to_string()))?;
            return Ok(DataType::String(n));
        }
        Ok(match u.as_str() {
            "BOOL" => DataType::Bool,
            "BYTE" => DataType::Byte,
            "WORD" => DataType::Word,
            "DWORD" => DataType::DWord,
            "INT" => DataType::Int,
            "DINT" => DataType::DInt,
            "REAL" => DataType::Real,
            "CHAR" => DataType::Char,
            "S5TIME" => DataType::S5Time,
            "TIME" => DataType::Time,
            "DATE" => DataType::Date,
            "TIME_OF_DAY" | "TOD" => DataType::TimeOfDay,
            "DATE_AND_TIME" | "DT" => DataType::DateTime,
            _ => return Err(ParseDataTypeError(s.to_string())),
        })
    }
}

/// A process value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    Bool(bool),
    Byte(u8),
    Word(u16),
    DWord(u32),
    Int(i16),
    DInt(i32),
    Real(f32),
    Char(char),
    String(String),
    /// Duration in milliseconds (S5TIME is always positive).
    S5Time(u32),
    /// Signed duration in milliseconds.
    Time(i32),
    Date(NaiveDate),
    /// Milliseconds since midnight.
    TimeOfDay(u32),
    DateTime(NaiveDateTime),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ValueError {
    #[error("cannot convert `{input}` to {ty}")]
    Parse { input: String, ty: DataType },
    #[error("value of type {got} does not fit tag of type {expected}")]
    TypeMismatch {
        expected: DataType,
        got: &'static str,
    },
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Bool(_) => "BOOL",
            Value::Byte(_) => "BYTE",
            Value::Word(_) => "WORD",
            Value::DWord(_) => "DWORD",
            Value::Int(_) => "INT",
            Value::DInt(_) => "DINT",
            Value::Real(_) => "REAL",
            Value::Char(_) => "CHAR",
            Value::String(_) => "STRING",
            Value::S5Time(_) => "S5TIME",
            Value::Time(_) => "TIME",
            Value::Date(_) => "DATE",
            Value::TimeOfDay(_) => "TIME_OF_DAY",
            Value::DateTime(_) => "DATE_AND_TIME",
        }
    }

    /// Numeric view, used by the historian and for deadbands.
    pub fn as_f64(&self) -> Option<f64> {
        Some(match self {
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Byte(v) => f64::from(*v),
            Value::Word(v) => f64::from(*v),
            Value::DWord(v) => f64::from(*v),
            Value::Int(v) => f64::from(*v),
            Value::DInt(v) => f64::from(*v),
            Value::Real(v) => f64::from(*v),
            Value::S5Time(v) | Value::TimeOfDay(v) => f64::from(*v),
            Value::Time(v) => f64::from(*v),
            _ => return None,
        })
    }

    /// Parse text (from an operator entry or the CLI) into a value of type `ty`.
    pub fn parse_as(input: &str, ty: DataType) -> Result<Value, ValueError> {
        let err = || ValueError::Parse {
            input: input.to_string(),
            ty,
        };
        let s = input.trim();
        let int = |s: &str| -> Option<i64> {
            if let Some(h) = s.strip_prefix("16#").or_else(|| s.strip_prefix("0x")) {
                i64::from_str_radix(h, 16).ok()
            } else if let Some(b) = s.strip_prefix("2#").or_else(|| s.strip_prefix("0b")) {
                i64::from_str_radix(&b.replace('_', ""), 2).ok()
            } else {
                s.parse().ok()
            }
        };
        Ok(match ty {
            DataType::Bool => match s.to_ascii_lowercase().as_str() {
                "1" | "true" | "on" | "aan" => Value::Bool(true),
                "0" | "false" | "off" | "uit" => Value::Bool(false),
                _ => return Err(err()),
            },
            DataType::Byte => {
                Value::Byte(int(s).and_then(|v| u8::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::Word => {
                Value::Word(int(s).and_then(|v| u16::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::DWord => {
                Value::DWord(int(s).and_then(|v| u32::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::Int => {
                Value::Int(int(s).and_then(|v| i16::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::DInt => {
                Value::DInt(int(s).and_then(|v| i32::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::Real => Value::Real(s.replace(',', ".").parse().map_err(|_| err())?),
            DataType::Char => {
                let mut c = s.chars();
                match (c.next(), c.next()) {
                    (Some(ch), None) if ch.is_ascii() => Value::Char(ch),
                    _ => return Err(err()),
                }
            }
            DataType::String(n) => {
                if s.len() > n as usize || !s.is_ascii() {
                    return Err(err());
                }
                Value::String(s.to_string())
            }
            DataType::S5Time => {
                Value::S5Time(int(s).and_then(|v| u32::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::Time => {
                Value::Time(int(s).and_then(|v| i32::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::TimeOfDay => {
                Value::TimeOfDay(int(s).and_then(|v| u32::try_from(v).ok()).ok_or_else(err)?)
            }
            DataType::Date => {
                Value::Date(NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| err())?)
            }
            DataType::DateTime => Value::DateTime(
                NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f")
                    .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f"))
                    .map_err(|_| err())?,
            ),
        })
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Bool(v) => write!(f, "{v}"),
            Value::Byte(v) => write!(f, "16#{v:02X}"),
            Value::Word(v) => write!(f, "16#{v:04X}"),
            Value::DWord(v) => write!(f, "16#{v:08X}"),
            Value::Int(v) => write!(f, "{v}"),
            Value::DInt(v) => write!(f, "{v}"),
            Value::Real(v) => write!(f, "{v}"),
            Value::Char(v) => write!(f, "'{v}'"),
            Value::String(v) => write!(f, "'{v}'"),
            Value::S5Time(v) | Value::TimeOfDay(v) => write!(f, "{v} ms"),
            Value::Time(v) => write!(f, "{v} ms"),
            Value::Date(v) => write!(f, "{v}"),
            Value::DateTime(v) => write!(f, "{v}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_data_types() {
        assert_eq!("real".parse::<DataType>(), Ok(DataType::Real));
        assert_eq!("STRING[32]".parse::<DataType>(), Ok(DataType::String(32)));
        assert_eq!("String".parse::<DataType>(), Ok(DataType::String(254)));
        assert!("STRING[300]".parse::<DataType>().is_err());
        assert_eq!("TOD".parse::<DataType>(), Ok(DataType::TimeOfDay));
        assert!("FLOAT".parse::<DataType>().is_err());
    }

    #[test]
    fn data_type_roundtrips_through_display() {
        for t in [
            DataType::Bool,
            DataType::String(20),
            DataType::DateTime,
            DataType::TimeOfDay,
        ] {
            assert_eq!(t.to_string().parse::<DataType>(), Ok(t));
        }
    }

    #[test]
    fn parse_values() {
        assert_eq!(
            Value::parse_as("aan", DataType::Bool),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            Value::parse_as("16#FF", DataType::Byte),
            Ok(Value::Byte(255))
        );
        assert_eq!(Value::parse_as("-12", DataType::Int), Ok(Value::Int(-12)));
        assert_eq!(Value::parse_as("3,5", DataType::Real), Ok(Value::Real(3.5)));
        assert!(Value::parse_as("40000", DataType::Int).is_err());
        assert!(Value::parse_as("toolong", DataType::String(3)).is_err());
    }

    #[test]
    fn serde_shape_is_stable() {
        let json = serde_json::to_string(&Value::Real(1.5)).unwrap_or_default();
        assert_eq!(json, r#"{"type":"real","value":1.5}"#);
    }
}
