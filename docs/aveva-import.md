# Importing from AVEVA System Platform

Ferrum can take over objects and templates from AVEVA System Platform (Application
Server, formerly Wonderware) in bulk. The source is a **Galaxy dump**, the CSV export of
the AVEVA IDE.

![AVEVA import in the engineering screen](images/aveva-import.png)

## 1. Export from AVEVA

1. In the IDE, select one or more **templates** (all their instances are exported) or
   instances. Selecting the `$Area` template as well gives Ferrum the area objects with
   their descriptions; otherwise Ferrum creates the areas itself.
2. *Galaxy > Export > Galaxy Dump*, save the `.csv`.

The dump contains instances only: AVEVA cannot export template definitions as CSV, and an
`.aaPKG` is a closed binary format. Every instance row carries the definition of its
attributes (`UDAs` and `Extensions` columns) and their configured values, so Ferrum
rebuilds each template from its instances. A template without instances cannot be taken
over this way: create one instance in AVEVA before exporting.

## 2. Import in Ferrum

In the engineering screen (`/eng`), **Import > AVEVA Galaxy dump**, choose the file. The
file is analysed on the server and nothing is saved yet. The screen shows:

- **Templates**: one Ferrum template per AVEVA template. Untick to leave it out, change the
  Ferrum name (for instance when a Ferrum template with that name already exists and is
  used by other objects), and set the ISA-88/95 level.
- **PLCs**: every DI object (PLC connection) found in the I/O references. Map it to an
  existing Ferrum PLC, or keep the name and fill in an IP address to create it.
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
| Plant tag names | on | `YV_110311`, `YV-110311`, `yv 110311` → `YV110311` (2-4 letters + 6 digits). Other names are only cleaned (characters Ferrum does not allow become `_`). |
| Create missing areas | on | Areas referred to in the `Area` column but not in the dump become objects of template `Area` (an existing `Area` template is used). |
| Leave existing objects alone | off | Objects and templates that already exist in Ferrum are not touched. |

From the command line (no database needed):

```sh
ferrum aveva galaxy.csv --out aveva.json --report aveva-report.json [--options options.json]
ferrum import aveva.json --comment "Taken over from AVEVA"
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

| AVEVA | Ferrum |
|---|---|
| Template `$Valve` | Template `Valve` |
| Instance (Tagname) | Object, name per the tag convention |
| `ShortDesc` | Description |
| `Container`, else `Area` | Parent in the equipment hierarchy |
| UDA / field attribute | Attribute; type from the PLC item (`REAL4` → REAL) or the AVEVA type (`MxBoolean` → BOOL, `MxInteger` → DINT, `MxFloat`/`MxDouble` → REAL, `MxString` → STRING[80], `MxTime` → DATE_AND_TIME, `MxElapsedTime` → TIME) |
| `InputSource` / `Input.InputSource` | I/O address; `OutputDest` alone also makes the attribute writable |
| DI object, scan group | PLC, scan group |
| History extension, `Historized` | Historise |
| `ValueDeadBand` | Historian deadband |
| `EngUnits` | Unit |
| `Hi`/`HiHi`/`Lo`/`LoLo` `.Limit`, `.Alarmed`, `.Priority` | Alarms `HI`, `HIHI`, `LO`, `LOLO` (above/below) |
| Alarm extension, `ActiveAlarmState`, `Priority` | Alarm `ALARM` (equals true/false) |
| Priority 1-250 / 251-500 / 501-750 / 751-999 | Priority 1 / 2 / 3 / 4 |

**One template, many instances.** For every setting, the value most instances share goes
on the template; instances that differ keep their own value as an override (other limit,
other scan group, other address, not connected). Alarm limits per object are overrides
too, editable in the object's attribute table (Alarms column).

**Addresses.** Per object, `db` is the DB most of its attributes use and `base` the lowest
byte offset in it. When the objects follow a regular layout (valve n at `DB110`, 4 bytes
each), the template gets patterns like `DB{db}.DBX{base+2}.1` and every object just two
parameters. Addresses outside that DB (bit memory, inputs) become per-object addresses.

Item syntax understood: SIDirect / DASSIDirect / DAS S7 (`DB10,X4.3`, `DB10,B4`, `DB10,INT4`,
`DB10,DINT4`, `DB10,REAL4`, `DB10,STRING4.20`, `DB10,W4`, `DB10,DW4`, `MX10.3`, `MW20`,
`MREAL20`, `I0.0`/`E0.0`, `QB4`/`AB4`, `PIW256`), OPC item ids with a connection prefix
(`S7:[PLC1]DB10,INT2`) and STEP 7 notation (`DB10.DBD4`, `M10.3`).

**Levels.** Areas are ISA-95 *areas* (an area inside an area becomes a *process cell*, via a
derived template). Other objects are *control modules*, or *equipment modules* / *units*
when they contain other objects. Change the level per template in the import screen.

## Not converted

- **QuickScripts**: Ferrum scripts are Python. The import lists every script with its text
  and trigger so it can be rewritten on the Ferrum template.
- **Arrays** (UDA `IsArray`), and types such as `MxReferenceType`, `MxStatus`, custom enums.
- **References to other objects** in I/O fields (`me.Level`, `Tank1.PV`): counted in the
  report; Ferrum attributes read PLC memory or are set by scripts.
- **Separate feedback**: when input and output addresses differ, only the input is used.
- **Other settings** (security groups, execution order, ROC/deviation/bad-value alarms,
  historian specifics such as `ForceStoragePeriod`, `TrendHi`): listed per template under
  *Not imported*.
- One PLC per object: an object whose I/O comes from several DI objects gets the one most
  attributes use (reported).

## Status

Built and tested against generated dumps that follow the documented layout (including
UTF-16 files of 12,000 objects). Not yet tested against a dump from the plant's own
Galaxy: the column names of extensions differ a little between AVEVA versions, and anything
the import does not recognise ends up under *Not imported* rather than being guessed. A real
dump of a few templates will show what to add.
