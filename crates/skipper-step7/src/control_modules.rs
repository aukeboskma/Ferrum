//! Control modules (ISA-88) of a batch PLC program: valves, motors, analog and digital in-
//! and outputs, PID controllers and flow totalisers.
//!
//! Every kind has a status DB with one struct per device, named after the device's tag:
//! `"Valve_S".PV110103` is a `"_STD_Valve_Stat"`, `"AI_S".TE110103` an `"_STD_AI_Stat"`,
//! and so on. The command DBs (`Valve_C`, ...) and the parameter DBs (`Valve_Par_...`)
//! use the same tag; parameters come from [`crate::params`].
//!
//! [`convert`] makes one template per kind and one object per device. The status is
//! read-only; valves and motors also get the commands of [`crate::commands`], which work
//! in a simulation environment only.
//! The attributes that the built-in symbols and faceplates read (`IsOpen`, `IsDicht`,
//! `Open`, `Storing`, `Draait`, `Signaal`, `PV`, the markers `Hand`, `Simulatie`,
//! `Onderdrukt`) are mapped onto the status bits; the other attributes keep
//! their PLC member names.

use std::collections::BTreeMap;

use serde::Serialize;
use skipper_core::DataType;
use skipper_model::{Attribute, AttributeOverride, EquipmentLevel, Instance, TagRole, Template};

use crate::awl::DbLayout;
use crate::commands::{self, CommandDb, Commands};
use crate::units::Options;

/// Attribute name, member in the status struct, type, role, historize, description.
type Spec = (
    &'static str,
    &'static str,
    DataType,
    Option<TagRole>,
    bool,
    &'static str,
);

/// One kind of control module.
pub struct Kind {
    /// Status DB, e.g. `Valve_S`.
    pub db: &'static str,
    pub template: &'static str,
    pub description: &'static str,
    specs: &'static [Spec],
    commands: Option<&'static CommandDb>,
}

const B: DataType = DataType::Bool;
const R: DataType = DataType::Real;
const ST: Option<TagRole> = Some(TagRole::State);
const AN: Option<TagRole> = Some(TagRole::Analog);

/// Fault and mode bits that every kind with a `_STD_..._Stat` header has.
macro_rules! common {
    () => {
        [
            ("Storing", "Fault", B, ST, true, "Any fault active (Fault)"),
            (
                "Hand",
                "Man_Mode",
                B,
                None,
                true,
                "Manual operation (Man_Mode)",
            ),
            (
                "Onderdrukt",
                "Alarm_Supress_Mode",
                B,
                None,
                true,
                "Alarms suppressed (Alarm_Supress_Mode)",
            ),
            ("HW_Fault", "HW_Fault", B, None, true, "Hardware fault"),
            (
                "UnAck_Fault",
                "UnAck_Fault",
                B,
                None,
                true,
                "Fault not acknowledged",
            ),
            ("Alloc", "Alloc", B, None, false, "Allocated"),
        ]
    };
}

const VALVE: &[Spec] = &concat_specs::<6, 13, 19>(
    common!(),
    [
        (
            "IsOpen",
            "Main_Act_FB",
            B,
            ST,
            true,
            "Open feedback (Main_Act_FB)",
        ),
        (
            "IsDicht",
            "Main_Deact_FB",
            B,
            ST,
            true,
            "Closed feedback (Main_Deact_FB)",
        ),
        ("Open", "Main1", B, ST, true, "Activated (Main1)"),
        (
            "Simulatie",
            "Sim_Mode",
            B,
            None,
            true,
            "Simulation mode (Sim_Mode)",
        ),
        (
            "UppSeat",
            "Main2_UppSeat",
            B,
            None,
            true,
            "Upper seat lift activated",
        ),
        (
            "LowSeat",
            "LowSeat",
            B,
            None,
            true,
            "Lower seat lift activated",
        ),
        (
            "UppSeat_FB",
            "UppSeat_Act_FB",
            B,
            None,
            true,
            "Upper seat lift feedback",
        ),
        (
            "LowSeat_FB",
            "LowSeat_Act_FB",
            B,
            None,
            true,
            "Lower seat lift feedback",
        ),
        ("Main_Fault", "Main_Fault", B, None, true, "Fault: main"),
        (
            "UppSeat_Fault",
            "UppSeat_Fault",
            B,
            None,
            true,
            "Fault: upper seat",
        ),
        (
            "LowSeat_Fault",
            "LowSeat_Fault",
            B,
            None,
            true,
            "Fault: lower seat",
        ),
        (
            "Main1Auto",
            "Main1Auto",
            B,
            None,
            false,
            "Main1 value in automatic mode",
        ),
        (
            "Ack_Fault",
            "Ack_Fault",
            B,
            None,
            false,
            "Fault acknowledged",
        ),
    ],
);

