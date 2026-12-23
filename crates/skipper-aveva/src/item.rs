//! AVEVA I/O references (`InputSource`, `OutputDest`) to S7 addresses.
//!
//! An I/O reference is `<DI object>.<scan group>.<item>`, for example
//! `PLC01.Fast.DB110,REAL4`. The item uses the syntax of the Siemens communication
//! driver (OI.SIDIRECT / DASSIDirect / DASS7), or plain STEP 7 notation:
//!
//! | AVEVA item          | STEP 7 / Skipper      | Type   |
//! |---------------------|----------------------|--------|
//! | `DB10,X4.3`         | `DB10.DBX4.3`        | BOOL   |
//! | `DB10,B4` `BYTE4`   | `DB10.DBB4`          | BYTE   |
//! | `DB10,W4` `WORD4`   | `DB10.DBW4`          | WORD   |
//! | `DB10,INT4` `I4`    | `DB10.DBW4`          | INT    |
//! | `DB10,D4` `DWORD4`  | `DB10.DBD4`          | DWORD  |
//! | `DB10,DI4` `DINT4`  | `DB10.DBD4`          | DINT   |
//! | `DB10,REAL4` `R4`   | `DB10.DBD4`          | REAL   |
//! | `DB10,STRING4.20`   | `DB10.DBB4`          | STRING[20] |
//! | `MX10.3`, `MW20`, `MREAL20`, `I0.0`, `E0.0`, `QB4`, `PIW256` | same | |
//!
//! References to other objects (`me.Level`, `Tank1.PV`) and `---` (not connected) are
//! recognised as such.

use skipper_core::DataType;
use skipper_s7::{Area, S7Address};

