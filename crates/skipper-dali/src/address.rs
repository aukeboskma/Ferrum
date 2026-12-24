//! Addresses: `dali:G17.level` for a group, `dali:1.1.2.15.level` for one lamp.
//!
//! The numbers of a lamp are cluster, router, subnet and device, as in the commissioning
//! software of the routers.

use serde::{Deserialize, Serialize};
use skipper_core::{DataType, Value};
use std::fmt;

const PREFIX: &str = "dali:";

/// One device on a DALI line: a lamp, or a panel or sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Lamp {
    pub cluster: u8,
    pub router: u8,
    pub subnet: u8,
    pub device: u8,
}

impl Lamp {
    pub fn parse(text: &str) -> Option<Lamp> {
        let mut n = text.split('.').map(number::<u8>);
        let mut next = || n.next().flatten();
        let lamp = Lamp {
            cluster: next()?,
            router: next()?,
            subnet: next()?,
            device: next()?,
        };
        let valid = lamp.cluster <= 253
            && (1..=254).contains(&lamp.router)
            && (1..=4).contains(&lamp.subnet)
            && lamp.device >= 1;
        (n.next().is_none() && valid).then_some(lamp)
    }
}

impl fmt::Display for Lamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Lamp {
            cluster,
            router,
            subnet,
            device,
        } = self;
        write!(f, "{cluster}.{router}.{subnet}.{device}")
    }
}

/// Only digits: `parse` alone also takes `+1`.
fn number<T: std::str::FromStr>(s: &str) -> Option<T> {
    let digits = !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    digits.then(|| s.parse().ok()).flatten()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Target {
    Group(u16),
    Lamp(Lamp),
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Group(g) => write!(f, "G{g}"),
            Target::Lamp(l) => l.fmt(f),
        }
    }
}

/// What to read or write of a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Point {
    /// Percentage. Of a group: the average of its lamps.
    Level,
    /// Some lamp is on.
    On,
    /// Last scene in a block, 1 to 16; 0 when the last command was not a scene.
    Scene(u8),
    /// Anything wrong: lamp, missing device, battery, overload, communication.
    Fault,
    LampFault,
    Missing,
    BatteryFault,
    /// Number of devices with a fault.
    Faults,
    /// Which devices have a fault.
    FaultList,
    /// Watt, as far as the router knows it.
    Power,
    /// The status bits as the router gives them.
    State,
}

const NAMES: &[(&str, Point)] = &[
    ("level", Point::Level),
    ("on", Point::On),
    ("fault", Point::Fault),
    ("lampfault", Point::LampFault),
    ("missing", Point::Missing),
    ("batteryfault", Point::BatteryFault),
    ("faults", Point::Faults),
    ("faultlist", Point::FaultList),
    ("power", Point::Power),
    ("state", Point::State),
];

impl Point {
    fn default_type(self) -> DataType {
        match self {
            Point::Level | Point::Power => DataType::Real,
            Point::Scene(_) | Point::Faults => DataType::Int,
            Point::FaultList => DataType::String(80),
            Point::State => DataType::DWord,
            _ => DataType::Bool,
        }
    }

    fn fits(self, t: DataType) -> bool {
        match self.default_type() {
            DataType::Real | DataType::Int => {
                matches!(t, DataType::Real | DataType::Int | DataType::DInt)
            }
            DataType::DWord => matches!(t, DataType::DWord | DataType::DInt),
            DataType::String(_) => matches!(t, DataType::String(1..)),
            own => own == t,
        }
    }

