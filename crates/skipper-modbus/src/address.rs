//! Modbus addresses.
//!
//! `[unit/]AREA offset[.bit][(RAW[*factor])][:TYPE]`
//!
//! | Example              | Meaning                                                      |
//! |----------------------|--------------------------------------------------------------|
//! | `HR100`              | Holding register 100, counted from 0 as in the protocol      |
//! | `IR100`              | Input register 100 (read only)                               |
//! | `CO5`, `DI5`         | Coil 5, discrete input 5 (read only)                         |
//! | `HR100.3`            | Bit 3 of holding register 100 (0 = least significant)        |
//! | `40101`, `400101`    | The same as `HR100`: the notation of many manuals, from 1    |
//! | `3/HR100`            | In unit 3, for devices behind a gateway                      |
//! | `HR100(INT*0.1)`     | INT in the device, times 0.1 in Skipper                      |
//! | `HR100(LREAL):REAL`  | 64-bit in the device, shown as REAL                          |

use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;
use thiserror::Error;

/// Registers that fit in one read.
pub const MAX_READ: u16 = 125;
/// Registers that fit in one write.
pub const MAX_WRITE: u16 = 123;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Area {
    Coil,
    DiscreteInput,
    InputRegister,
    HoldingRegister,
}

impl Area {
    pub fn is_bits(self) -> bool {
        matches!(self, Area::Coil | Area::DiscreteInput)
    }

    pub fn is_writable(self) -> bool {
        matches!(self, Area::Coil | Area::HoldingRegister)
    }

    fn prefix(self) -> &'static str {
        match self {
            Area::Coil => "CO",
            Area::DiscreteInput => "DI",
            Area::InputRegister => "IR",
            Area::HoldingRegister => "HR",
        }
    }
}

/// Number format in the registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Raw {
    Int,
    Uint,
    Dint,
    Udint,
    Real,
    Lint,
    Ulint,
    Lreal,
}

impl Raw {
    pub fn registers(self) -> u16 {
        match self {
            Raw::Int | Raw::Uint => 1,
            Raw::Dint | Raw::Udint | Raw::Real => 2,
            Raw::Lint | Raw::Ulint | Raw::Lreal => 4,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Raw::Int => "INT",
            Raw::Uint => "UINT",
            Raw::Dint => "DINT",
            Raw::Udint => "UDINT",
            Raw::Real => "REAL",
            Raw::Lint => "LINT",
            Raw::Ulint => "ULINT",
            Raw::Lreal => "LREAL",
        }
    }

    fn parse(s: &str) -> Option<Raw> {
        Some(match s {
            "INT" => Raw::Int,
            "UINT" | "WORD" => Raw::Uint,
            "DINT" => Raw::Dint,
            "UDINT" | "DWORD" => Raw::Udint,
            "REAL" => Raw::Real,
            "LINT" => Raw::Lint,
            "ULINT" | "LWORD" => Raw::Ulint,
            "LREAL" => Raw::Lreal,
            _ => return None,
        })
    }

    /// The registers of a data type when the address does not say otherwise.
    fn of(t: DataType) -> Option<Raw> {
        Some(match t {
            DataType::Byte | DataType::Word => Raw::Uint,
            DataType::Int => Raw::Int,
            DataType::DWord => Raw::Udint,
            DataType::DInt | DataType::Time => Raw::Dint,
            DataType::Real => Raw::Real,
            _ => return None,
        })
    }

    fn data_type(self) -> DataType {
        match self {
            Raw::Int => DataType::Int,
            Raw::Uint => DataType::Word,
            Raw::Dint => DataType::DInt,
            Raw::Udint => DataType::DWord,
            _ => DataType::Real,
        }
    }
}

/// Value in Skipper = value in the device × this. Never zero, always finite.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Factor(f64);

impl Factor {
    pub fn get(self) -> f64 {
        self.0
    }
}

impl PartialEq for Factor {
    fn eq(&self, o: &Self) -> bool {
        self.0.to_bits() == o.0.to_bits()
    }
}

impl Eq for Factor {}

