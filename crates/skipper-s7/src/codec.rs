//! Conversion between PLC memory (big-endian, S7 formats) and [`Value`].

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use skipper_core::{DataType, Value};
use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("need {need} bytes for {ty}, got {got}")]
    Short {
        ty: DataType,
        need: usize,
        got: usize,
    },
    #[error("invalid BCD byte 0x{0:02X}")]
    Bcd(u8),
    #[error("invalid {0} in PLC data")]
    Invalid(&'static str),
    #[error("value {value} cannot be written to a tag of type {ty}")]
    Mismatch { value: String, ty: DataType },
    #[error("string of {len} characters does not fit STRING[{max}]")]
    StringTooLong { len: usize, max: u8 },
}

fn bcd(b: u8) -> Result<u32, CodecError> {
    let (hi, lo) = (b >> 4, b & 0x0F);
    if hi > 9 || lo > 9 {
        return Err(CodecError::Bcd(b));
    }
    Ok(u32::from(hi) * 10 + u32::from(lo))
}

fn to_bcd(v: u32) -> u8 {
    (((v / 10) % 10) << 4 | (v % 10)) as u8
}

/// Days between 1970-01-01 and the S7 DATE epoch 1990-01-01.
fn s7_epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1990, 1, 1).unwrap_or_default()
}

/// Decode `ty` from `data`. For `BOOL`, `bit` selects the bit in `data[0]`.
pub fn decode(ty: DataType, data: &[u8], bit: u8) -> Result<Value, CodecError> {
    let need = ty.byte_size();
    // A string may be shorter on the wire than its declared size only if the PLC
    // truncated it, which it does not; insist on the full length for every type.
    if data.len() < need {
        return Err(CodecError::Short {
            ty,
            need,
            got: data.len(),
        });
    }
    let be16 = || u16::from_be_bytes([data[0], data[1]]);
    let be32 = || u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    Ok(match ty {
        DataType::Bool => Value::Bool(data[0] & (1 << (bit & 7)) != 0),
        DataType::Byte => Value::Byte(data[0]),
        DataType::Char => Value::Char(char::from(data[0])),
        DataType::Word => Value::Word(be16()),
        DataType::Int => Value::Int(be16() as i16),
        DataType::DWord => Value::DWord(be32()),
        DataType::DInt => Value::DInt(be32() as i32),
        DataType::Real => Value::Real(f32::from_bits(be32())),
        DataType::Time => Value::Time(be32() as i32),
        DataType::TimeOfDay => Value::TimeOfDay(be32()),
        DataType::Date => {
            let d = s7_epoch()
                .checked_add_days(chrono::Days::new(u64::from(be16())))
                .ok_or(CodecError::Invalid("DATE"))?;
            Value::Date(d)
        }
        DataType::S5Time => {
            // Bits 13..12: time base (10ms, 100ms, 1s, 10s); bits 11..0: 3 BCD digits.
            let w = be16();
            let base = match (w >> 12) & 0x3 {
                0 => 10,
                1 => 100,
                2 => 1_000,
                _ => 10_000,
            };
            let hundreds = u32::from((w >> 8) & 0x0F);
            if hundreds > 9 {
                return Err(CodecError::Bcd((w >> 8) as u8));
            }
            let count = hundreds * 100 + bcd((w & 0xFF) as u8)?;
            Value::S5Time(count * base)
        }
        DataType::String(max) => {
            // Byte 0: declared max length, byte 1: actual length.
            let actual = usize::from(data[1])
                .min(usize::from(max))
                .min(data.len() - 2);
            let s: String = data[2..2 + actual].iter().map(|&b| char::from(b)).collect();
            Value::String(s)
        }
        DataType::DateTime => {
            let year = bcd(data[0])?;
            let year = if year >= 90 { 1900 + year } else { 2000 + year };
            let month = bcd(data[1])?;
            let day = bcd(data[2])?;
            let hour = bcd(data[3])?;
            let min = bcd(data[4])?;
            let sec = bcd(data[5])?;
            // Byte 6 and the high nibble of byte 7: milliseconds (3 BCD digits); low nibble: weekday.
            let ms = bcd(data[6])? * 10 + u32::from(data[7] >> 4);
            let date = NaiveDate::from_ymd_opt(year as i32, month, day)
                .ok_or(CodecError::Invalid("DATE_AND_TIME"))?;
            let time = NaiveTime::from_hms_milli_opt(hour, min, sec, ms)
                .ok_or(CodecError::Invalid("DATE_AND_TIME"))?;
            Value::DateTime(NaiveDateTime::new(date, time))
        }
    })
}

