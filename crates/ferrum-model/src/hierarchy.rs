//! ISA-95 / ISA-88 equipment hierarchy.
//!
//! ```text
//! Enterprise > Site > Area > ProcessCell > Unit > EquipmentModule > ControlModule
//! ```
//!
//! ISA-95 covers the levels down to `ProcessCell` (and `Unit` for production
//! lines); ISA-88 adds the physical model below it. A child must always be on
//! a lower level than its parent; levels may be skipped (an equipment module
//! directly in a process cell is allowed, as is a control module in a unit).
//! Two levels may also contain their own: a control module can be made up of others (ISA-88),
//! and an area can be divided into areas.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EquipmentLevel {
    Enterprise,
    Site,
    Area,
    ProcessCell,
    Unit,
    EquipmentModule,
    ControlModule,
}

impl EquipmentLevel {
    /// Whether `child` may be placed directly below `self`.
    pub fn may_contain(self, child: EquipmentLevel) -> bool {
        child > self || (self == child && matches!(self, Self::Area | Self::ControlModule))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            EquipmentLevel::Enterprise => "enterprise",
            EquipmentLevel::Site => "site",
            EquipmentLevel::Area => "area",
            EquipmentLevel::ProcessCell => "process_cell",
            EquipmentLevel::Unit => "unit",
            EquipmentLevel::EquipmentModule => "equipment_module",
            EquipmentLevel::ControlModule => "control_module",
        }
    }
}

impl fmt::Display for EquipmentLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EquipmentLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let k = s.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        Ok(match k.as_str() {
            "enterprise" => EquipmentLevel::Enterprise,
            "site" => EquipmentLevel::Site,
            "area" => EquipmentLevel::Area,
            "process_cell" | "processcell" => EquipmentLevel::ProcessCell,
            "unit" => EquipmentLevel::Unit,
            "equipment_module" | "em" => EquipmentLevel::EquipmentModule,
            "control_module" | "cm" => EquipmentLevel::ControlModule,
            _ => return Err(format!("unknown equipment level `{s}`")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_and_parsing() {
        assert!(EquipmentLevel::Unit.may_contain(EquipmentLevel::ControlModule));
        assert!(!EquipmentLevel::Unit.may_contain(EquipmentLevel::Area));
        assert!(!EquipmentLevel::Unit.may_contain(EquipmentLevel::Unit));
        assert!(EquipmentLevel::Area.may_contain(EquipmentLevel::Area));
        assert!(EquipmentLevel::ControlModule.may_contain(EquipmentLevel::ControlModule));
        assert!(!EquipmentLevel::ControlModule.may_contain(EquipmentLevel::Unit));
        assert_eq!("Process Cell".parse(), Ok(EquipmentLevel::ProcessCell));
        assert_eq!("CM".parse(), Ok(EquipmentLevel::ControlModule));
    }
}
