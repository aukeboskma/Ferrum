# PLC programs with standard unit blocks

Some S7-400 programs are built from a library of standard blocks for units, with fixed
data types such as `_STD_PLI_Stat` and `_USR_Xfer`. `skipper step7 --units` turns such a program
into Skipper templates and objects for **tanks**, **lines** and **transfers (xfers)**, with
the PLC addresses calculated from the AWL source. The same run also makes the control
modules (valves, motors, I/O, controllers): see [control-modules.md](control-modules.md).

```text
skipper step7 --symbols PLC1.ASC --units plc1.json \
       --device PLC1 --area PLC1 [--address 10.1.1.10 --slot 3] PLC1.AWL
skipper import plc1.json
```

Export the symbol table (Symbol Editor > Export, `.ASC`/`.SDF`) and the AWL source of the
whole block folder (Generate Source, including the unit DBs) from the SIMATIC Manager.

## Where the data lives in the PLC

| What | Where |
|---|---|
| Tank unit data | Global DB named after the tank, e.g. `"TA100100"` = DB 1201 |
| Phase of a tank | In that DB: `<phase>_C` (command), `<phase>_PL` (`_STD_PLI_Stat`), `<phase>_HMI` (`_STD_PhaseHMIStatus`), `<phase>_Seq` (`_STD_SeqType`, `StepNo`) |
| Transfer status | In the **tank** DB, a struct of UDT `"_USR_Xfer"` per connected line: `<line>_XferIn` (tank → line) or `<line>_XferOut` (line → tank) |
| Transfer logic | FB `<from>_<to>_Xfer` (e.g. `PL100100_TA100100_Xfer`, FB/DB 3030); Skipper uses the same name for the object |
| Recipe of a unit | DB `<unit>_Recipes`: `ActiveRecipe`, `QueuedRecipe`, `Stack2Recipe` (`RecipeNr`, `MaterialID...`) |
| Conditions of a phase or transfer | DB `<unit>_Cond`: `<phase>_IL` (interlocks) and `<phase>_RF` (running faults), an array of `_STD_CondType` (`Value` = blocks) |
| WorkID, BatchID, MaterialID | Unit DB: `WorkID`, `BatchID` (= allocation by the batch engine, > 10), `MaterialID` |

A `_USR_Xfer` struct without its FB is a spare and is skipped. Units that are not tanks
(WW units, separators, some lines) can hold the same structs for the lines connected to
them, e.g. `"WW200500".PL200100_XferIn`; those transfers hang under that unit, and the
unit becomes a `TP_Lijn` object. A transfer between two units that has no `_USR_Xfer`
struct in either DB (e.g. a line-to-line FB) is not created.

## Templates

| Template | Level | Parameters | Attributes |
|---|---|---|---|
| `TP_Tank` | unit | `db`, `fill`, `empt`, `agit` (byte of `<phase>_C`) | `Level`, `Temp`, `Weight`, `Volume`, `MaterialID`, `WorkID`, `BatchID`, `Allocated`, level switches, `SumFault`, `RemainTimeCleaned` (h), `ActualProductTime` (min) and their warnings; per phase `Fill_/Empt_/Agit_` `State`, `StepNo`, `C`, `IL`, `RF` |
| `TP_Lijn` | unit | `db` | `Prod_State`, `Prod_StepNo`, `Prod_C`, `Prod_IL`, `Prod_RF`, `MaterialID`, `WorkID`, `BatchID` |
| `TP_Unit` | unit, derived from `TP_Lijn` | `db` | also recipe and material of the running batch, the queued batch and the one after it, target and actual amounts, fill ratio, planned tanks, unit status; see below |
| `TP_Fase` | equipment module | `db`, `c` (byte of `<phase>_C`) | `State`, `StepNo`, `C`, `IL`, `RF`, `RemTime`, `RemAmount`, `Reason`, `IL1`..., `RF1`... |
| `TP_Xfer` | equipment module | `db` (DB holding the struct), `byte` (start of the struct) | `Status`, `Actief`, `Held`, `Gevraagd` (queued), `Geselecteerd`, `Interlock`, `RF`, `Volgorde` (QueIndex), `Storing` (SumFault), `Hoeveelheid`, `Doel`, `Gealloceerd`, `Acquired`, `Commando` |

The template addresses follow the most common DB layout; a DB that differs gets I/O
overrides, and a member a DB does not have is disconnected (override with an empty
address). Attribute names follow the PLC; the xfer names follow the built-in xfer symbols.

**Lines:** line addresses come from the line DB (`PL…`, `WW…`) as overrides. A line
whose DB is not in the AWL sources gets a `TP_Lijn` object without addresses. Generate
the source of every DB (SIMATIC Manager may need several selections) and pass all files
to `skipper step7`; blocks that appear in more than one file are fine.

## Phases, recipes and conditions of units

[units-and-phases.md](units-and-phases.md) describes the objects per phase, `TP_Unit`, where the
interlock texts come from and the faceplate with all of it.

## Phase state and commands

