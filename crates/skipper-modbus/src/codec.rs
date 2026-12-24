//! Registers to values and back.

use crate::address::{ModbusAddress, Raw};
use serde::{Deserialize, Serialize};
use skipper_core::{DataType, Value};
use thiserror::Error;

/// Order of the four bytes of a 32-bit number in two registers, with A the highest. For
/// 64-bit numbers likewise. Single registers and texts are always high byte first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WordOrder {
    /// High word first, as the standard suggests.
    #[default]
    Abcd,
    /// Low word first.
    Cdab,
    /// High word first, bytes swapped.
    Badc,
    /// Low word first, bytes swapped.
    Dcba,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CodecError {
    #[error("the device gives a value that is not a number")]
    NotANumber,
    #[error("{value} does not fit in {ty}")]
    Range { value: String, ty: String },
    #[error("value {value} cannot be written to a tag of type {ty}")]
    Mismatch { value: String, ty: DataType },
    #[error("the text is longer than {0} characters")]
    TooLong(u8),
    #[error("only plain ASCII text can be written")]
    Text,
}

/// The number itself, high byte first.
fn bytes(regs: &[u16], order: WordOrder) -> Vec<u8> {
    let mut words = regs.to_vec();
    if matches!(order, WordOrder::Cdab | WordOrder::Dcba) {
        words.reverse();
    }
    let swap = matches!(order, WordOrder::Badc | WordOrder::Dcba);
    words
        .into_iter()
        .flat_map(|w| {
            if swap {
                w.to_le_bytes()
            } else {
                w.to_be_bytes()
            }
        })
        .collect()
}

fn registers(bytes: &[u8], order: WordOrder) -> Vec<u16> {
    let swap = matches!(order, WordOrder::Badc | WordOrder::Dcba);
    let mut words: Vec<u16> = bytes
        .chunks(2)
        .map(|c| {
            let b = [c[0], c[1]];
            if swap {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            }
        })
        .collect();
    if matches!(order, WordOrder::Cdab | WordOrder::Dcba) {
        words.reverse();
    }
    words
}

/// A number from the device: whole numbers stay exact until they are scaled.
#[derive(Clone, Copy)]
enum Number {
    Whole(i128),
    Real(f64),
}