/// Encode a value for a tag of type `ty`. Integer values are accepted for any
/// integer type as long as they fit, so a script can write `Int(5)` to a `WORD`.
///
/// `BOOL` encodes to a single byte `0x00`/`0x01`; the protocol layer writes it as a bit.
pub fn encode(value: &Value, ty: DataType) -> Result<Vec<u8>, CodecError> {
    let mismatch = || CodecError::Mismatch {
        value: value.to_string(),
        ty,
    };
    let int: Option<i64> = match value {
        Value::Byte(v) => Some(i64::from(*v)),
        Value::Word(v) => Some(i64::from(*v)),
        Value::DWord(v) => Some(i64::from(*v)),
        Value::Int(v) => Some(i64::from(*v)),
        Value::DInt(v) => Some(i64::from(*v)),
        _ => None,
    };
    Ok(match ty {
        DataType::Bool => match value {
            Value::Bool(b) => vec![u8::from(*b)],
            _ => return Err(mismatch()),
        },
        DataType::Byte => vec![int
            .and_then(|v| u8::try_from(v).ok())
            .ok_or_else(mismatch)?],
        DataType::Word => int
            .and_then(|v| u16::try_from(v).ok())
            .ok_or_else(mismatch)?
            .to_be_bytes()
            .to_vec(),
        DataType::Int => int
            .and_then(|v| i16::try_from(v).ok())
            .ok_or_else(mismatch)?
            .to_be_bytes()
            .to_vec(),
        DataType::DWord => int
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(mismatch)?
            .to_be_bytes()
            .to_vec(),
        DataType::DInt => int
            .and_then(|v| i32::try_from(v).ok())
            .ok_or_else(mismatch)?
            .to_be_bytes()
            .to_vec(),
        DataType::Real => match value {
            Value::Real(f) => f.to_be_bytes().to_vec(),
            _ => match int {
                Some(i) => (i as f32).to_be_bytes().to_vec(),
                None => return Err(mismatch()),
            },
        },
        DataType::Char => match value {
            Value::Char(c) if c.is_ascii() => vec![*c as u8],
            _ => return Err(mismatch()),
        },
        DataType::Time => match value {
            Value::Time(ms) => ms.to_be_bytes().to_vec(),
            _ => return Err(mismatch()),
        },
        DataType::TimeOfDay => match value {
            Value::TimeOfDay(ms) if *ms < 86_400_000 => ms.to_be_bytes().to_vec(),
            _ => return Err(mismatch()),
        },
        DataType::Date => match value {
            Value::Date(d) => {
                let days = d.signed_duration_since(s7_epoch()).num_days();
                u16::try_from(days)
                    .map_err(|_| mismatch())?
                    .to_be_bytes()
                    .to_vec()
            }
            _ => return Err(mismatch()),
        },
        DataType::S5Time => match value {
            Value::S5Time(ms) => encode_s5time(*ms)
                .ok_or_else(mismatch)?
                .to_be_bytes()
                .to_vec(),
            _ => return Err(mismatch()),
        },
        DataType::String(max) => match value {
            Value::String(s) => {
                if !s.is_ascii() {
                    return Err(mismatch());
                }
                if s.len() > usize::from(max) {
                    return Err(CodecError::StringTooLong { len: s.len(), max });
                }
                let mut out = Vec::with_capacity(usize::from(max) + 2);
                out.push(max);
                out.push(s.len() as u8);
                out.extend_from_slice(s.as_bytes());
                out.resize(usize::from(max) + 2, 0);
                out
            }
            _ => return Err(mismatch()),
        },
        DataType::DateTime => match value {
            Value::DateTime(dt) => {
                let y = dt.year();
                if !(1990..=2089).contains(&y) {
                    return Err(mismatch());
                }
                let ms = dt.and_utc().timestamp_subsec_millis().min(999);
                // Weekday: 1 = Sunday .. 7 = Saturday.
                let weekday = dt.weekday().num_days_from_sunday() + 1;
                vec![
                    to_bcd((y % 100) as u32),
                    to_bcd(dt.month()),
                    to_bcd(dt.day()),
                    to_bcd(dt.hour()),
                    to_bcd(dt.minute()),
                    to_bcd(dt.second()),
                    to_bcd(ms / 10),
                    (((ms % 10) as u8) << 4) | weekday as u8,
                ]
            }
            _ => return Err(mismatch()),
        },
    })
}

