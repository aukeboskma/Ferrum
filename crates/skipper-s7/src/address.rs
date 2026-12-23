//! STEP 7 absolute addresses, as an engineer types them in SIMATIC Manager or TIA Portal.
//!
//! Both English and German mnemonics are accepted:
//!
//! | Example            | Meaning                                  |
//! |--------------------|------------------------------------------|
//! | `DB10.DBX4.0`      | DB10, byte 4, bit 0 (BOOL)               |
//! | `DB10.DBB4`        | DB10, byte 4 (BYTE)                      |
//! | `DB10.DBW4:INT`    | DB10, word at byte 4 read as INT         |
//! | `DB10.DBD8:REAL`   | DB10, double word at byte 8 read as REAL |
//! | `DB10.DBB20:STRING[32]` | S7 string starting at byte 20       |
//! | `M10.3`, `MW20`    | Bit memory (Merker)                      |
//! | `I0.0` / `E0.0`    | Input (process image)                    |
//! | `Q4.1` / `A4.1`    | Output (process image)                   |
//! | `PIW256` / `PEW256`| Peripheral input word                    |
//! | `T5`, `C3` / `Z3`  | Timer, counter                           |
//!
//! The part after `:` sets the data type. Without it the size letter decides
//! (`X` = BOOL, `B` = BYTE, `W` = WORD, `D` = DWORD).

use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Memory area in the PLC. The discriminant is the S7Comm area code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Area {
    /// Peripheral I/O (PI/PQ). Bypasses the process image.
    Peripheral = 0x80,
    Input = 0x81,
    Output = 0x82,
    Marker = 0x83,
    DataBlock = 0x84,
    Counter = 0x1C,
    Timer = 0x1D,
}

impl Area {
    pub fn code(self) -> u8 {
        self as u8
    }

    /// Timers and counters are addressed per element, not per byte.
    pub fn is_element_addressed(self) -> bool {
        matches!(self, Area::Timer | Area::Counter)
    }
}

/// A fully resolved S7 address with its data type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct S7Address {
    pub area: Area,
    /// DB number; 0 for every other area.
    pub db: u16,
    /// Byte offset (or element number for timers and counters).
    pub start: u32,
    /// Bit number 0..=7, only meaningful for `BOOL`.
    pub bit: u8,
    pub data_type: DataType,
}

impl S7Address {
    /// Number of bytes that must be read to get this value.
    pub fn byte_len(&self) -> u32 {
        self.data_type.byte_size() as u32
    }