impl Number {
    #[allow(clippy::cast_precision_loss)]
    fn real(self) -> f64 {
        match self {
            Number::Whole(n) => n as f64,
            Number::Real(f) => f,
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn whole(self) -> i128 {
        match self {
            Number::Whole(n) => n,
            Number::Real(f) => f.round() as i128,
        }
    }
}

fn number(regs: &[u16], raw: Raw, order: WordOrder) -> Number {
    // One register has no word order.
    let order = if regs.len() == 1 {
        WordOrder::Abcd
    } else {
        order
    };
    let bits = bytes(regs, order)
        .into_iter()
        .fold(0u64, |a, b| a << 8 | u64::from(b));
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    match raw {
        Raw::Int => Number::Whole(i128::from(bits as u16 as i16)),
        Raw::Dint => Number::Whole(i128::from(bits as u32 as i32)),
        Raw::Lint => Number::Whole(i128::from(bits as i64)),
        Raw::Uint | Raw::Udint | Raw::Ulint => Number::Whole(i128::from(bits)),
        Raw::Real => Number::Real(f64::from(f32::from_bits(bits as u32))),
        Raw::Lreal => Number::Real(f64::from_bits(bits)),
    }
}

/// The value of an address from exactly its own registers.
pub fn decode(a: &ModbusAddress, regs: &[u16], order: WordOrder) -> Result<Value, CodecError> {
    if let (DataType::Bool, Some(b)) = (a.data_type, a.bit) {
        return Ok(Value::Bool(regs[0] >> b & 1 == 1));
    }
    let Some(raw) = a.format() else {
        return Ok(Value::String(text(regs, a.data_type)));
    };
    let mut n = number(regs, raw, order);
    if let Some(f) = a.factor {
        n = Number::Real(n.real() * f.get());
    }
    if !n.real().is_finite() {
        return Err(CodecError::NotANumber);
    }
    let range = |value: String| CodecError::Range {
        value,
        ty: a.data_type.to_string(),
    };
    macro_rules! whole {
        ($variant:ident) => {
            n.whole()
                .try_into()
                .map(Value::$variant)
                .map_err(|_| range(n.whole().to_string()))
        };
    }
    match a.data_type {
        DataType::Byte => whole!(Byte),
        DataType::Word => whole!(Word),
        DataType::DWord => whole!(DWord),
        DataType::Int => whole!(Int),
        DataType::DInt => whole!(DInt),
        DataType::Time => whole!(Time),
        #[allow(clippy::cast_possible_truncation)]
        _ => match n.real() as f32 {
            r if r.is_finite() => Ok(Value::Real(r)),
            _ => Err(range(n.real().to_string())),
        },
    }
}

fn text(regs: &[u16], ty: DataType) -> String {
    let max = match ty {
        DataType::String(n) => usize::from(n),
        _ => usize::MAX,
    };
    let b = bytes(regs, WordOrder::Abcd);
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len()).min(max);
    // Latin-1, so that any byte gives some character.
    let s: String = b[..end].iter().map(|c| char::from(*c)).collect();
    s.trim_end().to_string()
}

/// The registers to write for a value. Not for bits.
pub fn encode(a: &ModbusAddress, v: &Value, order: WordOrder) -> Result<Vec<u16>, CodecError> {
    let mismatch = || CodecError::Mismatch {
        value: v.to_string(),
        ty: a.data_type,
    };
    if let (DataType::String(max), Value::String(s)) = (a.data_type, v) {
        if !s.is_ascii() || s.contains('\0') {
            return Err(CodecError::Text);
        }
        if s.len() > usize::from(max) {
            return Err(CodecError::TooLong(max));
        }
        let mut b = s.as_bytes().to_vec();
        b.resize(usize::from(a.count()) * 2, 0);
        return Ok(registers(&b, WordOrder::Abcd));
    }
    let raw = a.format().ok_or_else(mismatch)?;
    let mut n = match (a.data_type, v) {
        (DataType::Byte, Value::Byte(x)) => Number::Whole((*x).into()),
        (DataType::Word, Value::Word(x)) => Number::Whole((*x).into()),
        (DataType::DWord, Value::DWord(x)) => Number::Whole((*x).into()),
        (DataType::Int, Value::Int(x)) => Number::Whole((*x).into()),
        (DataType::DInt, Value::DInt(x)) | (DataType::Time, Value::Time(x)) => {
            Number::Whole((*x).into())
        }
        (DataType::Real, Value::Real(x)) => Number::Real((*x).into()),
        _ => return Err(mismatch()),
    };
    if let Some(f) = a.factor {
        n = Number::Real(n.real() / f.get());
    }
    if !n.real().is_finite() {
        return Err(CodecError::NotANumber);
    }
    let range = || CodecError::Range {
        value: v.to_string(),
        ty: format!("{raw:?}").to_uppercase(),
    };
    macro_rules! whole {
        ($t:ty) => {
            <$t>::try_from(n.whole())
                .map_err(|_| range())?
                .to_be_bytes()
                .to_vec()
        };
    }
    let b = match raw {
        Raw::Int => whole!(i16),
        Raw::Uint => whole!(u16),
        Raw::Dint => whole!(i32),
        Raw::Udint => whole!(u32),
        Raw::Lint => whole!(i64),
        Raw::Ulint => whole!(u64),
        #[allow(clippy::cast_possible_truncation)]
        Raw::Real => match n.real() as f32 {
            r if r.is_finite() => r.to_be_bytes().to_vec(),
            _ => return Err(range()),
        },
        Raw::Lreal => n.real().to_be_bytes().to_vec(),
    };
    let order = if b.len() == 2 { WordOrder::Abcd } else { order };
    Ok(registers(&b, order))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> ModbusAddress {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn word_orders() {
        // 123.456 = 0x42F6E979
        for (order, regs) in [
            (WordOrder::Abcd, [0x42F6, 0xE979]),
            (WordOrder::Cdab, [0xE979, 0x42F6]),
            (WordOrder::Badc, [0xF642, 0x79E9]),
            (WordOrder::Dcba, [0x79E9, 0xF642]),
        ] {
            let v = Value::Real(123.456);
            assert_eq!(decode(&a("HR0:REAL"), &regs, order), Ok(v.clone()));
            assert_eq!(encode(&a("HR0:REAL"), &v, order), Ok(regs.to_vec()));
            // A single register is the same in every order.
            assert_eq!(decode(&a("HR0:INT"), &[0xFFFE], order), Ok(Value::Int(-2)));
        }
        let regs = [0, 0, 1, 2];
        assert_eq!(
            decode(&a("HR0(ULINT):DINT"), &regs, WordOrder::Abcd),
            Ok(Value::DInt(65538))
        );
    }

    #[test]
    fn scaling() {
        let o = WordOrder::Abcd;
        let t = a("HR0(INT*0.1)");
        assert_eq!(decode(&t, &[2305], o), Ok(Value::Real(230.5)));
        assert_eq!(encode(&t, &Value::Real(-1.5), o), Ok(vec![-15i16 as u16]));
        assert!(encode(&t, &Value::Real(4000.0), o).is_err(), "over INT");
        // Wh in the meter, kWh in Skipper.
        let e = a("IR0(ULINT*0.001):DINT");
        assert_eq!(
            decode(&e, &[0, 0, 0x98, 0x9680], o),
            Ok(Value::DInt(10_000))
        );
    }

    #[test]
    fn refuses_what_does_not_fit() {
        let o = WordOrder::Abcd;
        assert!(decode(&a("HR0(DINT):INT"), &[1, 0], o).is_err());
        assert_eq!(
            decode(&a("HR0:REAL"), &[0x7FC0, 0], o),
            Err(CodecError::NotANumber)
        );
        assert!(encode(&a("HR0:INT"), &Value::Real(1.0), o).is_err());
        assert!(encode(&a("HR0:REAL"), &Value::Real(f32::NAN), o).is_err());
    }

    #[test]
    fn texts_and_bits() {
        let o = WordOrder::Dcba;
        let t = a("HR0:STRING[5]");
        let regs = vec![0x4142, 0x4300, 0];
        assert_eq!(
            encode(&t, &Value::String("ABC".into()), o),
            Ok(regs.clone())
        );
        assert_eq!(decode(&t, &regs, o), Ok(Value::String("ABC".into())));
        assert!(encode(&t, &Value::String("ABCDEF".into()), o).is_err());
        assert_eq!(decode(&a("HR0.4"), &[0x10], o), Ok(Value::Bool(true)));
        assert_eq!(decode(&a("HR0.5"), &[0x10], o), Ok(Value::Bool(false)));
    }
}