const MOTOR: &[Spec] = &concat_specs::<6, 11, 17>(
    common!(),
    [
        ("Draait", "Run", B, ST, true, "Running (Run)"),
        (
            "Simulatie",
            "Sim_Mode",
            B,
            None,
            true,
            "Simulation mode (Sim_Mode)",
        ),
        (
            "Fwd_FB",
            "Fwd_Act_FB",
            B,
            None,
            true,
            "Forward/run feedback",
        ),
        ("Low", "Low", B, None, true, "Running at low speed"),
        ("Rev", "Rev", B, None, true, "Running in reverse"),
        ("Rev_FB", "Rev_FB", B, None, true, "Reverse feedback"),
        (
            "Fwd_Fault",
            "Fwd_Fault",
            B,
            None,
            true,
            "Fault: forward/run",
        ),
        ("Rev_Fault", "Rev_Fault", B, None, true, "Fault: reverse"),
        (
            "RunAuto",
            "RunAuto",
            B,
            None,
            false,
            "Run value in automatic mode",
        ),
        (
            "LowSpeed_FB",
            "LowSpeed_FB",
            B,
            None,
            true,
            "Low speed feedback",
        ),
        (
            "HighSpeed_FB",
            "HighSpeed_FB",
            B,
            None,
            true,
            "High speed feedback",
        ),
    ],
);

const ANALOG: &[Spec] = &concat_specs::<6, 3, 9>(
    common!(),
    [
        (
            "PV",
            "EUValue",
            R,
            AN,
            true,
            "Value in engineering units (EUValue)",
        ),
        (
            "AutoEUValue",
            "AutoEUValue",
            R,
            None,
            false,
            "Value in automatic mode",
        ),
        (
            "OutOfRange",
            "OutOfRange_Fault",
            B,
            None,
            true,
            "Fault: raw value out of range",
        ),
    ],
);

const DIGITAL: &[Spec] = &concat_specs::<6, 3, 9>(
    common!(),
    [
        (
            "Signaal",
            "Value",
            B,
            ST,
            true,
            "Output of the control module (Value)",
        ),
        ("IOValue", "IOValue", B, None, true, "Value of the I/O"),
        (
            "AutoValue",
            "AutoValue",
            B,
            None,
            false,
            "Value in automatic mode",
        ),
    ],
);

const PID: &[Spec] = &[
    (
        "Actief",
        "Running",
        B,
        ST,
        true,
        "Controller active (Running)",
    ),
    ("FixedCVMode", "FixedCVMode", B, None, true, "Fixed output"),
    ("SP", "SP", R, AN, true, "Setpoint"),
    ("PV", "PV", R, AN, true, "Process value"),
    ("CV", "CV", R, AN, true, "Output (control value)"),
    (
        "Proportional",
        "Proportional",
        R,
        None,
        false,
        "Active set: gain [%]",
    ),
    (
        "Integral",
        "Integral",
        R,
        None,
        false,
        "Active set: integral [s]",
    ),
    (
        "Derivate",
        "Derivate",
        R,
        None,
        false,
        "Active set: derivative [s]",
    ),
];

const FQ: &[Spec] = &[
    ("Totaal", "Value", R, AN, true, "Totalised value (Value)"),
    ("Storing", "Fault", B, ST, true, "Any fault active (Fault)"),
    (
        "Hand",
        "Man_Mode",
        B,
        None,
        true,
        "Manual operation (Man_Mode)",
    ),
    (
        "Onderdrukt",
        "Alarm_Supress_Mode",
        B,
        None,
        true,
        "Alarms suppressed (Alarm_Supress_Mode)",
    ),
    ("HW_Fault", "HW_Fault", B, None, true, "Hardware fault"),
    (
        "UnAck_Fault",
        "UnAck_Fault",
        B,
        None,
        true,
        "Fault not acknowledged",
    ),
];

