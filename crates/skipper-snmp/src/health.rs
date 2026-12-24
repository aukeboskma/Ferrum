//! The state of a switch or a UPS, from the standard tables every make has.
//!
//! [`Probe`] reads it, [`Health`] is the result: what the device is, its ports or its
//! battery, and the [`Problem`]s that are there now. What a problem means (an alarm, its
//! priority) is decided by the system monitoring.

use crate::address::{oid_text, parse_oid};
use crate::names;
use crate::session::{Session, SnmpError};
use crate::settings::{Role, SnmpSettings};
use crate::value::{rate, Raw};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Names, speeds and descriptions hardly change.
const NAMES_EVERY: Duration = Duration::from_secs(300);
/// More ports than any single switch or stack has.
const MAX_PORTS: usize = 2000;
/// Kinds of port with a plug: Ethernet, and two old numbers for it.
const PLUGS: [i64; 3] = [6, 62, 117];
/// A UPS on its battery is an emergency when there is less than this left.
const LOW_CHARGE_PCT: f64 = 20.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Problem {
    /// `net_silent`, `port_down`, `on_battery`, `battery_low` or `ups_fault`: the kinds of
    /// system alarm.
    pub kind: &'static str,
    /// Which port or which fault; empty when there can be only one.
    pub what: String,
    /// Why, as a code: what is wrong with the UPS, why the device cannot be read.
    pub cause: Option<&'static str>,
    /// More about it, for people: the description of the port, what is left in the battery.
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Port {
    pub index: u64,
    pub name: String,
    /// What an engineer wrote in the switch about this port.
    pub alias: String,
    pub up: bool,
    /// Switched on in the switch.
    pub enabled: bool,
    pub watched: bool,
    pub mbit: Option<f64>,
    pub in_mbit: Option<f64>,
    pub out_mbit: Option<f64>,
    /// Damaged messages per minute, in and out.
    pub errors_min: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Ups {
    /// `normal`, `battery`, `bypass`, `booster`, `reducer`, `none` or `other`.
    pub source: &'static str,
    /// `normal`, `low`, `depleted` or `unknown`.
    pub battery: &'static str,
    pub charge_pct: Option<f64>,
    pub minutes_left: Option<f64>,
    pub on_battery_s: Option<f64>,
    pub load_pct: Option<f64>,
    pub input_v: Option<f64>,
    pub temperature: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Health {
    /// Nothing until the first reading.
    pub at: Option<DateTime<Utc>>,
    pub reachable: bool,
    /// `switch`, `ups` or `other`.
    pub role: &'static str,
    pub address: String,
    pub name: String,
    pub description: String,
    pub location: String,
    pub uptime_s: Option<u64>,
    /// How often it started again since Skipper reads it.
    pub restarts: u32,
    pub ports: Vec<Port>,
    pub ups: Option<Ups>,
    /// Watched ports that the device does not have.
    pub unknown_ports: Vec<String>,
    /// Set up as a UPS, but without the standard table for it.
    pub no_ups_data: bool,
    pub problems: Vec<Problem>,
}

fn base(name: &str) -> Vec<u64> {
    names::number(name).and_then(parse_oid).unwrap_or_default()
}

fn at(name: &str, index: u64) -> Vec<u64> {
    let mut o = base(name);
    o.push(index);
    o
}

struct PortNames {
    index: u64,
    name: String,
    alias: String,
    mbit: Option<f64>,
}

type Counters = (Instant, [Raw; 4]);

/// Reads the health of one device, and remembers what it needs for the next time.
pub struct Probe {
    settings: SnmpSettings,
    ports: Vec<PortNames>,
    ports_at: Option<Instant>,
    counters: HashMap<u64, Counters>,
    pub health: Health,
}

impl Probe {
    pub fn new(settings: SnmpSettings) -> Probe {
        let health = Health {
            address: settings.host(),
            role: role_name(settings.role),
            ..Default::default()
        };
        Probe {
            settings,
            ports: Vec::new(),
            ports_at: None,
            counters: HashMap::new(),
            health,
        }
    }

    /// The device cannot be reached. What was last known of it stays.
    pub fn silent(&mut self, error: &SnmpError) {
        let h = &mut self.health;
        h.at = Some(Utc::now());
        h.reachable = false;
        h.problems = vec![Problem {
            kind: "net_silent",
            what: String::new(),
            cause: Some(error.code()),
            text: error.to_string(),
        }];
        self.counters.clear();
    }

    pub async fn read(&mut self, s: &mut Session) -> Result<(), SnmpError> {
        let first = s
            .get(&[
                at("sysUpTime", 0),
                at("sysName", 0),
                at("sysDescr", 0),
                at("sysLocation", 0),
                at("upsBatteryStatus", 0),
                at("upsOutputSource", 0),
            ])
            .await?;
        let uptime = first[0].integer().map(|t| (t / 100) as u64);
        if let (Some(now), Some(before)) = (uptime, self.health.uptime_s) {
            // The clock of the device itself starts again after 497 days.
            let around = before > u64::from(u32::MAX) / 100 - 3600;
            if now < before && !around {
                self.health.restarts += 1;
                self.ports_at = None;
                self.counters.clear();
            }
        }
        let has_ups = first[4..].iter().any(|v| v.integer().is_some());
        let is_ups = match self.settings.role {
            Role::Auto => has_ups,
            r => r == Role::Ups,
        };
        // A UPS has a network port too, but nobody wants to see it here.
        let is_switch = matches!(self.settings.role, Role::Auto | Role::Switch) && !is_ups;
        let mut problems = Vec::new();
        let ups = match is_ups && has_ups {
            true => Some(read_ups(s, &first, &mut problems).await?),
            false => None,
        };
        let (mut ports, mut unknown) = (Vec::new(), Vec::new());
        if is_switch || !self.settings.watched().is_empty() {
            (ports, unknown) = self.read_ports(s, &mut problems).await?;
        }
        let h = &mut self.health;
        *h = Health {
            at: Some(Utc::now()),
            reachable: true,
            role: match self.settings.role {
                Role::Auto if is_ups => "ups",
                // Anything with a network connection has a port or two.
                Role::Auto if ports.len() > 4 => "switch",
                Role::Auto => "other",
                r => role_name(r),
            },
            address: std::mem::take(&mut h.address),
            name: first[1].text(),
            description: first[2].text(),
            location: first[3].text(),
            uptime_s: uptime,
            restarts: h.restarts,
            ports,
            ups,
            unknown_ports: unknown,
            no_ups_data: is_ups && !has_ups,
            problems,
        };
        Ok(())
    }

    async fn read_names(&mut self, s: &mut Session) -> Result<(), SnmpError> {
        let mut columns: Vec<HashMap<u64, Raw>> = Vec::new();
        for name in [
            "ifType",
            "ifName",
            "ifDescr",
            "ifAlias",
            "ifHighSpeed",
            "ifSpeed",
        ] {
            columns.push(column(s, name).await?);
        }
        let of = |c: usize, i: u64| columns[c].get(&i);
        let text = |c: usize, i: u64| of(c, i).map(Raw::text).filter(|t| !t.is_empty());
        let mut ports: Vec<PortNames> = columns[0]
            .iter()
            .filter(|(_, t)| t.integer().is_some_and(|t| PLUGS.contains(&t)))
            .map(|(&i, _)| PortNames {
                index: i,
                name: text(1, i)
                    .or_else(|| text(2, i))
                    .unwrap_or_else(|| i.to_string()),
                alias: text(3, i).unwrap_or_default(),
                mbit: of(4, i)
                    .and_then(Raw::number)
                    .filter(|v| *v > 0.0)
                    .or_else(|| of(5, i).and_then(Raw::number).map(|v| v / 1e6)),
            })
            .collect();
        ports.sort_by_key(|p| p.index);
        self.ports = ports;
        self.ports_at = Some(Instant::now());
        Ok(())
    }

    async fn read_ports(
        &mut self,
        s: &mut Session,
        problems: &mut Vec<Problem>,
    ) -> Result<(Vec<Port>, Vec<String>), SnmpError> {
        if self.ports_at.is_none_or(|t| t.elapsed() >= NAMES_EVERY) {
            self.read_names(s).await?;
        }
        let up = column(s, "ifOperStatus").await?;
        let enabled = column(s, "ifAdminStatus").await?;
        let mut octets = [
            column(s, "ifHCInOctets").await?,
            column(s, "ifHCOutOctets").await?,
        ];
        if octets.iter().all(HashMap::is_empty) {
            // Version 1 and old devices only have the counters of 32 bits.
            octets = [
                column(s, "ifInOctets").await?,
                column(s, "ifOutOctets").await?,
            ];
        }
        let errors = [
            column(s, "ifInErrors").await?,
            column(s, "ifOutErrors").await?,
        ];
        let now = Instant::now();
        let watched = self.settings.watched();
        let mut out = Vec::with_capacity(self.ports.len());
        for p in &self.ports {
            let is = |c: &HashMap<u64, Raw>| c.get(&p.index).and_then(Raw::integer) == Some(1);
            let own = |w: &&str| w.eq_ignore_ascii_case(&p.name) || **w == p.index.to_string();
            let counters = [&octets[0], &octets[1], &errors[0], &errors[1]]
                .map(|c| c.get(&p.index).cloned().unwrap_or(Raw::Missing));
            let before = self.counters.insert(p.index, (now, counters.clone()));
            let speed = |i: usize| {
                let (t, b) = before.as_ref()?;
                rate(&(*t, b[i].clone()), &(now, counters[i].clone()))
            };
            let port = Port {
                index: p.index,
                name: p.name.clone(),
                alias: p.alias.clone(),
                up: is(&up),
                enabled: is(&enabled),
                watched: watched.iter().any(own),
                mbit: p.mbit,
                in_mbit: speed(0).map(|v| v * 8.0 / 1e6),
                out_mbit: speed(1).map(|v| v * 8.0 / 1e6),
                errors_min: speed(2).zip(speed(3)).map(|(a, b)| (a + b) * 60.0),
            };
            if port.watched && !port.up {
                problems.push(Problem {
                    kind: "port_down",
                    what: port.name.clone(),
                    cause: None,
                    text: port.alias.clone(),
                });
            }
            out.push(port);
        }
        let unknown = watched
            .iter()
            .filter(|w| {
                !self
                    .ports
                    .iter()
                    .any(|p| w.eq_ignore_ascii_case(&p.name) || **w == p.index.to_string())
            })
            .map(|w| w.to_string())
            .collect();
        Ok((out, unknown))
    }
}

fn role_name(r: Role) -> &'static str {
    match r {
        Role::Switch => "switch",
        Role::Ups => "ups",
        Role::Auto | Role::Other => "other",
    }
}

/// A column of a table with one index.
async fn column(s: &mut Session, name: &str) -> Result<HashMap<u64, Raw>, SnmpError> {
    let root = base(name);
    let rows = s.walk(&root, MAX_PORTS).await?;
    Ok(rows
        .into_iter()
        .filter(|(o, _)| o.len() == root.len() + 1)
        .filter_map(|(o, v)| Some((*o.last()?, v)))
        .collect())
}

/// The faults among the well-known alarms of a UPS. What is not here is no fault (a test
/// is running) or shows in another way (it runs on its battery).
const FAULTS: &[(u64, &str)] = &[
    (1, "battery_bad"),
    (5, "temperature"),
    (7, "output_bad"),
    (8, "overload"),
    (9, "bypass"),
    (10, "bypass_bad"),
    (13, "charger"),
    (14, "output_off"),
    (15, "system_off"),
    (16, "fan"),
    (17, "fuse"),
    (18, "general"),
    (19, "test_failed"),
    (20, "communication"),
    (22, "shutdown_pending"),
    (23, "shutdown_imminent"),
];

async fn read_ups(
    s: &mut Session,
    first: &[Raw],
    problems: &mut Vec<Problem>,
) -> Result<Ups, SnmpError> {
    let v = s
        .get(&[
            at("upsEstimatedChargeRemaining", 0),
            at("upsEstimatedMinutesRemaining", 0),
            at("upsSecondsOnBattery", 0),
            at("upsOutputPercentLoad", 1),
            at("upsInputVoltage", 1),
            at("upsBatteryTemperature", 0),
        ])
        .await?;
    let n = |i: usize| v[i].number();
    let ups = Ups {
        battery: match first[4].integer() {
            Some(2) => "normal",
            Some(3) => "low",
            Some(4) => "depleted",
            _ => "unknown",
        },
        source: match first[5].integer() {
            Some(2) => "none",
            Some(3) => "normal",
            Some(4) => "bypass",
            Some(5) => "battery",
            Some(6) => "booster",
            Some(7) => "reducer",
            _ => "other",
        },
        charge_pct: n(0),
        minutes_left: n(1),
        on_battery_s: n(2),
        load_pct: n(3),
        input_v: n(4),
        temperature: n(5),
    };
    let left = [(ups.charge_pct, "%"), (ups.minutes_left, "min")]
        .iter()
        .filter_map(|(v, unit)| v.map(|v| format!("{v} {unit}")))
        .collect::<Vec<_>>()
        .join(", ");
    let mut add = |kind, fault: Option<&'static str>| {
        problems.push(Problem {
            kind,
            what: fault.unwrap_or_default().to_string(),
            cause: fault,
            text: match fault {
                None => left.clone(),
                Some(_) => String::new(),
            },
        });
    };
    let on_battery = ups.source == "battery";
    if on_battery {
        add("on_battery", None);
    }
    let little = on_battery && ups.charge_pct.is_some_and(|c| c < LOW_CHARGE_PCT);
    if little || matches!(ups.battery, "low" | "depleted") {
        add("battery_low", None);
    }
    // Only when there are any: some devices do not have the table.
    let mut faults: Vec<&'static str> = Vec::new();
    let alarms = names::UPS_ALARMS;
    for (_, v) in s.walk(&base("upsAlarmDescr"), 50).await? {
        let Raw::Oid(o) = v else { continue };
        let number = o
            .strip_prefix(alarms)
            .and_then(|r| r.strip_prefix('.')?.parse::<u64>().ok());
        let known = FAULTS.iter().find(|(n, _)| Some(*n) == number);
        faults.extend(known.map(|(_, f)| *f));
    }
    if ups.source == "bypass" {
        faults.push("bypass");
    }
    if ups.source == "none" {
        faults.push("output_off");
    }
    faults.sort_unstable();
    faults.dedup();
    for f in faults {
        add("ups_fault", Some(f));
    }
    Ok(ups)
}

/// For the engineering screen: one object found in the device.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    /// With a name where there is one, without `snmp:`.
    pub object: String,
    pub value: String,
    pub data_type: String,
}

/// Everything below `root`, for picking tags.
pub async fn found(s: &mut Session, root: &[u64], limit: usize) -> Result<Vec<Found>, SnmpError> {
    Ok(s.walk(root, limit)
        .await?
        .into_iter()
        .filter_map(|(oid, v)| {
            Some(Found {
                object: names::readable(&oid_text(&oid)),
                value: v.text().chars().take(200).collect(),
                data_type: v.data_type()?.to_string(),
            })
        })
        .collect())
}