impl Hash for Factor {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.to_bits().hash(h);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModbusAddress {
    /// `None`: the unit of the device.
    pub unit: Option<u8>,
    pub area: Area,
    /// Counted from 0, as in the protocol.
    pub offset: u16,
    /// Bit of a register.
    pub bit: Option<u8>,
    /// Format in the registers when it is not the one of `data_type`.
    pub raw: Option<Raw>,
    pub factor: Option<Factor>,
    pub data_type: DataType,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AddressError {
    #[error("invalid Modbus address `{0}`")]
    Syntax(String),
    #[error("`{0}`: the number is too high")]
    Range(String),
    #[error("`{0}`: a bit of a register is 0 to 15")]
    Bit(String),
    #[error("`{0}`: a factor is a number other than 0")]
    Factor(String),
    #[error("unknown data type in `{0}`")]
    DataType(String),
    #[error("`{addr}` cannot be read as {ty}: {why}")]
    Type {
        addr: String,
        ty: DataType,
        why: &'static str,
    },
}

/// Whether a text is meant as a Modbus address; it can still be wrong.
pub fn recognise(text: &str) -> bool {
    let up = text.to_ascii_uppercase().replace(char::is_whitespace, "");
    let rest = match up.split_once('/') {
        Some((unit, rest)) if !unit.is_empty() && unit.bytes().all(|c| c.is_ascii_digit()) => rest,
        Some(_) => return false,
        None => up.as_str(),
    };
    split_area(rest).is_some()
}

/// Area, digits, and whether these count from 1 (`40001`).
fn split_area(s: &str) -> Option<(Area, &str, &str, bool)> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    for area in [
        Area::HoldingRegister,
        Area::InputRegister,
        Area::Coil,
        Area::DiscreteInput,
    ] {
        if let Some(rest) = s.strip_prefix(area.prefix()) {
            let n = digits(rest);
            return (n > 0).then(|| (area, &rest[..n], &rest[n..], false));
        }
    }
    let n = digits(s);
    if n != 5 && n != 6 {
        return None;
    }
    let area = match s.as_bytes()[0] {
        b'0' => Area::Coil,
        b'1' => Area::DiscreteInput,
        b'3' => Area::InputRegister,
        b'4' => Area::HoldingRegister,
        _ => return None,
    };
    Some((area, &s[1..n], &s[n..], true))
}

impl FromStr for ModbusAddress {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, AddressError> {
        let syntax = || AddressError::Syntax(input.to_string());
        let range = || AddressError::Range(input.to_string());
        let up: String = input
            .to_ascii_uppercase()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let (place, ty) = match up.split_once(':') {
            Some((p, t)) => {
                let t = t
                    .parse::<DataType>()
                    .map_err(|_| AddressError::DataType(input.to_string()))?;
                (p, Some(t))
            }
            None => (up.as_str(), None),
        };
        let (unit, place) = match place.split_once('/') {
            Some((u, p)) => (Some(u.parse::<u8>().map_err(|_| syntax())?), p),
            None => (None, place),
        };
        let (area, digits, rest, from_one) = split_area(place).ok_or_else(syntax)?;
        let mut offset: u32 = digits.parse().map_err(|_| range())?;
        if from_one {
            offset = offset.checked_sub(1).ok_or_else(syntax)?;
        }
        let offset = u16::try_from(offset).map_err(|_| range())?;

        let (bit, rest) = match rest.strip_prefix('.') {
            Some(r) => {
                let n = r.bytes().take_while(u8::is_ascii_digit).count();
                let bit: u8 = r[..n].parse().map_err(|_| syntax())?;
                if bit > 15 || area.is_bits() {
                    return Err(AddressError::Bit(input.to_string()));
                }
                (Some(bit), &r[n..])
            }
            None => (None, rest),
        };
        let (raw, factor) = if rest.is_empty() {
            (None, None)
        } else {
            let inner = rest
                .strip_prefix('(')
                .and_then(|r| r.strip_suffix(')'))
                .ok_or_else(syntax)?;
            let (raw, factor) = match inner.split_once('*') {
                Some((r, f)) => (r, Some(f)),
                None => (inner, None),
            };
            let raw = Raw::parse(raw).ok_or_else(|| AddressError::DataType(input.to_string()))?;
            let factor = match factor {
                Some(f) => {
                    let f: f64 = f
                        .parse()
                        .ok()
                        .filter(|f: &f64| f.is_normal())
                        .ok_or_else(|| AddressError::Factor(input.to_string()))?;
                    (f != 1.0).then_some(Factor(f))
                }
                None => None,
            };
            (Some(raw), factor)
        };
        let data_type = ty.unwrap_or_else(|| {
            if area.is_bits() || bit.is_some() {
                DataType::Bool
            } else if factor.is_some() {
                DataType::Real
            } else {
                raw.map_or(DataType::Word, Raw::data_type)
            }
        });
        let mut a = ModbusAddress {
            unit,
            area,
            offset,
            bit,
            raw,
            factor,
            data_type,
        };
        a.check(input)?;
        // The same address in one spelling.
        if a.factor.is_none() && a.raw.is_some() && a.raw == Raw::of(data_type) {
            a.raw = None;
        }
        Ok(a)
    }
}

impl ModbusAddress {
    fn check(&self, input: &str) -> Result<(), AddressError> {
        let err = |why| {
            Err(AddressError::Type {
                addr: input.to_string(),
                ty: self.data_type,
                why,
            })
        };
        let bits = self.area.is_bits() || self.bit.is_some();
        match self.data_type {
            DataType::Bool if !bits => return err("a BOOL needs the bit, as in HR100.3"),
            DataType::Bool if self.raw.is_some() => return err("a bit has no number format"),
            DataType::Bool => {}
            _ if bits => return err("it is one bit"),
            DataType::String(_) if self.raw.is_some() => return err("a text has no number format"),
            DataType::String(0) => return err("a text has at least one character"),
            DataType::String(n) if u16::from(n).div_ceil(2) > MAX_WRITE => {
                return err("a text is at most 246 characters")
            }
            DataType::String(_) => {}
            t if Raw::of(t).is_none() => return err("Modbus does not know this type"),
            _ => {}
        }
        if self.end() > 0x1_0000 {
            return Err(AddressError::Range(input.to_string()));
        }
        Ok(())
    }