const fn concat_specs<const A: usize, const N: usize, const T: usize>(
    a: [Spec; A],
    b: [Spec; N],
) -> [Spec; T] {
    let mut out = [a[0]; T];
    let mut i = 0;
    while i < A {
        out[i] = a[i];
        i += 1;
    }
    while i < T {
        out[i] = b[i - A];
        i += 1;
    }
    out
}

/// The kinds Skipper knows, in the order they appear in the import file.
pub const KINDS: &[Kind] = &[
    Kind {
        db: "Valve_S",
        template: "TP_Klep",
        description: "Valve (status struct _STD_Valve_Stat)",
        specs: VALVE,
        commands: Some(&commands::VALVE),
    },
    Kind {
        db: "Motor_S",
        template: "TP_Motor",
        description: "Motor or pump (status struct _STD_Motor_Stat)",
        specs: MOTOR,
        commands: Some(&commands::MOTOR),
    },
    Kind {
        db: "AI_S",
        template: "TP_AI",
        description: "Analog input (status struct _STD_AI_Stat)",
        specs: ANALOG,
        commands: None,
    },
    Kind {
        db: "AO_S",
        template: "TP_AO",
        description: "Analog output (status struct _STD_AO_Stat)",
        specs: ANALOG,
        commands: None,
    },
    Kind {
        db: "DI_S",
        template: "TP_DI",
        description: "Digital input (status struct _STD_DI_Stat)",
        specs: DIGITAL,
        commands: None,
    },
    Kind {
        db: "DO_S",
        template: "TP_DO",
        description: "Digital output (status struct _STD_DO_Stat)",
        specs: DIGITAL,
        commands: None,
    },
    Kind {
        db: "PID_S",
        template: "TP_PID",
        description: "PID controller (status struct _STD_PID_Stat)",
        specs: PID,
        commands: None,
    },
    Kind {
        db: "FQ_S",
        template: "TP_FQ",
        description: "Flow totaliser (status struct _STD_FQ_Stat)",
        specs: FQ,
        commands: None,
    },
];

/// What [`convert`] found per kind.
#[derive(Debug, Clone, Default, Serialize)]
pub struct KindReport {
    pub template: String,
    pub db: String,
    /// Objects made.
    pub objects: usize,
    /// Structs named `Spare...` (not a device).
    pub spares: Vec<String>,
    /// The status DB is not in the AWL sources.
    pub db_missing: bool,
    /// Objects whose struct lacks some members (those attributes are disconnected).
    pub incomplete: Vec<String>,
    /// Tags that an earlier kind already has: the object is named `<tag>_<kind>`, e.g. a
    /// flow meter that is both an analog input and a totaliser becomes `FT100101_FQ`.
    pub renamed: Vec<String>,
    /// Object name per tag (tag in upper case), e.g. `FT100101` -> `FT100101_FQ`.
    pub names: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Conversion {
    pub templates: Vec<Template>,
    pub instances: Vec<Instance>,
    #[serde(skip)]
    pub report: Vec<KindReport>,
}

impl Conversion {
    /// Name of the object for `tag` of the kind with status DB `db` (e.g. `FQ_S`), ignoring
    /// case: `("FQ_S", "ft100101")` -> `FT100101_FQ` when the tag is also an analog input.
    pub fn object_name(&self, db: &str, tag: &str) -> Option<&str> {
        let k = self.report.iter().find(|k| k.db.eq_ignore_ascii_case(db))?;
        k.names.get(&tag.to_ascii_uppercase()).map(String::as_str)
    }
}

fn letter(dt: DataType) -> &'static str {
    match dt {
        DataType::Bool => "X",
        DataType::Int | DataType::Word => "W",
        _ => "D",
    }
}

fn pattern(dt: DataType, rel: u32, bit: u8) -> String {
    let at = if rel == 0 {
        "{base}".to_string()
    } else {
        format!("{{base+{rel}}}")
    };
    match dt {
        DataType::Bool => format!("DB{{db}}.DBX{at}.{bit}"),
        _ => format!("DB{{db}}.DB{}{at}", letter(dt)),
    }
}