    /// Exclusive end byte, used by the read planner.
    pub fn end(&self) -> u32 {
        self.start + self.byte_len()
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AddressError {
    #[error("invalid S7 address `{0}`")]
    Syntax(String),
    #[error("bit number must be 0..7 in `{0}`")]
    BitRange(String),
    #[error("data type {ty} does not fit size `{size}` in `{addr}`")]
    TypeSize {
        addr: String,
        size: char,
        ty: DataType,
    },
    #[error("unknown data type in `{0}`")]
    DataType(String),
}

impl FromStr for S7Address {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        parse(input)
    }
}

fn parse(input: &str) -> Result<S7Address, AddressError> {
    let syntax = || AddressError::Syntax(input.to_string());
    let (addr, ty) = match input.split_once(':') {
        Some((a, t)) => (
            a.trim(),
            Some(
                t.parse::<DataType>()
                    .map_err(|_| AddressError::DataType(input.to_string()))?,
            ),
        ),
        None => (input.trim(), None),
    };
    let up = addr.to_ascii_uppercase().replace(' ', "");

    // DBn.DB<size><offset>[.bit]
    if let Some(rest) = up.strip_prefix("DB") {
        let (dbnum, member) = rest.split_once('.').ok_or_else(syntax)?;
        let db: u16 = dbnum.parse().map_err(|_| syntax())?;
        let member = member.strip_prefix("DB").ok_or_else(syntax)?;
        return build(input, Area::DataBlock, db, member, ty);
    }

    // Timers and counters: T5, C3 / Z3
    for (prefix, area) in [
        ("T", Area::Timer),
        ("C", Area::Counter),
        ("Z", Area::Counter),
    ] {
        if let Some(n) = up.strip_prefix(prefix) {
            if let Ok(n) = n.parse::<u32>() {
                let data_type = match (area, ty) {
                    (_, Some(t)) if t.byte_size() == 2 => t,
                    (_, Some(t)) => {
                        return Err(AddressError::TypeSize {
                            addr: input.to_string(),
                            size: 'W',
                            ty: t,
                        })
                    }
                    (Area::Timer, None) => DataType::S5Time,
                    _ => DataType::Word,
                };
                return Ok(S7Address {
                    area,
                    db: 0,
                    start: n,
                    bit: 0,
                    data_type,
                });
            }
        }
    }

    // Order matters: two-letter prefixes first.
    let areas = [
        ("PI", Area::Peripheral),
        ("PE", Area::Peripheral),
        ("PQ", Area::Peripheral),
        ("PA", Area::Peripheral),
        ("I", Area::Input),
        ("E", Area::Input),
        ("Q", Area::Output),
        ("A", Area::Output),
        ("M", Area::Marker),
    ];
    for (prefix, area) in areas {
        if let Some(member) = up.strip_prefix(prefix) {
            if area == Area::Peripheral && !member.starts_with(['B', 'W', 'D']) {
                // Peripheral access is byte-oriented only.
                return Err(syntax());
            }
            return build(input, area, 0, member, ty);
        }
    }
    Err(syntax())
}

/// Parse `<size><offset>[.bit]` such as `X4.0`, `W10`, or a bare `4.0` (bit).
fn build(
    input: &str,
    area: Area,
    db: u16,
    member: &str,
    ty: Option<DataType>,
) -> Result<S7Address, AddressError> {
    let syntax = || AddressError::Syntax(input.to_string());
    let (size, rest) = match member.chars().next() {
        Some(c @ ('X' | 'B' | 'W' | 'D')) => (c, &member[1..]),
        Some(c) if c.is_ascii_digit() => ('X', member),
        _ => return Err(syntax()),
    };
    let (start, bit) = match rest.split_once('.') {
        Some((b, bit)) if size == 'X' => {
            let bit: u8 = bit.parse().map_err(|_| syntax())?;
            if bit > 7 {
                return Err(AddressError::BitRange(input.to_string()));
            }
            (b.parse::<u32>().map_err(|_| syntax())?, bit)
        }
        Some(_) => return Err(syntax()),
        None if size == 'X' => return Err(syntax()),
        None => (rest.parse::<u32>().map_err(|_| syntax())?, 0),
    };
    let default = match size {
        'X' => DataType::Bool,
        'B' => DataType::Byte,
        'W' => DataType::Word,
        _ => DataType::DWord,
    };
    let data_type = match ty {
        None => default,
        Some(t) => {
            let ok = match size {
                'X' => t == DataType::Bool,
                // Strings and DATE_AND_TIME start at a byte address and span more bytes.
                'B' => matches!(
                    t,
                    DataType::Byte | DataType::Char | DataType::String(_) | DataType::DateTime
                ),
                'W' => t != DataType::Bool && t.byte_size() == 2,
                _ => t.byte_size() == 4,
            };
            if !ok {
                return Err(AddressError::TypeSize {
                    addr: input.to_string(),
                    size,
                    ty: t,
                });
            }
            t
        }
    };
    Ok(S7Address {
        area,
        db,
        start,
        bit,
        data_type,
    })
}

impl fmt::Display for S7Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = match self.data_type {
            DataType::Bool => 'X',
            t if t.byte_size() == 2 => 'W',
            t if t.byte_size() == 4 => 'D',
            _ => 'B',
        };
        let default_type = match size {
            'X' => DataType::Bool,
            'W' => DataType::Word,
            'D' => DataType::DWord,
            _ => DataType::Byte,
        };
        match self.area {
            Area::Timer => write!(f, "T{}", self.start)?,
            Area::Counter => write!(f, "C{}", self.start)?,
            area => {
                let prefix = match area {
                    Area::DataBlock => format!("DB{}.DB", self.db),
                    Area::Input => "I".into(),
                    Area::Output => "Q".into(),
                    Area::Marker => "M".into(),
                    _ => "PI".into(),
                };
                if size == 'X' {
                    write!(f, "{prefix}X{}.{}", self.start, self.bit)?;
                } else {
                    write!(f, "{prefix}{size}{}", self.start)?;
                }
            }
        }
        let implicit = match self.area {
            Area::Timer => self.data_type == DataType::S5Time,
            Area::Counter => self.data_type == DataType::Word,
            _ => self.data_type == default_type,
        };
        if !implicit {
            write!(f, ":{}", self.data_type)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> S7Address {
        match s.parse() {
            Ok(a) => a,
            Err(e) => panic!("{s}: {e}"),
        }
    }

    #[test]
    fn db_addresses() {
        let a = p("DB10.DBX4.3");
        assert_eq!(
            (a.area, a.db, a.start, a.bit, a.data_type),
            (Area::DataBlock, 10, 4, 3, DataType::Bool)
        );
        assert_eq!(p("db10.dbw4").data_type, DataType::Word);
        assert_eq!(p("DB10.DBD8:REAL").data_type, DataType::Real);
        assert_eq!(p("DB1.DBB20:STRING[32]").byte_len(), 34);
        assert_eq!(p("DB1.DBW2:int").data_type, DataType::Int);
    }

    #[test]
    fn english_and_german_mnemonics() {
        assert_eq!(p("I0.1"), p("E0.1"));
        assert_eq!(p("QW4"), p("AW4"));
        assert_eq!(p("PIW256"), p("PEW256"));
        assert_eq!(p("C3"), p("Z3"));
        assert_eq!(p("M10.7").area, Area::Marker);
        assert_eq!(p("MD20:REAL").data_type, DataType::Real);
        assert_eq!(p("T5").area, Area::Timer);
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "DB10.DBX4",
            "DB10.DBX4.8",
            "DB10.DBW4.1",
            "DBX.DBX1.0",
            "X1",
            "M",
            "PI0.0",
            "DB10.DBW4:REAL",
            "MD4:INT",
            "DB1.DBX0.0:INT",
            "MW2:FOO",
        ] {
            assert!(bad.parse::<S7Address>().is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn display_roundtrips() {
        for s in [
            "DB10.DBX4.3",
            "DB10.DBW4:INT",
            "DB1.DBB20:STRING[32]",
            "MD20:REAL",
            "IX0.1",
            "QB3",
            "PIW256",
            "T5",
            "C3",
            "DB2.DBD0",
        ] {
            let a = p(s);
            assert_eq!(p(&a.to_string()), a, "{s} -> {a}");
        }
    }
}