    /// Format in the registers; `None` for bits and texts.
    pub fn format(&self) -> Option<Raw> {
        self.raw.or(Raw::of(self.data_type))
    }

    /// Number of registers, or of bits for coils and discrete inputs.
    pub fn count(&self) -> u16 {
        match self.data_type {
            DataType::Bool => 1,
            DataType::String(n) => u16::from(n).div_ceil(2),
            _ => self.format().map_or(1, Raw::registers),
        }
    }

    /// First register or bit after this one.
    pub fn end(&self) -> u32 {
        u32::from(self.offset) + u32::from(self.count())
    }

    /// The same place shown as another type of the same size. What is in the registers stays.
    pub fn with_data_type(self, data_type: DataType) -> ModbusAddress {
        let raw = match data_type {
            DataType::Bool | DataType::String(_) => None,
            // WORD, INT, DWORD and DINT are only another view on the same bits.
            t if self.raw.is_none() && t != DataType::Real && self.data_type != DataType::Real => {
                None
            }
            t => self
                .format()
                .filter(|r| self.factor.is_some() || Some(*r) != Raw::of(t)),
        };
        ModbusAddress {
            raw,
            data_type,
            ..self
        }
    }

    /// Without the data type.
    pub fn text(&self) -> String {
        let mut s = String::new();
        if let Some(u) = self.unit {
            s += &format!("{u}/");
        }
        s += &format!("{}{}", self.area.prefix(), self.offset);
        if let Some(b) = self.bit {
            s += &format!(".{b}");
        }
        match (self.raw, self.factor) {
            (Some(r), Some(f)) => s += &format!("({}*{})", r.name(), f.get()),
            (Some(r), None) => s += &format!("({})", r.name()),
            _ => {}
        }
        s
    }
}

impl fmt::Display for ModbusAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.text(), self.data_type)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> ModbusAddress {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn both_notations() {
        assert_eq!(p("HR100"), p("40101"));
        assert_eq!(p("hr 100"), p("400101"));
        assert_eq!(p("IR0"), p("30001"));
        assert_eq!(p("CO9"), p("00010"));
        assert_eq!(p("DI9"), p("10010"));
        assert_eq!(p("HR65535"), p("465536"));
        assert_eq!(p("3/HR7").unit, Some(3));
        assert_eq!(p("HR7.15").bit, Some(15));
        assert_eq!(p("HR7.15").data_type, DataType::Bool);
    }

    #[test]
    fn formats() {
        let a = p("HR100(INT*0.1)");
        assert_eq!((a.count(), a.data_type), (1, DataType::Real));
        assert_eq!(a.to_string(), "HR100(INT*0.1):REAL");
        assert_eq!(p("IR4(ULINT):REAL").count(), 4);
        assert_eq!(p("HR1:STRING[5]").count(), 3);
        assert_eq!(p("HR1(WORD):WORD"), p("HR1"));
        assert_eq!(p("HR1(INT*1):INT"), p("HR1:INT"));
        for s in [
            "HR1:WORD",
            "2/IR3(DINT*0.001):DINT",
            "CO3:BOOL",
            "HR8.2:BOOL",
        ] {
            assert_eq!(p(s).to_string(), s);
            assert_eq!(p(&p(s).to_string()), p(s));
        }
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "HR",
            "HR70000",
            "40000",
            "20001",
            "HR1.16",
            "CO1.2",
            "HR1:BOOL",
            "CO1:INT",
            "HR1.2:INT",
            "HR1(FOO)",
            "HR1(INT*0)",
            "HR1(INT*x)",
            "HR1(INT",
            "HR1:S5TIME",
            "HR1:STRING[250]",
            "300/HR1",
            "HR65535:REAL",
            "HR1.2(INT)",
            "x/HR1",
            "HR1junk",
        ] {
            assert!(bad.parse::<ModbusAddress>().is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn does_not_take_step7_addresses() {
        for s in [
            "DB10.DBW4",
            "I0.0",
            "C3",
            "MW20",
            "QB1",
            "T5",
            "PIW256",
            "Z3",
            "4001",
            "DIX1",
        ] {
            assert!(!recognise(s), "{s}");
        }
        for s in ["HR1", "ir 2", "3/CO1", "40001", "HR99999", "CO1:BOOL"] {
            assert!(recognise(s), "{s}");
        }
    }
}
