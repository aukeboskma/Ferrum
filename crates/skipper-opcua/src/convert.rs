//! OPC UA values to the data types of Skipper and back.
//!
//! An S7-1500 shows its own types as the nearest OPC UA type: a DATE is a UInt16 with days, a
//! DATE_AND_TIME eight bytes in BCD, an S5TIME the raw word. The type of the tag says how to
//! read them, just as with an S7 address. Types that Skipper does not have (LREAL, LINT, USINT
//! and so on) are converted when the value fits.

use chrono::{DateTime, Utc};
use opcua::types::{Array, ByteString, DateTime as UaDateTime, NodeId, Variant};
use opcua::types::{UAString, VariantScalarTypeId as Id};
use skipper_core::{DataType, Value};
use skipper_s7::codec;

/// How a node carries its value on the wire; a write needs exactly this type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wire {
    Scalar(Id),
    /// Array of bytes, such as a DATE_AND_TIME.
    Bytes,
}

impl Wire {
    pub fn of(v: &Variant) -> Option<Wire> {
        match v {
            Variant::Empty => None,
            Variant::Array(a) if a.value_type == Id::Byte => Some(Wire::Bytes),
            Variant::Array(_) => None,
            v => v.scalar_type_id().map(Wire::Scalar),
        }
    }

    /// From the DataType attribute, for a node whose value cannot be read.
    pub fn of_data_type(id: &NodeId) -> Option<Wire> {
        let n = id.as_u32().filter(|_| id.namespace == 0)?;
        let types = [
            Id::Boolean,
            Id::SByte,
            Id::Byte,
            Id::Int16,
            Id::UInt16,
            Id::Int32,
            Id::UInt32,
            Id::Int64,
            Id::UInt64,
            Id::Float,
            Id::Double,
            Id::String,
            Id::DateTime,
        ];
        types
            .get(n.checked_sub(1)? as usize)
            .copied()
            .map(Wire::Scalar)
    }
}

/// Number of bits of an integer type on the wire.
fn width(id: Id) -> Option<u32> {
    Some(match id {
        Id::SByte | Id::Byte => 8,
        Id::Int16 | Id::UInt16 => 16,
        Id::Int32 | Id::UInt32 => 32,
        Id::Int64 | Id::UInt64 => 64,
        _ => return None,
    })
}

fn integer(v: &Variant) -> Option<i128> {
    Some(match v {
        Variant::SByte(x) => i128::from(*x),
        Variant::Byte(x) => i128::from(*x),
        Variant::Int16(x) => i128::from(*x),
        Variant::UInt16(x) => i128::from(*x),
        Variant::Int32(x) => i128::from(*x),
        Variant::UInt32(x) => i128::from(*x),
        Variant::Int64(x) => i128::from(*x),
        Variant::UInt64(x) => i128::from(*x),
        _ => return None,
    })
}

/// `n` as a type of `bits` bits. A value of the same width keeps its bits, so a WORD can be
/// shown as an INT, as with S7 addresses.
fn fit(n: i128, from: u32, bits: u32, signed: bool) -> Option<i128> {
    let (min, max) = if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    };
    if (min..=max).contains(&n) {
        Some(n)
    } else if from == bits {
        Some(if n > max {
            n - (1 << bits)
        } else {
            n + (1 << bits)
        })
    } else {
        None
    }
}

