# Importing from AVEVA System Platform

Skipper can take over objects and templates from AVEVA System Platform (Application
Server, formerly Wonderware) in bulk. The source is a **Galaxy dump**, the CSV export of
the AVEVA IDE.

![AVEVA import in the engineering screen](images/aveva-import.png)

## 1. Export from AVEVA

To read a whole galaxy in one go, including the code of scripts that are locked in a parent
template, use the read-only export tool: [aveva-galaxy-export.md](aveva-galaxy-export.md).
It writes the same Galaxy dump plus `templates.json`; choose both files in the import.
By hand:

1. In the IDE, select one or more **templates** (all their instances are exported) or
   instances. Selecting the `$Area` template as well gives Skipper the area objects with
   their descriptions; otherwise Skipper creates the areas itself.
2. *Galaxy > Export > Galaxy Dump*, save the `.csv`.

A unit and its contained objects (phases, transfers) are often exported separately: choose
all files at once, Skipper reads them as one dump.

The dump contains instances only: AVEVA cannot export template definitions as CSV, and an
`.aaPKG` is a closed binary format. Every instance row carries the definition of its
attributes (`UDAs` and `Extensions` columns) and their configured values, so Skipper
rebuilds each template from its instances. A template without instances cannot be taken
over this way: create one instance in AVEVA before exporting.

Recent AVEVA versions write the type after every column name (`Level(MxFloat)`,
`Level.InputSource(MxReferenceType)`) and often leave the `UDAs` and `Extensions`
definitions empty. Skipper then takes the attributes from the typed columns: every column
without a dot is an attribute, `<attribute>.<setting>` columns are its settings. Columns of
scripts (`<script>.ExecuteText`, `.TriggerPeriod`, ...) are recognised as such.

## 2. Import in Skipper

In the engineering screen (`/eng`), **Import > AVEVA Galaxy dump**, choose the file(s). The
file is analysed on the server and nothing is saved yet. The screen shows:

- **Templates**: one Skipper template per AVEVA template. Untick to leave it out, change the
  Skipper name (for instance when a Skipper template with that name already exists and is
  used by other objects), and set the ISA-88/95 level.
- **Templates that could be one**: AVEVA templates with exactly the same attributes, such
  as one contained template per transfer (`$Unit.AA100100xferIn`, `$Unit.BB200100xferOut`).
  **Merge as ...** turns them into one Skipper template; every object keeps its own address
  parameters. Typing the same Skipper name for several templates does the same.
- **PLCs**: every DI object (PLC connection) found in the I/O references. Map it to an
  existing Skipper PLC, or keep the name and fill in an IP address to create it. AVEVA often
  has one DI object per scan rate for the same PLC (`PLC1_Slow1`, `PLC1_Slow3`): **Map to one
  PLC ...** gives them all the same Skipper PLC.
- **Version after saving**: `new 1.0.0`, `unchanged`, or `1.0.0 → 1.1.0` with what changed,
  computed exactly as Save would (Semantic Versioning, see [versioning.md](versioning.md)).
  Importing a newer dump of the same templates again updates them with a new version and
  leaves unchanged objects alone.
- **Errors** that block the import (e.g. an existing object that no longer fits a template
  with the same name), **points of attention**, and what could **not be imported**.

**Add to changes** moves everything to the pending changes. Check objects in the editor if
you like, then **Save** (and Deploy) as with any other edit. Every saved object is
written to the audit trail.

Options:

| Option | Default | Effect |
|---|---|---|
| Plant tag names | on | `YV_110311`, `YV-110311`, `yv 110311` → `YV110311` (2-4 letters + 6 digits). Other names are only cleaned (characters Skipper does not allow become `_`). |
| Create missing areas | on | Areas referred to in the `Area` column but not in the dump become objects of template `Area` (an existing `Area` template is used). |
| Leave existing objects alone | off | Objects and templates that already exist in Skipper are not touched. |

From the command line (no database needed):