/// What an `InputSource` / `OutputDest` points at.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Empty or `---`: not connected.
    None,
    /// PLC memory through a DI object.
    Io(IoRef),
    /// Another attribute in the galaxy (`me.X`, `Tank1.PV`); not PLC I/O.
    Reference(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct IoRef {
    /// DI object (the PLC connection), e.g. `PLC01`.
    pub di_object: Option<String>,
    /// Scan group (topic) of the DI object, e.g. `Fast`.
    pub scan_group: Option<String>,
    pub address: S7Address,
    /// Whether the item named its data type (`REAL4`) or only a size (`DBD4`).
    pub typed: bool,
}

/// Parse an I/O reference.
pub fn parse_source(text: &str) -> Source {
    let s = text.trim();
    if s.is_empty() || s.trim_matches(['-', '.']).is_empty() {
        return Source::None;
    }
    let segs: Vec<&str> = s.split('.').collect();
    for i in 0..segs.len() {
        let rest = segs[i..].join(".");
        if let Some((address, typed)) = parse_item(&rest) {
            let di_object = (i >= 1).then(|| segs[0].to_string());
            let scan_group = (i >= 2).then(|| segs[1..i].join("."));
            return Source::Io(IoRef {
                di_object,
                scan_group,
                address,
                typed,
            });
        }
    }
    Source::Reference(s.to_string())
}

/// `me.Status.03`: bit 3 of attribute `Status` of the same object. Returns the attribute
/// and the bit number.
pub fn bit_reference(text: &str) -> Option<(String, u8)> {
    let rest = text
        .trim()
        .strip_prefix("me.")
        .or_else(|| text.trim().strip_prefix("Me."))?;
    let (attr, bit) = rest.rsplit_once('.')?;
    if attr.is_empty()
        || attr.contains('.')
        || bit.is_empty()
        || !bit.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let n: u8 = bit.parse().ok()?;
    (n < 32).then(|| (attr.to_string(), n))
}

impl IoRef {
    /// Bit `n` of an integer in PLC memory, counted from the least significant bit as
    /// AVEVA does. S7 stores the most significant byte first, so bit 3 of the DINT at
    /// `DBD10` is `DBX13.3`.
    pub fn bit(&self, n: u8) -> Option<IoRef> {
        let size = match self.address.data_type {
            DataType::Byte | DataType::Char => 1,
            DataType::Word | DataType::Int => 2,
            DataType::DWord | DataType::DInt => 4,
            _ => return None,
        };
        let n = u32::from(n);
        if n >= size * 8 {
            return None;
        }
        let mut address = self.address.clone();
        address.start = self.address.start + size - 1 - n / 8;
        address.bit = (n % 8) as u8;
        address.data_type = DataType::Bool;
        Some(IoRef {
            address,
            typed: true,
            ..self.clone()
        })
    }
}

/// Parse one PLC item. Returns the address and whether its type was explicit.
pub fn parse_item(text: &str) -> Option<(S7Address, bool)> {
    let mut up: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    // OPC item ids of the SIDirect server carry the connection: `S7:[PLC1]DB10,INT2`.
    if let Some(i) = up.find(']') {
        if up.starts_with("S7:[") || up.starts_with('[') {
            up = up[i + 1..].to_string();
        }
    }
    if let Some(a) = sidirect(&up) {
        return Some((a, true));
    }
    let a: S7Address = up.parse().ok()?;
    // `DB10.DBD4` says only "4 bytes"; `DB10.DBD4:REAL` is typed.
    Some((a, up.contains(':')))
}

/// SIDirect syntax: `DB10,REAL4`, `MREAL20`, `MX1.0`, `IW4`, ...
fn sidirect(up: &str) -> Option<S7Address> {
    let (area, db, spec) = if let Some(rest) = up.strip_prefix("DB") {
        let (n, spec) = rest.split_once(',')?;
        (Area::DataBlock, n.parse::<u16>().ok()?, spec)
    } else {
        let areas = [
            ("PI", Area::Peripheral),
            ("PE", Area::Peripheral),
            ("PQ", Area::Peripheral),
            ("PA", Area::Peripheral),
            ("M", Area::Marker),
            ("I", Area::Input),
            ("E", Area::Input),
            ("Q", Area::Output),
            ("A", Area::Output),
        ];
        let (p, area) = areas.iter().find(|(p, _)| up.starts_with(p))?;
        (*area, 0, &up[p.len()..])
    };
    // Longest token first.
    const TOKENS: [(&str, Option<DataType>); 21] = [
        ("STRING", None),
        ("S5TIME", Some(DataType::S5Time)),
        ("DWORD", Some(DataType::DWord)),
        ("DINT", Some(DataType::DInt)),
        ("WORD", Some(DataType::Word)),
        ("BYTE", Some(DataType::Byte)),
        ("CHAR", Some(DataType::Char)),
        ("REAL", Some(DataType::Real)),
        ("TIME", Some(DataType::Time)),
        ("DATE", Some(DataType::Date)),
        ("TOD", Some(DataType::TimeOfDay)),
        ("DT", Some(DataType::DateTime)),
        ("DW", Some(DataType::DWord)),
        ("DI", Some(DataType::DInt)),
        ("INT", Some(DataType::Int)),
        ("X", Some(DataType::Bool)),
        ("B", Some(DataType::Byte)),
        ("W", Some(DataType::Word)),
        ("D", Some(DataType::DWord)),
        ("R", Some(DataType::Real)),
        ("S", None),
    ];
    let (_tok, ty, rest) = TOKENS
        .iter()
        .find_map(|(t, ty)| spec.strip_prefix(t).map(|r| (*t, *ty, r)))
        // `I` as INT only inside a DB (`DB1,I2`); `M10.3` / `I0.0` are bits.
        .or_else(|| {
            (area == Area::DataBlock)
                .then(|| {
                    spec.strip_prefix('I')
                        .map(|r| ("I", Some(DataType::Int), r))
                })
                .flatten()
        })
        .or_else(|| {
            spec.starts_with(|c: char| c.is_ascii_digit()).then_some((
                "X",
                Some(DataType::Bool),
                spec,
            ))
        })?;
    if rest.is_empty() || !rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // Arrays (`,count`) and BCD/other suffixes are not supported.
    if rest.contains(',') {
        return None;
    }
    let (start, dot) = match rest.split_once('.') {
        Some((a, b)) => (a.parse::<u32>().ok()?, Some(b.parse::<u16>().ok()?)),
        None => (rest.parse::<u32>().ok()?, None),
    };
    let (data_type, bit) = match (ty, dot) {
        (Some(DataType::Bool), Some(b)) if b <= 7 => (DataType::Bool, b as u8),
        (Some(DataType::Bool), _) => return None,
        (None, Some(len)) if (1..=254).contains(&len) => (DataType::String(len as u8), 0),
        (None, _) => return None,
        (Some(t), None) => (t, 0),
        (Some(_), Some(_)) => return None,
    };
    Some(S7Address {
        area,
        db,
        start,
        bit,
        data_type,
    })
}

/// Size letter of an address in STEP 7 notation.
pub fn size_letter(t: DataType) -> char {
    match t {
        DataType::Bool => 'X',
        t if t.byte_size() == 2 => 'W',
        t if t.byte_size() == 4 => 'D',
        _ => 'B',
    }
}

/// STEP 7 address text without data type: `DB10.DBD4`, `MX10.3`, `IW4`, `T5`.
/// `data_type` decides the size letter (the attribute's type, which may differ
/// from the type the item named).
pub fn step7(a: &S7Address, data_type: DataType) -> String {
    let size = size_letter(data_type);
    let prefix = match a.area {
        Area::Timer => return format!("T{}", a.start),
        Area::Counter => return format!("C{}", a.start),
        Area::DataBlock => format!("DB{}.DB", a.db),
        Area::Input => "I".into(),
        Area::Output => "Q".into(),
        Area::Marker => "M".into(),
        Area::Peripheral => "PI".into(),
    };
    if size == 'X' {
        format!("{prefix}X{}.{}", a.start, a.bit)
    } else {
        format!("{prefix}{size}{}", a.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io(s: &str) -> IoRef {
        match parse_source(s) {
            Source::Io(r) => r,
            other => panic!("{s}: {other:?}"),
        }
    }

    #[test]
    fn sidirect_items() {
        let cases = [
            ("DB10,X4.3", "DB10.DBX4.3", DataType::Bool),
            ("DB10,B4", "DB10.DBB4", DataType::Byte),
            ("db10,byte4", "DB10.DBB4", DataType::Byte),
            ("DB10,W4", "DB10.DBW4", DataType::Word),
            ("DB10,INT4", "DB10.DBW4", DataType::Int),
            ("DB10,I4", "DB10.DBW4", DataType::Int),
            ("DB10,D4", "DB10.DBD4", DataType::DWord),
            ("DB10,DI4", "DB10.DBD4", DataType::DInt),
            ("DB10,DINT4", "DB10.DBD4", DataType::DInt),
            ("DB10,REAL4", "DB10.DBD4", DataType::Real),
            ("DB10,R4", "DB10.DBD4", DataType::Real),
            ("DB10,STRING4.20", "DB10.DBB4", DataType::String(20)),
            ("DB10,TIME8", "DB10.DBD8", DataType::Time),
            ("DB10,DT8", "DB10.DBB8", DataType::DateTime),
            ("MX10.3", "MX10.3", DataType::Bool),
            ("M10.3", "MX10.3", DataType::Bool),
            ("MW20", "MW20", DataType::Word),
            ("MREAL20", "MD20", DataType::Real),
            ("I0.0", "IX0.0", DataType::Bool),
            ("E1.7", "IX1.7", DataType::Bool),
            ("QB4", "QB4", DataType::Byte),
            ("AW4", "QW4", DataType::Word),
            ("PIW256", "PIW256", DataType::Word),
            ("S7:[PLC1]DB10,INT2", "DB10.DBW2", DataType::Int),
        ];
        for (item, want, ty) in cases {
            let (a, typed) = parse_item(item).unwrap_or_else(|| panic!("{item}"));
            assert!(typed, "{item}");
            assert_eq!(a.data_type, ty, "{item}");
            assert_eq!(step7(&a, a.data_type), want, "{item}");
        }
    }

    #[test]
    fn step7_items() {
        let (a, typed) = parse_item("DB10.DBD4").unwrap_or_else(|| panic!());
        assert!(!typed);
        assert_eq!(step7(&a, DataType::Real), "DB10.DBD4");
        let (a, typed) = parse_item("DB10.DBD4:REAL").unwrap_or_else(|| panic!());
        assert!(typed);
        assert_eq!(a.data_type, DataType::Real);
        assert!(parse_item("T5").is_some());
    }

    #[test]
    fn refused_items() {
        for bad in [
            "DB10,X4",
            "DB10,X4.9",
            "DB10,INT4,10",
            "DB10,FOO4",
            "Level",
            "DB10",
        ] {
            assert!(parse_item(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn sources() {
        let r = io("PLC01.Fast.DB110,REAL4");
        assert_eq!(r.di_object.as_deref(), Some("PLC01"));
        assert_eq!(r.scan_group.as_deref(), Some("Fast"));
        assert_eq!(r.address.db, 110);
        let r = io("PLC01_DI.DB110.DBX2.1");
        assert_eq!(r.di_object.as_deref(), Some("PLC01_DI"));
        assert_eq!(r.scan_group, None);
        assert_eq!(r.address.bit, 1);
        let r = io("DB1,X0.0");
        assert_eq!(r.di_object, None);
        let r = io("PLC01.Fast.DB110,X2.1");
        assert_eq!((r.address.start, r.address.bit), (2, 1));
        assert_eq!(parse_source("---"), Source::None);
        assert_eq!(parse_source("---.---"), Source::None);
        assert_eq!(parse_source(""), Source::None);
        assert_eq!(
            parse_source("me.Level"),
            Source::Reference("me.Level".into())
        );
    }
}
