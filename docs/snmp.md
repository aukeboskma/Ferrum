# Switches and UPSes over SNMP

Skipper reads network switches and UPSes over SNMP, so that a fallen port or a power cut is on
the page **System** and in the alarm list, next to the servers. This needs no tags. What has to
be logged or shown in a display can be a tag as well.

![A switch with a port that is down, and a UPS on its battery](images/snmp-system.png)

It works with every make that has the standard tables: the ports of a switch (IF-MIB) and the
battery of a UPS (UPS-MIB, RFC 1628). Many UPSes only have the tables of their own make; pick
those values as tags.

## Before you start

In the switch or UPS:

- switch SNMP on, **read only**. Prefer version 3 with a user and encryption: versions 1 and 2c
  send everything, the community included, readable over the network;
- allow the addresses of both PLC servers. The active one reads; after a switch-over the other.
  The port is UDP 161.

## Add a device

In the engineering screen, on the tab **PLCs**, choose **New** and set **Kind of device** to
*SNMP (switches, UPSes)*.

| Setting | Meaning |
|---|---|
| IP address | Address or host name, `:port` when it is not 161 |
| What it is | Switch, UPS or something else; *find out* looks at the tables the device has |
| SNMP version | 1, 2c or 3 |
| Community | For 1 and 2c |
| User, login with, password | For 3: MD5, SHA-1, SHA-256 or SHA-512, as set in the device |
| Encryption, its password | For 3: AES-128, AES-256, DES or none. AES-256 needs SHA-256 or SHA-512 |
| Ports that must be up | Names or numbers, with commas. Only these ports give an alarm |
| Read the state every (s) | For the page System; tags follow their scan group |
| Wait for an answer (ms) | Every question is asked three times |

**Read the device…** shows what the device says about itself. For a switch it lists the ports:
tick the ones with a PLC, a server or another switch behind them, or take all that are up now.
Then save and deploy.

The community and passwords are stored encrypted, for this address and user only: after a
change of either, type them again. See `[secrets]` in the runtime configuration.

## System alarms

| Alarm | Priority | When |
|---|---|---|
| Switch or UPS gives no answer | 400 | Three tries without an answer, or a login that is refused |
| Port of a switch down | 500 | A port that must be up |
| UPS on its battery | 300 | With the charge and the minutes left |
| Battery of a UPS almost empty | 200 | The UPS says so, or less than 20 % is left while on battery |
| Fault in a UPS | 400 | What the UPS reports: battery, overload, temperature, bypass, charger, fan |

Priorities, and whether an alarm is on, are set on the page System under *Limits and alarms*.
They are mailed with the topic *System alarms*. While a device gives no answer its other alarms
stay as they were: nothing is known about them. When everything goes silent at once, look for the
switch that is between them and Skipper.

## Tags

**Pick tags…** shows what the device offers with its value now, and puts what you choose in the
I/O list. An address can also be typed, with parameters if needed: `snmp:ifOperStatus.{port}`.

| Address | Value |
|---|---|
| `snmp:ifOperStatus.3` | BOOL: port 3 is up (a BOOL is true when the device gives 1) |
| `snmp:ifHCInOctets.3(rate*8)` | REAL: a counter as speed per second, here in bit/s |
| `snmp:upsEstimatedChargeRemaining.0` | DINT: as the device gives it |
| `snmp:upsBatteryVoltage.0(*0.1)` | REAL: with a factor |
| `snmp:upsOutputSource.0(=5)` | BOOL: the value is 5, on battery |
| `snmp:1.3.6.1.4.1.99999.1.2.0` | Any number (OID), such as the tables of the make itself |

The names are in `crates/skipper-snmp/src/names.rs`; everything else goes by number. Numbers of
ports can change when a module is added to a switch, so check the tags after that.

## Not supported

- **Writing**: Skipper never changes anything in a switch or a UPS.
- **Traps**: Skipper asks, the device does not have to know Skipper. A change is seen within the
  interval above.
- Shutting down servers when a battery runs empty.

## Try it without a device

```sh
cargo run -p skipper-snmp --example demo_devices -- 1610
```

This starts a switch on `127.0.0.1:1610` and a UPS on port 1611, community `demo`. Type `mains`,
`port 3`, `fault` or `silent` to make something happen, and again to end it.

Tested with these, and version 3 against the SNMP agent of Linux (all four ways to log in, AES-128,
DES and no encryption). AES-256 and a real switch or UPS were not tested yet.