```sh
skipper aveva unit.csv contained.csv --out aveva.json --report aveva-report.json [--options options.json]
skipper import aveva.json --comment "Taken over from AVEVA"
```

`options.json` has the same choices as the screen:

```json
{
  "devices": { "PLC01": { "name": "S7_1101", "address": "10.1.1.10", "rack": 0, "slot": 2 } },
  "default_device": "S7_1101",
  "normalize_names": true,
  "template_names": { "$Tank": "Tank" },
  "levels": { "Tank": "unit" },
  "skip": ["$UserDefined"],
  "create_missing_areas": true
}
```

## How the mapping works

| AVEVA | Skipper |
|---|---|
| Template `$Valve` | Template `Valve` |
| Instance (Tagname) | Object, name per the tag convention |
| `ShortDesc` | Description |
| `Container`, else `Area` | Parent in the equipment hierarchy |
| Contained template `$Unit.Phase` | Template `Unit_Phase`; the object (`<container>_<contained name>`) sits below its container and does not count against the tag convention |
| UDA / field attribute | Attribute; type from the PLC item (`REAL4` → REAL) or the AVEVA type (`MxBoolean` → BOOL, `MxInteger` → DINT, `MxFloat`/`MxDouble` → REAL, `MxString` → STRING[80], `MxTime` → DATE_AND_TIME, `MxElapsedTime` → TIME) |
| `InputSource` / `Input.InputSource` | I/O address; `OutputDest` alone also makes the attribute writable |
| DI object, scan group | PLC, scan group |
| History extension, `Historized` | Historise |
| `ValueDeadBand` | Historian deadband |
| `EngUnits` | Unit |
| `Hi`/`HiHi`/`Lo`/`LoLo` `.Limit`, `.Alarmed`, `.Priority` | Alarms `HI`, `HIHI`, `LO`, `LOLO` (above/below) |
| Alarm extension, `ActiveAlarmState`, `Category` = Discrete, `Priority` | Alarm `ALARM` (equals true/false) |
| String array `...Steps` (`StepNum_Steps(MxString[])`) | Step texts: element *n* is the text of step *n* (see below) |
| Priority 1-999 | The same priority; 500 when the dump has none |

**One template, many instances.** For every setting, the value most instances share goes
on the template; instances that differ keep their own value as an override (other limit,
other scan group, other address, not connected). Alarm limits per object are overrides
too, editable in the object's attribute table (Alarms column).

**Addresses.** Per object, `db` is the DB most of its attributes use and `base` the lowest
byte offset in it. When the objects follow a regular layout (valve n at `DB110`, 4 bytes
each), the template gets patterns like `DB{db}.DBX{base+2}.1` and every object just two
parameters. Objects that use a second or third DB as well get `db2`/`base2` and
`db3`/`base3` (`DB{db2}.DBW{base2+46}`). Addresses outside these DBs (bit memory, inputs)
become per-object addresses. When the I/O reference lacks the DI object, the `IODevice`
column (`PLC01.Fast`) gives the PLC and scan group.

**Status bits.** `me.Status.03` in an `InputSource` is bit 3 of the object's own `Status`
attribute. When `Status` reads the PLC, the attribute gets that bit's address: bits count from
the least significant one, and S7 stores the most significant byte first, so bit 3 of the
DINT at `DBD{base}` is `DBX{base+3}.3`.

**Writable areas.** Control modules often have no `OutputDest`: their scripts write
commands and parameters through address strings such as `IOAdr_Control` and
`IOAdr_Parameter` (`PLC1.Slow.DB30,DINT120`). Every attribute in such a DB from that
byte on becomes writable (read/write); areas named `...Status` stay read-only. The report
lists these attributes per area, so they can be checked.

Item syntax understood: SIDirect / DASSIDirect / DAS S7 (`DB10,X4.3`, `DB10,X4.03`, `DB10,B4`, `DB10,INT4`,
`DB10,DINT4`, `DB10,REAL4`, `DB10,STRING4.20`, `DB10,W4`, `DB10,DW4`, `MX10.3`, `MW20`,
`MREAL20`, `I0.0`/`E0.0`, `QB4`/`AB4`, `PIW256`), OPC item ids with a connection prefix
(`S7:[PLC1]DB10,INT2`) and STEP 7 notation (`DB10.DBD4`, `M10.3`).