`<phase>_State` reads `_STD_PLI_Stat` as one WORD. Only one state bit is set at a time
(plus `Oper` while Running or Held), so the word is an enumeration:

| Idle | Running | Complete | Held | Aborted | Stopped |
|---|---|---|---|---|---|
| 512 | 1152 | 2048 | 4224 | 8192 | 16384 |

The command DINT (`<phase>_C`, `Commando`) is `CtrlID << 16 | operator id`
(`_STD_CMD_Phase`): Start 65536, Reset 131072, Hold 262144, Restart 524288, Abort
1048576, Finalize 2097152, Stop 4194304, GoStep 536870912, Acquire (toggle) 1073741824.
Requesting or releasing a transfer is the Acquire toggle on its `Commando`.

The command attributes work in a **simulation environment only**; everything else is read-only.
To operate the real PLC, make them read/write in the template once they have been checked
against the running PLC. See [operating.md](operating.md).

## Parameters

The settings of valves, motors, analog inputs, PID loops and units are in the PLC, in
DBs named `..._Par`: one DB per kind of device with a struct per tag (`Valve_Par_110xxx`,
`Motor_Par`, `AI_Par`, `PID_Par`, ...) and one per unit (`TA100100_Par`). List them with:

```text
skipper step7 --symbols PLC1.ASC --parameters parameters.csv \
       PLC1.AWL "PLC1 DBs 2.AWL"
```

The CSV has one line per parameter: object, name, value, unit, kind, type, address, DB and
description. Spare members are left out; `kind` is `counter` for the operation and fault
counters the PLC keeps itself. Values are those in the AWL source, so as old as the
offline project or its last upload: use them to compare, not as the live setting.

The recipes in `<unit>_Recipes` are included, without the copies the PLC makes per batch
(`ActiveRecipe`, `QueuedRecipe`, `Stack2Recipe`). `CipRecipe` is not, because it also holds
results of the running CIP; `--db CipRecipe` lists it, or any other DB, on its own.

With a name ending in `.json` the same command writes templates and objects instead, every
attribute marked as a parameter, so that Skipper backs them up daily and records what
changed ([parameters.md](parameters.md)):

```text
skipper step7 --symbols PLC1.ASC --parameters parameters.json --device PLC1 \
       PLC1.AWL "PLC1 DBs 2.AWL"
```

`PV300621` in `Valve_Par_300-302` becomes object `PV300621_Par` of template
`TP_Valve_Par`, `TA100100_Par` keeps its name. Counters are left out and all attributes
are read-only, except those of the recipes: a [recipe](recipes.md) can be put there in a
simulation environment. Add `--area` for a parent object that exists in Skipper, and `--address` to
write the PLC as well.

Give `--units` in the same command to put the parameters under their device in the tree:
`PV300621_Par` under valve `PV300621`, `TA100100_Par` under tank `TA100100`. Upper and lower
case may differ between the DBs. The command lists the parameter objects without such a
device; those stay in the area.

```text
skipper step7 --symbols PLC1.ASC --units units.json --parameters parameters.json \
       --device PLC1 PLC1.AWL "PLC1 DBs 2.AWL"
skipper import units.json
skipper import parameters.json
```

This also moves parameter objects that were loaded before without a parent. Their names do
not change, so the backups and differences recorded so far stay with them. A device that is
in two kinds of parameter DB has two objects, the second with an extra `_` in its name.

## Screens

The built-in faceplates *TP Tank*, *TP Lijn*, *TP Unit* and *TP Xfer* apply to these templates
(phase list with the states and commands above, sources/destinations from the xfers).
The editor's *Tank/line matrix* finds `TP_Tank` and `TP_Lijn` objects and uses the
same xfer names; tank cards of `TP_` objects get the status colours of the table above.

## Trying it without the PLC

`units_demo_plc` serves every address of an import file from a simulated S7, so the
process displays and faceplates can be tried with the real DB layout:

```text
skipper step7 --symbols PLC1.ASC --units plc1.json --device PLC1 \
  --area PLC1 --address 127.0.0.1:10103 --slot 2 PLC1.AWL "PLC1 DBs 2.AWL"
skipper import plc1.json && skipper deploy --node demo
cargo run -p skipper-runtime --example units_demo_plc -- plc1.json
```

Tanks fill and empty with their phases and transfers, lines run production, and a
transfer is queued or active depending on its line. To Skipper this is a real PLC, so the
faceplate buttons are refused; to operate, use a simulation environment. In the display editor, *Tank/line
matrix…* draws the tanks and lines; cards of `TP_Tank` show level, material, temperature
and weight, cards of `TP_Lijn` the production step, material and batch id.

Displays made on one Skipper can be loaded into another with
`deploy/load-displays.sh <displays.json> [user] [address]`: it saves and releases every
display that does not exist yet and leaves displays with the same name untouched. The
file holds `{"documents": [{"kind": "display", "name": ..., "doc": ...}]}`, where `doc` is
what `GET /api/hmi/doc?kind=display&name=...&version=latest` returns.
