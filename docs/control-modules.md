# Control modules from a STEP 7 program

`skipper step7 --units` also makes the control modules
(ISA-88) of the PLC program: valves, motors, analog and digital in- and outputs, PID
controllers and flow totalisers. The code is in `crates/skipper-step7/src/control_modules.rs`.

## Where the status comes from

Each kind has a global status DB with one struct per device, named after the device's tag:

| Status DB | Struct type       | Template   | Faceplate     |
|-----------|-------------------|------------|---------------|
| `Valve_S` | `_STD_Valve_Stat` | `TP_Klep`  | `TP Klep`     |
| `Motor_S` | `_STD_Motor_Stat` | `TP_Motor` | `TP Motor`    |
| `AI_S`    | `_STD_AI_Stat`    | `TP_AI`    | `TP Meting`   |
| `AO_S`    | `_STD_AO_Stat`    | `TP_AO`    | `TP Meting`   |
| `DI_S`    | `_STD_DI_Stat`    | `TP_DI`    | `TP Signaal`  |
| `DO_S`    | `_STD_DO_Stat`    | `TP_DO`    | `TP Signaal`  |
| `PID_S`   | `_STD_PID_Stat`   | `TP_PID`   | `TP Regelaar` |
| `FQ_S`    | `_STD_FQ_Stat`    | `TP_FQ`    | `TP Teller`   |

Every struct becomes one object, named after the tag (for example `PV300621`), with the
template parameters `db` and `base` (the first byte of the struct). The offsets inside the
struct are taken from the first device of that DB, so nothing is guessed: a kind whose DB is
not in the AWL sources is reported and skipped, and a struct that lacks a member gets that
attribute disconnected. Structs named `Spare...` are skipped. When a tag is in two status DBs
(a flow meter that is both an analog input and a totaliser), the second object gets the kind
as suffix: `FT100101_FQ`.

## Attributes

The attributes that the symbols and faceplates read have the names those use:

* Valve: `IsOpen` (`Main_Act_FB`), `IsDicht` (`Main_Deact_FB`), `Open` (`Main1`), `Storing`
  (`Fault`), seat lifts, and the fault bits per part.
* Motor: `Draait` (`Run`), `Fwd_FB`, `Low`, `Rev`, `Storing`, fault bits.
* AI/AO: `PV` (`EUValue`), `AutoEUValue`, `OutOfRange`.
* DI/DO: `Signaal` (`Value`), `IOValue`, `AutoValue`.
* PID: `Actief` (`Running`), `SP`, `PV`, `CV`, `FixedCVMode` and the active gain, integral
  and derivative time.
* FQ: `Totaal` (`Value`).
* All but PID: `Hand` (`Man_Mode`), `Onderdrukt` (`Alarm_Supress_Mode`), `HW_Fault`,
  `UnAck_Fault`, `Alloc`; valves and motors also `Simulatie` (`Sim_Mode`).

Valves and motors also get their commands from `Valve_C` and `Motor_C`: `ManMode`, `AlarmReset`,
`SimMode`, `AlarmSupressMode`, and `ManMain1`, `ManMain2UppSeat`, `ManLowSeat` or `ManRun`, `ManLow`,
`ManRev`. They work in a simulation environment only, see [operating.md](operating.md). Everything
else is read-only. The parameters
(`Valve_Par_...`) come from `skipper step7 --parameters`, as objects named `<tag>_Par`; with `--units` in the
same command they go under the control module, see [plc-units.md](plc-units.md#parameters).

## Alarms

`Storing` of every kind except PID has one alarm (ISA-18.2), "Valve fault" and so on:
motors priority 300, valves and I/O priority 600, totalisers priority 900. The PLC combines all
causes in `Fault`, so the separate fault bits have no alarm of their own; the faceplate shows
the cause. Change the priority or text on the template, or per object. See
[alarms.md](alarms.md) for the alarm page.

## Displays

A block-style valve symbol on an object of `TP_Klep` turns green when the valve is
activated and shows the dots for manual, simulation and suppressed alarms. Its faceplate
`TP Klep` shows position, command, seat lifts, mode and faults, and keeps the tab Config
for the valve lines. The faceplates are in `apps/skipper-runtime/web/hmi-faceplates-cm.js`.

The demo PLC example simulates the control modules too: valves switch with a delayed
end-position feedback, motors start and stop, analog values drift and totalisers count.