**DI objects in the dump.** A DI object exported as an object (`$DDESuiteLinkClient`,
`$OPCClient`, a redundant DI object) becomes a PLC, not a template. Its scan groups keep
their update rate (`Stat.UpdateRateCmd`). For a redundant DI object the import shows the
primary and backup source; Skipper reads the PLC on one address, so enter the address of the
primary. AVEVA ignores case in scan group names (`stat` and `Stat`); the import uses one
spelling: the DI object's own, else the one most I/O uses.

**SQL data objects.** An `$SQLData` object writes its attributes into a table of a
Microsoft SQL Server database. Its connection settings (server, database, table, login)
are not attributes in Skipper. The import lists the table under *Tables in SQL Server*, with
its columns and a statement such as

```sql
INSERT INTO dbo.Clean (Line, Temp) VALUES ({me.Line}, {me.Temp})
```

Add the database on the tab **PLCs**, add a request with this statement (see
[Stored procedures](stored-procedures.md)), tick *May change data in the database*, and
start it where the AVEVA script set `TempToDBAppendCmd`. The AVEVA login is never copied:
the dump holds the user name and an encrypted password, which Skipper cannot use. Reading,
updating or deleting rows through the object (`DBToTempCmd`, `TempToDBUpdateCmd`) is
listed but not converted.

**Levels.** Areas are ISA-95 *areas* (an area inside an area becomes a *process cell*, via a
derived template). Other objects are *control modules*, or *equipment modules* / *units*
when they contain other objects. Change the level per template in the import screen.

**Step texts.** A string array whose name ends in `Steps` holds a text per PLC step
number. The import lists them (scope: the Skipper template, or the object where it has other
texts) and **Save step texts now** stores them in the step-text catalogue that the trend
tool uses, in the base language. This overwrites an existing text for the same step and is
written to the audit trail.

## Not converted

- **QuickScripts**: Skipper scripts are Python. The import lists every script with its text
  and trigger so it can be rewritten on the Skipper template. Line breaks that the dump writes as
  `\n` are restored. Scripts locked in a parent
  template are exported without code; they are listed by name.
- **Acknowledge write-back** (`<alarm>.Acked.OutputDest`): counted per template.
- **Arrays** other than step texts (UDA `IsArray`, `MxString[]`), and types such as `MxReferenceType`, `MxStatus`, custom enums.
- **References to other objects** in I/O fields (`me.Level`, `Tank1.PV`): counted in the
  report; Skipper attributes read PLC memory or are set by scripts. Status bits
  (`me.Status.03`) are converted, see above. A setting linked to another attribute
  (`EUValue.TrendHi.InputSource = me.MaxEU`) is left out.
- **Alarms on attributes without a PLC address** (set by a script in AVEVA) are imported
  but stay inactive until a Skipper script sets the attribute; the report names them.
- **Separate feedback**: when input and output addresses differ, only the input is used.
- **Other settings** (security groups, execution order, ROC/deviation/bad-value alarms,
  historian specifics such as `ForceStoragePeriod`, `TrendHi`): listed per template under
  *Not imported*.
- One PLC per object: an object whose I/O comes from several DI objects gets the one most
  attributes use (reported). Contained objects of one unit may each use another PLC.
- A scan group that differs per PLC (one PLC's group is `Fast`, another's `Slow`) becomes a
  per-object override.

## Status

Tested against generated dumps (including UTF-16 files of 12,000 objects) and against a
real dump of one unit with 41 contained objects (typed columns, empty definitions,
contained templates, two DBs per object, discrete alarms, step texts) and real exports of
eight control-module templates (valve, motor, PID, analog in and out, digital in and out,
counter): every column is either mapped or reported. Anything the import does not recognise ends up under *Not
imported* rather than being guessed.