fn absolute(dt: DataType, db: u16, start: u32, bit: u8) -> String {
    match dt {
        DataType::Bool => format!("DB{db}.DBX{start}.{bit}"),
        _ => format!("DB{db}.DB{}{start}", letter(dt)),
    }
}

fn set_io(inst: &mut Instance, attr: &str, io: String) {
    inst.overrides.insert(
        attr.to_string(),
        AttributeOverride {
            io: Some(io),
            ..Default::default()
        },
    );
}

/// Templates and objects for every control module in the status DBs of `dbs`.
pub fn convert(dbs: &[DbLayout], opts: &Options) -> Conversion {
    let mut out = Conversion::default();
    let mut names = std::collections::HashSet::new();
    for kind in KINDS {
        let mut rep = KindReport {
            template: kind.template.into(),
            db: kind.db.into(),
            ..KindReport::default()
        };
        let Some((db, num)) = dbs
            .iter()
            .find(|d| d.name == kind.db)
            .and_then(|d| Some((d, d.number?)))
        else {
            rep.db_missing = true;
            out.report.push(rep);
            continue;
        };
        // Members per device struct, in DB order: tag -> member -> (start, bit).
        let mut order: Vec<&str> = Vec::new();
        let mut devices: BTreeMap<&str, BTreeMap<&str, (u32, u8)>> = BTreeMap::new();
        for m in &db.members {
            let Some((tag, member)) = m.path.split_once('.') else {
                continue;
            };
            let e = devices.entry(tag).or_insert_with(|| {
                order.push(tag);
                BTreeMap::new()
            });
            e.insert(member, (m.address.start, m.address.bit));
        }
        // Offsets relative to the start of the struct, from the first complete device.
        let base_of = |m: &BTreeMap<&str, (u32, u8)>| m.values().map(|v| v.0).min().unwrap_or(0);
        let reference = order
            .iter()
            .map(|t| &devices[t])
            .find(|m| kind.specs.iter().all(|s| m.contains_key(s.1)));
        let Some(reference) = reference else {
            out.report.push(rep);
            continue;
        };
        let rbase = base_of(reference);
        let mut t = Template::new(kind.template, EquipmentLevel::ControlModule)
            .param("db")
            .param("base");
        t.description = kind.description.into();
        for (name, member, dt, role, hist, desc) in kind.specs {
            let (start, bit) = reference[member];
            let mut a = Attribute::new(*name, *dt).io(pattern(*dt, start - rbase, bit));
            if let Some(r) = role {
                a = a.role(*r);
            }
            if *hist {
                a = a.historize();
            }
            a.description = (*desc).into();
            t = t.attr(crate::cm_alarms::with_alarm(kind.template, a));
        }
        let commands = kind.commands.and_then(|c| Commands::find(dbs, c));
        if let Some(c) = &commands {
            t = c.template(t);
        }
        out.templates.push(t);

        for tag in order {
            if tag.to_ascii_lowercase().starts_with("spare") {
                rep.spares.push(tag.to_string());
                continue;
            }
            let m = &devices[tag];
            let base = base_of(m);
            let mut name = tag.to_string();
            if !names.insert(name.clone()) {
                name = format!("{tag}_{}", kind.template.trim_start_matches("TP_"));
                names.insert(name.clone());
                rep.renamed.push(name.clone());
            }
            rep.names.insert(tag.to_ascii_uppercase(), name.clone());
            let mut i = Instance::new(&name, kind.template)
                .on_device(&opts.device)
                .param("db", num)
                .param("base", base);
            i.parent.clone_from(&opts.area);
            let mut incomplete = false;
            for (name, member, dt, ..) in kind.specs {
                let want = m.get(member).map(|&(s, b)| absolute(*dt, num, s, b));
                let (rs, rb) = reference[member];
                let templ = absolute(*dt, num, base + (rs - rbase), rb);
                match want {
                    None => {
                        set_io(&mut i, name, String::new());
                        incomplete = true;
                    }
                    Some(w) if w != templ => set_io(&mut i, name, w),
                    _ => {}
                }
            }
            if let Some(c) = &commands {
                i = c.instance(i, tag);
            }
            if incomplete {
                rep.incomplete.push(name.clone());
            }
            out.instances.push(i);
            rep.objects += 1;
        }
        out.report.push(rep);
    }
    out
}
