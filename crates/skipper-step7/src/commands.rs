//! Commands of control modules, phases and transfers: which bits and words an operator
//! screen writes, taken from the blocks that read them.
//!
//! * Valves and motors have a command struct per device (`_USR_Valve_Ctrl` in `Valve_C`,
//!   `_USR_Motor_Ctrl` in `Motor_C`). `ManMode`, `SimMode` and `AlarmSupressMode` are
//!   toggles: the block flips the matching status bit and resets the command. `AlarmReset`
//!   is reset by the block too. The other bits are levels that count in manual mode only;
//!   in automatic mode the block copies the actual state into them.
//! * A phase or transfer has one command DINT, `CtrlID << 16 | operator id`, decoded by
//!   `_STD_CMD_Phase` and reset to 0 in the same scan.
//!
//! All of them get [`skipper_model::Access::Simulation`]: they work in a simulation
//! environment and are refused for a real PLC.

use std::collections::BTreeMap;

use skipper_core::DataType;
use skipper_model::{Attribute, Confirm, Instance, Operate, Template};

use crate::awl::DbLayout;

/// One command bit: PLC member (also the attribute name), function, confirmation, status
/// attribute, whether the block resets it, description.
type Bit = (
    &'static str,
    &'static str,
    Confirm,
    &'static str,
    bool,
    &'static str,
);

/// Command DB of a kind of control module.
pub struct CommandDb {
    pub db: &'static str,
    bits: &'static [Bit],
}

pub const VALVE: CommandDb = CommandDb {
    db: "Valve_C",
    bits: &[
        (
            "ManMode",
            "mode.manual",
            Confirm::Confirm,
            "Hand",
            true,
            "Switch between automatic and manual (toggle)",
        ),
        (
            "ManMain1",
            "valve.operate",
            Confirm::None,
            "Open",
            false,
            "Manual: activate the valve",
        ),
        (
            "ManMain2UppSeat",
            "valve.operate",
            Confirm::None,
            "UppSeat",
            false,
            "Manual: lift the upper seat",
        ),
        (
            "ManLowSeat",
            "valve.operate",
            Confirm::None,
            "LowSeat",
            false,
            "Manual: lift the lower seat",
        ),
        (
            "AlarmReset",
            "fault.reset",
            Confirm::None,
            "Storing",
            true,
            "Reset the fault",
        ),
        (
            "AlarmSupressMode",
            "mode.service",
            Confirm::Password,
            "Onderdrukt",
            true,
            "Switch suppression of the alarms on or off (toggle)",
        ),
        (
            "SimMode",
            "mode.service",
            Confirm::Password,
            "Simulatie",
            true,
            "Switch simulated feedback on or off (toggle)",
        ),
    ],
};

pub const MOTOR: CommandDb = CommandDb {
    db: "Motor_C",
    bits: &[
        (
            "ManMode",
            "mode.manual",
            Confirm::Confirm,
            "Hand",
            true,
            "Switch between automatic and manual (toggle)",
        ),
        (
            "ManRun",
            "motor.operate",
            Confirm::Confirm,
            "Draait",
            false,
            "Manual: run",
        ),
        (
            "ManLow",
            "motor.operate",
            Confirm::None,
            "Low",
            false,
            "Manual: low speed",
        ),
        (
            "ManRev",
            "motor.operate",
            Confirm::Confirm,
            "Rev",
            false,
            "Manual: reverse",
        ),
        (
            "AlarmReset",
            "fault.reset",
            Confirm::None,
            "Storing",
            true,
            "Reset the fault",
        ),
        (
            "AlarmSupressMode",
            "mode.service",
            Confirm::Password,
            "Onderdrukt",
            true,
            "Switch suppression of the alarms on or off (toggle)",
        ),
        (
            "SimMode",
            "mode.service",
            Confirm::Password,
            "Simulatie",
            true,
            "Switch simulated feedback on or off (toggle)",
        ),
    ],
};