fn bytes(v: &Variant) -> Option<Vec<u8>> {
    match v {
        Variant::ByteString(b) => b.value.as_ref().map(|b| b.to_vec()),
        Variant::Array(a) => a
            .values
            .iter()
            .map(|v| match v {
                Variant::Byte(b) => Some(*b),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// What the server sent, as the type of the tag.
pub fn to_value(v: &Variant, ty: DataType) -> Result<Value, String> {
    read(v, ty).ok_or_else(|| {
        let kind = match v {
            Variant::Empty => return "the server has no value".to_string(),
            Variant::Array(a) => format!("array of {:?}", a.value_type),
            Variant::ExtensionObject(_) => "structure".to_string(),
            v => v
                .scalar_type_id()
                .map_or_else(String::new, |t| format!("{t:?}")),
        };
        format!("the server gives a value ({kind}) that is not a {ty}")
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn read(v: &Variant, ty: DataType) -> Option<Value> {
    let int = |bits: u32, signed: bool| {
        let from = v.scalar_type_id().and_then(width)?;
        fit(integer(v)?, from, bits, signed)
    };
    let raw = |b: &[u8]| codec::decode(ty, b, 0).ok();
    let time = || match v {
        Variant::DateTime(t) => Some(t.as_chrono().naive_utc()),
        _ => None,
    };
    let text = || match v {
        Variant::String(s) => Some(s.as_ref().to_string()),
        Variant::LocalizedText(t) => Some(t.text.as_ref().to_string()),
        _ => None,
    };
    match ty {
        DataType::Bool => match v {
            Variant::Boolean(b) => Some(Value::Bool(*b)),
            _ => None,
        },
        DataType::Byte => int(8, false).map(|n| Value::Byte(n as u8)),
        DataType::Word => int(16, false).map(|n| Value::Word(n as u16)),
        DataType::DWord => int(32, false).map(|n| Value::DWord(n as u32)),
        DataType::Int => int(16, true).map(|n| Value::Int(n as i16)),
        DataType::DInt => int(32, true).map(|n| Value::DInt(n as i32)),
        DataType::Time => int(32, true).map(|n| Value::Time(n as i32)),
        DataType::TimeOfDay => int(32, false).map(|n| Value::TimeOfDay(n as u32)),
        DataType::Real => match v {
            Variant::Float(f) => Some(Value::Real(*f)),
            Variant::Double(f) => Some(Value::Real(*f as f32)),
            v => integer(v).map(|n| Value::Real(n as f32)),
        },
        DataType::S5Time => raw(&(int(16, false)? as u16).to_be_bytes()),
        DataType::Date => match time() {
            Some(t) => Some(Value::Date(t.date())),
            None => raw(&(int(16, false)? as u16).to_be_bytes()),
        },
        DataType::Char => match text() {
            Some(s) => {
                let mut c = s.chars();
                c.next().filter(|_| c.next().is_none()).map(Value::Char)
            }
            None => int(8, false).map(|n| Value::Char(char::from(n as u8))),
        },
        DataType::String(max) => {
            let s = text()?;
            Some(Value::String(s.chars().take(usize::from(max)).collect()))
        }
        DataType::DateTime => match (time(), v) {
            (Some(t), _) => Some(Value::DateTime(t)),
            // LDT: nanoseconds since 1970.
            (_, Variant::Int64(ns)) => Some(Value::DateTime(
                DateTime::<Utc>::from_timestamp_nanos(*ns).naive_utc(),
            )),
            _ => raw(&bytes(v).filter(|b| b.len() == ty.byte_size())?),
        },
    }
}

/// `v` for a node that carries `wire`; `None` when it does not fit.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn from_value(v: &Value, wire: Wire) -> Option<Variant> {
    let raw = |ty: DataType| codec::encode(v, ty).ok();
    let id = match wire {
        Wire::Bytes => {
            let b = raw(DataType::DateTime).filter(|_| matches!(v, Value::DateTime(_)))?;
            let values: Vec<Variant> = b.into_iter().map(Variant::Byte).collect();
            return Some(Variant::Array(Box::new(Array::new(Id::Byte, values).ok()?)));
        }
        Wire::Scalar(id) => id,
    };
    let int: Option<(i128, u32)> = match v {
        Value::Byte(x) => Some((i128::from(*x), 8)),
        Value::Word(x) => Some((i128::from(*x), 16)),
        Value::DWord(x) => Some((i128::from(*x), 32)),
        Value::Int(x) => Some((i128::from(*x), 16)),
        Value::DInt(x) | Value::Time(x) => Some((i128::from(*x), 32)),
        Value::TimeOfDay(x) => Some((i128::from(*x), 32)),
        Value::Char(c) => u8::try_from(*c).ok().map(|b| (i128::from(b), 8)),
        Value::S5Time(_) => raw(DataType::S5Time).map(|b| (be16(&b), 16)),
        Value::Date(_) => raw(DataType::Date).map(|b| (be16(&b), 16)),
        _ => None,
    };
    let time = match v {
        Value::DateTime(t) => Some(t.and_utc()),
        Value::Date(d) => d.and_hms_opt(0, 0, 0).map(|t| t.and_utc()),
        _ => None,
    };
    let to = |bits: u32, signed: bool| int.and_then(|(n, from)| fit(n, from, bits, signed));
    Some(match id {
        Id::Boolean => match v {
            Value::Bool(b) => Variant::Boolean(*b),
            _ => return None,
        },
        Id::SByte => Variant::SByte(to(8, true)? as i8),
        Id::Byte => Variant::Byte(to(8, false)? as u8),
        Id::Int16 => Variant::Int16(to(16, true)? as i16),
        Id::UInt16 => Variant::UInt16(to(16, false)? as u16),
        Id::Int32 => Variant::Int32(to(32, true)? as i32),
        Id::UInt32 => Variant::UInt32(to(32, false)? as u32),
        Id::Int64 => match time {
            Some(t) => Variant::Int64(t.timestamp_nanos_opt()?),
            None => Variant::Int64(to(64, true)? as i64),
        },
        Id::UInt64 => Variant::UInt64(to(64, false)? as u64),
        Id::Float => match (v, int) {
            (Value::Real(f), _) => Variant::Float(*f),
            (_, Some((n, _))) => Variant::Float(n as f32),
            _ => return None,
        },
        Id::Double => match (v, int) {
            // By its text: 0.1 should become 0.1 and not 0.10000000149.
            (Value::Real(f), _) => Variant::Double(f.to_string().parse().ok()?),
            (_, Some((n, _))) => Variant::Double(n as f64),
            _ => return None,
        },
        Id::String => match v {
            Value::String(s) => Variant::String(UAString::from(s.as_str())),
            Value::Char(c) => Variant::String(UAString::from(c.to_string())),
            _ => return None,
        },
        Id::DateTime => Variant::DateTime(Box::new(UaDateTime::from(time?))),
        Id::ByteString => match v {
            Value::DateTime(_) => Variant::ByteString(ByteString::from(raw(DataType::DateTime)?)),
            _ => return None,
        },
        _ => return None,
    })
}

fn be16(b: &[u8]) -> i128 {
    b.iter().fold(0, |n, b| n << 8 | i128::from(*b))
}

/// The data type to propose for a node in the I/O list.
pub fn suggest(wire: Wire) -> Option<DataType> {
    Some(match wire {
        Wire::Bytes => DataType::DateTime,
        Wire::Scalar(id) => match id {
            Id::Boolean => DataType::Bool,
            Id::Byte => DataType::Byte,
            Id::SByte | Id::Int16 => DataType::Int,
            Id::UInt16 => DataType::Word,
            Id::Int32 | Id::Int64 => DataType::DInt,
            Id::UInt32 | Id::UInt64 => DataType::DWord,
            Id::Float | Id::Double => DataType::Real,
            Id::String | Id::LocalizedText => DataType::String(254),
            Id::DateTime => DataType::DateTime,
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn both(v: Value, ty: DataType, wire: Variant) {
        let kind = Wire::of(&wire).expect("kind");
        assert_eq!(to_value(&wire, ty), Ok(v.clone()), "read {ty}");
        assert_eq!(from_value(&v, kind), Some(wire), "write {ty}");
    }

    #[test]
    fn the_types_of_an_s7_1500() {
        both(Value::Bool(true), DataType::Bool, Variant::Boolean(true));
        both(Value::Byte(200), DataType::Byte, Variant::Byte(200));
        both(Value::Word(65535), DataType::Word, Variant::UInt16(65535));
        both(Value::DWord(7), DataType::DWord, Variant::UInt32(7));
        both(Value::Int(-5), DataType::Int, Variant::Int16(-5));
        both(Value::DInt(-70000), DataType::DInt, Variant::Int32(-70000));
        both(Value::Real(21.5), DataType::Real, Variant::Float(21.5));
        both(Value::Char('A'), DataType::Char, Variant::Byte(65));
        both(Value::Time(-10), DataType::Time, Variant::Int32(-10));
        both(
            Value::TimeOfDay(10),
            DataType::TimeOfDay,
            Variant::UInt32(10),
        );
        // 2 s = base 10 ms, count 200.
        both(
            Value::S5Time(2000),
            DataType::S5Time,
            Variant::UInt16(0x0200),
        );
        let d = NaiveDate::from_ymd_opt(1990, 1, 11).expect("date");
        both(Value::Date(d), DataType::Date, Variant::UInt16(10));
        both(
            Value::String("a".into()),
            DataType::String(20),
            Variant::from("a"),
        );
        let t = d.and_hms_opt(12, 30, 15).expect("time");
        let bcd = [0x90, 1, 0x11, 0x12, 0x30, 0x15, 0, 5].map(Variant::Byte);
        let bcd = Array::new(Id::Byte, bcd.to_vec()).expect("array");
        both(
            Value::DateTime(t),
            DataType::DateTime,
            Variant::Array(Box::new(bcd)),
        );
    }

    #[test]
    fn other_types_when_they_fit() {
        both(
            Value::Real(0.1),
            DataType::Real,
            Variant::Double(0.1).clone(),
        );
        both(Value::DInt(9), DataType::DInt, Variant::Int64(9));
        both(Value::Int(9), DataType::Int, Variant::SByte(9));
        // Same width: the bits count.
        both(Value::Int(-1), DataType::Int, Variant::UInt16(65535));
        both(Value::Word(65535), DataType::Word, Variant::Int16(-1));
        let t = NaiveDate::from_ymd_opt(2026, 1, 2).and_then(|d| d.and_hms_opt(3, 4, 5));
        let t = t.expect("time");
        let ua = Variant::DateTime(Box::new(UaDateTime::from(t.and_utc())));
        both(Value::DateTime(t), DataType::DateTime, ua);
        let ns = t.and_utc().timestamp_nanos_opt().expect("ns");
        both(Value::DateTime(t), DataType::DateTime, Variant::Int64(ns));
        assert_eq!(
            to_value(&Variant::Int16(3), DataType::Real),
            Ok(Value::Real(3.0))
        );
    }

    #[test]
    fn never_a_wrong_number() {
        for (v, ty) in [
            (Variant::Int64(3_000_000_000), DataType::DInt),
            (Variant::Int32(70_000), DataType::Int),
            (Variant::Int32(-1), DataType::Word),
            (Variant::Float(1.0), DataType::DInt),
            (Variant::Int16(1), DataType::Bool),
            (Variant::from("1"), DataType::Int),
            (Variant::Empty, DataType::Int),
        ] {
            assert!(to_value(&v, ty).is_err(), "{v:?} {ty}");
        }
        for (v, id) in [
            (Value::DInt(70_000), Id::Int16),
            (Value::Int(-1), Id::UInt32),
            (Value::Real(1.5), Id::Int32),
            (Value::Bool(true), Id::Int16),
            (Value::Int(1), Id::Boolean),
        ] {
            assert_eq!(from_value(&v, Wire::Scalar(id)), None, "{v:?}");
        }
    }
}