/// Smallest time base that represents `ms` exactly enough (max 9990 s).
fn encode_s5time(ms: u32) -> Option<u16> {
    for (base_code, base) in [(0u16, 10u32), (1, 100), (2, 1_000), (3, 10_000)] {
        let count = ms / base;
        if count <= 999 {
            let digits = ((count / 100) << 8) | ((count / 10 % 10) << 4) | (count % 10);
            return Some((base_code << 12) | digits as u16);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(v: Value, ty: DataType) {
        let bytes = encode(&v, ty).unwrap_or_default();
        assert_eq!(bytes.len(), ty.byte_size(), "{ty}");
        assert_eq!(decode(ty, &bytes, 0), Ok(v), "{ty}");
    }

    #[test]
    fn roundtrips() {
        rt(Value::Byte(0xAB), DataType::Byte);
        rt(Value::Word(0xBEEF), DataType::Word);
        rt(Value::Int(-1234), DataType::Int);
        rt(Value::DWord(0xDEAD_BEEF), DataType::DWord);
        rt(Value::DInt(-123_456), DataType::DInt);
        rt(Value::Real(21.5), DataType::Real);
        rt(Value::Char('A'), DataType::Char);
        rt(Value::Time(-5000), DataType::Time);
        rt(Value::TimeOfDay(3_600_000), DataType::TimeOfDay);
        rt(Value::String("Pomp 1".into()), DataType::String(10));
        rt(Value::S5Time(2_500), DataType::S5Time);
        rt(
            Value::Date(NaiveDate::from_ymd_opt(2026, 12, 17).unwrap_or_default()),
            DataType::Date,
        );
        let dt = NaiveDate::from_ymd_opt(2026, 12, 17)
            .and_then(|d| d.and_hms_milli_opt(23, 59, 1, 456))
            .unwrap_or_default();
        rt(Value::DateTime(dt), DataType::DateTime);
    }

    #[test]
    fn real_is_big_endian() {
        // 1.0f32 = 0x3F800000
        assert_eq!(
            decode(DataType::Real, &[0x3F, 0x80, 0, 0], 0),
            Ok(Value::Real(1.0))
        );
    }

    #[test]
    fn bools_pick_the_bit() {
        assert_eq!(
            decode(DataType::Bool, &[0b0000_1000], 3),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            decode(DataType::Bool, &[0b0000_1000], 2),
            Ok(Value::Bool(false))
        );
    }

    #[test]
    fn s5time_known_values() {
        // S5T#2S500MS with base 100 ms: count 025 -> 0x1025; 0x1250 is 25 s
        assert_eq!(
            decode(DataType::S5Time, &[0x10, 0x25], 0),
            Ok(Value::S5Time(2_500))
        );
        assert_eq!(
            decode(DataType::S5Time, &[0x12, 0x50], 0),
            Ok(Value::S5Time(25_000))
        );
        // S5T#9990S, base 10 s: 0x3999
        assert_eq!(
            decode(DataType::S5Time, &[0x39, 0x99], 0),
            Ok(Value::S5Time(9_990_000))
        );
        assert!(encode(&Value::S5Time(10_000_000), DataType::S5Time).is_err());
    }

    #[test]
    fn string_uses_actual_length() {
        let data = [10, 3, b'a', b'b', b'c', b'x', b'x', 0, 0, 0, 0, 0];
        assert_eq!(
            decode(DataType::String(10), &data, 0),
            Ok(Value::String("abc".into()))
        );
        assert!(matches!(
            encode(&Value::String("too long".into()), DataType::String(3)),
            Err(CodecError::StringTooLong { .. })
        ));
    }

    #[test]
    fn integer_writes_are_range_checked() {
        assert_eq!(encode(&Value::Int(5), DataType::Word), Ok(vec![0, 5]));
        assert!(encode(&Value::Int(-1), DataType::Word).is_err());
        assert!(encode(&Value::DInt(70_000), DataType::Int).is_err());
        assert!(encode(&Value::Bool(true), DataType::Int).is_err());
    }

    #[test]
    fn short_data_is_an_error() {
        assert!(matches!(
            decode(DataType::Real, &[0, 0], 0),
            Err(CodecError::Short { .. })
        ));
    }
}
