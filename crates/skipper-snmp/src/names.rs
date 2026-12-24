//! Names for the numbers (OIDs) of the standard tables, so that an address can be read.
//!
//! Only what is useful for monitoring; everything else can be given as a number. Sources:
//! SNMPv2-MIB (RFC 3418), IF-MIB (RFC 2863), UPS-MIB (RFC 1628), HOST-RESOURCES-MIB
//! (RFC 2790) and ENTITY-SENSOR-MIB (RFC 3433).

pub const NAMES: &[(&str, &str)] = &[
    // The device itself; the index is always 0.
    ("sysDescr", "1.3.6.1.2.1.1.1"),
    ("sysUpTime", "1.3.6.1.2.1.1.3"),
    ("sysContact", "1.3.6.1.2.1.1.4"),
    ("sysName", "1.3.6.1.2.1.1.5"),
    ("sysLocation", "1.3.6.1.2.1.1.6"),
    // Ports; the index is the number of the port in the device.
    ("ifNumber", "1.3.6.1.2.1.2.1"),
    ("ifDescr", "1.3.6.1.2.1.2.2.1.2"),
    ("ifType", "1.3.6.1.2.1.2.2.1.3"),
    ("ifSpeed", "1.3.6.1.2.1.2.2.1.5"),
    ("ifAdminStatus", "1.3.6.1.2.1.2.2.1.7"),
    ("ifOperStatus", "1.3.6.1.2.1.2.2.1.8"),
    ("ifLastChange", "1.3.6.1.2.1.2.2.1.9"),
    ("ifInOctets", "1.3.6.1.2.1.2.2.1.10"),
    ("ifInDiscards", "1.3.6.1.2.1.2.2.1.13"),
    ("ifInErrors", "1.3.6.1.2.1.2.2.1.14"),
    ("ifOutOctets", "1.3.6.1.2.1.2.2.1.16"),
    ("ifOutDiscards", "1.3.6.1.2.1.2.2.1.19"),
    ("ifOutErrors", "1.3.6.1.2.1.2.2.1.20"),
    ("ifName", "1.3.6.1.2.1.31.1.1.1.1"),
    ("ifHCInOctets", "1.3.6.1.2.1.31.1.1.1.6"),
    ("ifHCOutOctets", "1.3.6.1.2.1.31.1.1.1.10"),
    ("ifHighSpeed", "1.3.6.1.2.1.31.1.1.1.15"),
    ("ifAlias", "1.3.6.1.2.1.31.1.1.1.18"),
    // UPS; the index is 0, or the number of the phase.
    ("upsIdentManufacturer", "1.3.6.1.2.1.33.1.1.1"),
    ("upsIdentModel", "1.3.6.1.2.1.33.1.1.2"),
    ("upsBatteryStatus", "1.3.6.1.2.1.33.1.2.1"),
    ("upsSecondsOnBattery", "1.3.6.1.2.1.33.1.2.2"),
    ("upsEstimatedMinutesRemaining", "1.3.6.1.2.1.33.1.2.3"),
    ("upsEstimatedChargeRemaining", "1.3.6.1.2.1.33.1.2.4"),
    ("upsBatteryVoltage", "1.3.6.1.2.1.33.1.2.5"),
    ("upsBatteryCurrent", "1.3.6.1.2.1.33.1.2.6"),
    ("upsBatteryTemperature", "1.3.6.1.2.1.33.1.2.7"),
    ("upsInputLineBads", "1.3.6.1.2.1.33.1.3.1"),
    ("upsInputFrequency", "1.3.6.1.2.1.33.1.3.3.1.2"),
    ("upsInputVoltage", "1.3.6.1.2.1.33.1.3.3.1.3"),
    ("upsOutputSource", "1.3.6.1.2.1.33.1.4.1"),
    ("upsOutputFrequency", "1.3.6.1.2.1.33.1.4.2"),
    ("upsOutputVoltage", "1.3.6.1.2.1.33.1.4.4.1.2"),
    ("upsOutputCurrent", "1.3.6.1.2.1.33.1.4.4.1.3"),
    ("upsOutputPower", "1.3.6.1.2.1.33.1.4.4.1.4"),
    ("upsOutputPercentLoad", "1.3.6.1.2.1.33.1.4.4.1.5"),
    ("upsAlarmsPresent", "1.3.6.1.2.1.33.1.6.1"),
    ("upsAlarmDescr", "1.3.6.1.2.1.33.1.6.2.1.2"),
    // Servers and appliances.
    ("hrSystemUptime", "1.3.6.1.2.1.25.1.1"),
    ("hrStorageDescr", "1.3.6.1.2.1.25.2.3.1.3"),
    ("hrStorageSize", "1.3.6.1.2.1.25.2.3.1.5"),
    ("hrStorageUsed", "1.3.6.1.2.1.25.2.3.1.6"),
    ("hrProcessorLoad", "1.3.6.1.2.1.25.3.3.1.2"),
    // Temperatures, fans and power supplies, in devices that have this table.
    ("entPhysicalName", "1.3.6.1.2.1.47.1.1.1.1.7"),
    ("entPhySensorType", "1.3.6.1.2.1.99.1.1.1.1"),
    ("entPhySensorValue", "1.3.6.1.2.1.99.1.1.1.4"),
    ("entPhySensorOperStatus", "1.3.6.1.2.1.99.1.1.1.5"),
];

/// Where the well-known alarms of a UPS are, see [`crate::health`].
pub const UPS_ALARMS: &str = "1.3.6.1.2.1.33.1.6.3";

/// The number of a name; the spelling counts.
pub fn number(name: &str) -> Option<&'static str> {
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, o)| *o)
}

/// `1.3.6.1.2.1.2.2.1.8.3` as `ifOperStatus.3`; as it is when there is no name.
pub fn readable(oid: &str) -> String {
    NAMES
        .iter()
        .find_map(|(n, o)| {
            let index = oid.strip_prefix(o)?.strip_prefix('.')?;
            Some(format!("{n}.{index}"))
        })
        .unwrap_or_else(|| oid.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for (name, oid) in NAMES {
            assert_eq!(number(name), Some(*oid));
            assert_eq!(readable(&format!("{oid}.7")), format!("{name}.7"));
        }
        // ifInOctets (…1.10) is not ifIndex 0 below …1.1.
        assert_eq!(readable("1.3.6.1.2.1.2.2.1.1.3"), "1.3.6.1.2.1.2.2.1.1.3");
        assert_eq!(readable("1.3.6.1.2.1.2.2.1.8"), "1.3.6.1.2.1.2.2.1.8");
    }
}