/// Commands of a phase (`CtrlID << 16`), as decoded by `_STD_CMD_Phase`.
fn phase_values(o: Operate) -> Operate {
    o.value(1 << 16, "Start", Confirm::Confirm)
        .value(2 << 16, "Reset", Confirm::None)
        .value(4 << 16, "Hold", Confirm::None)
        .value(8 << 16, "Restart", Confirm::None)
        .value(32 << 16, "Finalize", Confirm::Confirm)
        .value(64 << 16, "Stop", Confirm::Confirm)
        .value(16 << 16, "Abort", Confirm::Password)
}

/// Command word of a phase of a unit; `status` is the attribute with the phase state.
pub fn phase(status: &str) -> Operate {
    phase_values(Operate::new("phase.command", Confirm::None)).status(status)
}

/// Command word of a transfer: those of a phase, plus requesting and releasing it.
pub fn transfer(status: &str) -> Operate {
    phase_values(Operate::new("xfer.command", Confirm::None))
        .value(16384 << 16, "Request / release", Confirm::Confirm)
        .status(status)
}

/// Where the command structs of one kind are: tag -> member -> (byte, bit).
pub struct Commands<'a> {
    bits: &'static [Bit],
    number: u16,
    devices: BTreeMap<&'a str, BTreeMap<&'a str, (u32, u8)>>,
    /// Offsets from the start of the struct.
    offsets: BTreeMap<&'a str, (u32, u8)>,
}

fn base(m: &BTreeMap<&str, (u32, u8)>) -> u32 {
    m.values().map(|v| v.0).min().unwrap_or(0)
}

impl<'a> Commands<'a> {
    /// `None` when the command DB is not in the sources, or lacks a command.
    pub fn find(dbs: &'a [DbLayout], c: &CommandDb) -> Option<Commands<'a>> {
        let db = dbs.iter().find(|d| d.name == c.db)?;
        let mut devices: BTreeMap<&str, BTreeMap<&str, (u32, u8)>> = BTreeMap::new();
        for m in &db.members {
            if let Some((tag, member)) = m.path.split_once('.') {
                devices
                    .entry(tag)
                    .or_default()
                    .insert(member, (m.address.start, m.address.bit));
            }
        }
        let offsets = devices
            .values()
            .find(|m| c.bits.iter().all(|b| m.contains_key(b.0)))
            .map(|m| {
                let at = base(m);
                m.iter()
                    .map(|(k, (byte, bit))| (*k, (byte - at, *bit)))
                    .collect()
            })?;
        Some(Commands {
            bits: c.bits,
            number: db.number?,
            devices,
            offsets,
        })
    }

    /// The command attributes, with parameters `cdb` and `cbase` for the struct.
    pub fn template(&self, t: Template) -> Template {
        let mut t = t.param("cdb").param("cbase");
        for (name, function, confirm, status, pulse, description) in self.bits {
            let (byte, bit) = self.offsets[name];
            let at = match byte {
                0 => "{cbase}".to_string(),
                n => format!("{{cbase+{n}}}"),
            };
            let mut o = Operate::new(*function, *confirm).status(*status);
            if *pulse {
                // Writing false does nothing in the PLC, so it is not a command.
                o = o.value(true, "", Confirm::None);
            }
            let mut a = Attribute::new(*name, DataType::Bool)
                .io(format!("DB{{cdb}}.DBX{at}.{bit}"))
                .simulated_command(o);
            a.description = (*description).into();
            t = t.attr(a);
        }
        t
    }

    /// Parameters of the object for `tag`. A device without a command struct of the
    /// expected layout gets its commands disconnected.
    pub fn instance(&self, i: Instance, tag: &str) -> Instance {
        let m = self.devices.get(tag);
        let at = m.map_or(0, base);
        let mut i = i.param("cdb", self.number).param("cbase", at);
        for (name, ..) in self.bits {
            let (byte, bit) = self.offsets[name];
            if m.and_then(|m| m.get(name)) != Some(&(at + byte, bit)) {
                i.overrides.entry((*name).to_string()).or_default().io = Some(String::new());
            }
        }
        i
    }
}