    pub fn is_writable(self) -> bool {
        matches!(self, Point::Level | Point::On | Point::Scene(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DaliAddress {
    pub target: Target,
    pub point: Point,
    pub data_type: DataType,
}

/// Whether a text is meant as an address of this kind; it can still be wrong.
pub fn recognise(text: &str) -> bool {
    text.trim_start()
        .get(..PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
}

/// One spelling for the prefix and the group letter, for patterns such as
/// `dali:G{group}.level` too. What is between braces stays as it is.
pub fn tidy(text: &str) -> String {
    let mut out = String::from(PREFIX);
    let mut depth = 0u32;
    for c in text
        .trim()
        .get(PREFIX.len()..)
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace())
    {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        // A letter with a number behind it is a group or a block; the rest is a word.
        out.push(if depth > 0 { c } else { c.to_ascii_lowercase() });
    }
    let start = PREFIX.len();
    if out[start..].starts_with('g') {
        out.replace_range(start..=start, "G");
    }
    out.replace(".b{", ".B{")
        .split('.')
        .map(|p| match p.strip_prefix('b') {
            Some(n) if number::<u32>(n).is_some() => format!("B{n}"),
            _ => p.to_string(),
        })
        .collect::<Vec<_>>()
        .join(".")
}

impl DaliAddress {
    /// `text` has no data type.
    pub fn new(text: &str, data_type: Option<DataType>) -> Result<DaliAddress, String> {
        let bad = |why: &str| format!("invalid lighting address `{}`: {why}", text.trim());
        let up = text
            .trim()
            .to_ascii_lowercase()
            .replace(char::is_whitespace, "");
        let rest = up
            .strip_prefix(PREFIX)
            .ok_or_else(|| bad("it starts with `dali:`"))?;
        let (place, name) = rest
            .rsplit_once('.')
            .ok_or_else(|| bad("it looks like `dali:G17.level` or `dali:1.1.2.15.level`"))?;
        let (target, block) = match place.strip_prefix('g') {
            Some(g) => {
                let (g, block) = match g.split_once(".b") {
                    Some((g, b)) => (g, Some(b)),
                    None => (g, None),
                };
                let g = number(g).filter(|g| (1..=16383).contains(g));
                (
                    Target::Group(g.ok_or_else(|| bad("a group is 1 to 16383"))?),
                    block,
                )
            }
            None => (
                Target::Lamp(Lamp::parse(place).ok_or_else(|| {
                    bad("a lamp is cluster.router.subnet.device, a group is G and its number")
                })?),
                None,
            ),
        };
        let group = matches!(target, Target::Group(_));
        let point = match (name, block) {
            ("scene", b) if group => {
                let b = b.map_or(Some(1), number).filter(|b| (1..=8).contains(b));
                Point::Scene(b.ok_or_else(|| bad("a block is 1 to 8"))?)
            }
            ("scene", _) => return Err(bad("only a group has a scene")),
            (_, Some(_)) => return Err(bad("only a scene is in a block")),
            _ => NAMES
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, p)| *p)
                .ok_or_else(|| bad(&format!("`{name}` is not known")))?,
        };
        match point {
            Point::State if group => return Err(bad("only a single lamp has this")),
            Point::Faults | Point::FaultList if !group => {
                return Err(bad("only a group has this"));
            }
            _ => {}
        }
        let data_type = data_type.unwrap_or(point.default_type());
        if !point.fits(data_type) {
            return Err(bad(&format!("it cannot be a {data_type}")));
        }
        Ok(DaliAddress {
            target,
            point,
            data_type,
        })
    }

    /// Without the data type.
    pub fn text(&self) -> String {
        let t = self.target;
        match self.point {
            Point::Scene(1) => format!("{PREFIX}{t}.scene"),
            Point::Scene(b) => format!("{PREFIX}{t}.B{b}.scene"),
            p => {
                let name = NAMES.iter().find(|(_, x)| *x == p).map_or("", |(n, _)| n);
                format!("{PREFIX}{t}.{name}")
            }
        }
    }

    /// The same place as another type; one that does not fit gives errors when reading.
    pub fn with_data_type(self, data_type: DataType) -> DaliAddress {
        DaliAddress { data_type, ..self }
    }

    /// A number as a value of this address.
    pub(crate) fn number(&self, n: f64) -> Result<Value, String> {
        let whole = n.round();
        let range = || format!("{n} does not fit in a {}", self.data_type);
        Ok(match self.data_type {
            DataType::Bool => Value::Bool(n != 0.0),
            DataType::Real => Value::Real(n as f32),
            DataType::Int if (-32768.0..=32767.0).contains(&whole) => Value::Int(whole as i16),
            DataType::DInt if whole.abs() <= f64::from(u32::MAX) => {
                // The status bits keep their pattern.
                Value::DInt(whole as i64 as i32)
            }
            DataType::DWord if (0.0..=f64::from(u32::MAX)).contains(&whole) => {
                Value::DWord(whole as u32)
            }
            _ => return Err(range()),
        })
    }
}

impl fmt::Display for DaliAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.text(), self.data_type)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> DaliAddress {
        DaliAddress::new(s, None).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn groups_and_lamps() {
        let x = a("DALI: g17.Level");
        assert_eq!((x.target, x.point), (Target::Group(17), Point::Level));
        assert_eq!(x.to_string(), "dali:G17.level:REAL");
        assert_eq!(a("dali:G5.scene"), a("dali:G5.B1.scene"));
        assert_eq!(a("dali:G5.b2.scene").text(), "dali:G5.B2.scene");
        assert_eq!(a("dali:1.1.2.15.on").text(), "dali:1.1.2.15.on");
        assert_eq!(a("dali:G5.faultlist").data_type, DataType::String(80));
        let int = DaliAddress::new("dali:G5.level", Some(DataType::Int));
        assert_eq!(int.map(|a| a.to_string()), Ok("dali:G5.level:INT".into()));
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "G5.level",
            "dali:G5",
            "dali:G0.level",
            "dali:G16384.level",
            "dali:G+5.level",
            "dali:G5.foo",
            "dali:G5.B9.scene",
            "dali:G5.B1.level",
            "dali:G5.state",
            "dali:1.1.2.level",
            "dali:1.1.5.1.level",
            "dali:1.1.2.0.level",
            "dali:1.1.2.3.4.level",
            "dali:1.1.2.15.scene",
            "dali:1.1.2.15.faults",
            "dali:",
        ] {
            assert!(DaliAddress::new(bad, None).is_err(), "{bad} should fail");
        }
        assert!(DaliAddress::new("dali:G5.on", Some(DataType::Real)).is_err());
        assert!(DaliAddress::new("dali:G5.level", Some(DataType::Bool)).is_err());
        assert!(!recognise("DB1.DBW2") && !recognise("dal") && recognise(" Dali:x"));
    }

    #[test]
    fn patterns_keep_their_parameters() {
        assert_eq!(
            tidy("DALI:g{Group}.B{Bl}.Scene"),
            "dali:G{Group}.B{Bl}.scene"
        );
        assert_eq!(tidy("dali:g5.b2.SCENE"), "dali:G5.B2.scene");
        assert_eq!(tidy("dali:{Lamp}.BatteryFault"), "dali:{Lamp}.batteryfault");
    }
}
