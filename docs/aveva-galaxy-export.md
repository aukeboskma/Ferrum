# Exporting a whole galaxy (GRAccess)

`tools/galaxy-export` is a small Windows program that reads an AVEVA System Platform galaxy
through **GRAccess**, AVEVA's programming interface to the Galaxy Repository, and writes
everything the [AVEVA import](aveva-import.md) needs in one go:

| File | Contents |
|---|---|
| `galaxy-dump.csv` | Every instance (or those of one area): the same file as *Galaxy > Export > Galaxy Dump* in the IDE. |
| `templates.json` | Every template with its parent, toolset, number of instances and scripts. The scripts are read from the templates themselves, so scripts that are locked in a parent template (exported without code in a dump) have their code. |
| `export-log.txt` | What was read, and objects that were checked out at the time. |

In Skipper, **Engineering > Import > AVEVA Galaxy dump**, choose `galaxy-dump.csv` and
`templates.json` together (or `skipper aveva galaxy-dump.csv templates.json`).

**Read only.** The tool logs in, queries and exports. It never checks out, saves, checks in,
deploys or undeploys anything, and it does not take a galaxy backup. A test in the
repository fails if such a call is added to it.

## What is needed

- A Windows computer with the **AVEVA System Platform IDE** installed and connected to the
  galaxy: the Galaxy Repository server itself or an engineering station. GRAccess is
  installed with the IDE (`ArchestrA.GRAccess.dll` in
  `C:\Program Files (x86)\Common Files\ArchestrA`). It is a 32-bit component; the tool is
  built for x86.
- The **.NET Framework 4** that comes with Windows (its C# compiler builds the tool; no
  Visual Studio needed).
- A galaxy user with read access when galaxy security is on.
- **Licence.** AVEVA sells a *GRAccess Toolkit* licence for writing programs against
  GRAccess, and a GRAccess program uses an IDE (development) session while it is logged in,
  like the IDE does. Running it while the IDE is open on the same computer may need a
  second session in the licence. Check with whoever manages your AVEVA licences before the
  first run; the AVEVA tech note *Understanding GRAccess Licensing* describes the older
  versions.

## Build and run

On that computer, in a command prompt, in the folder with `GalaxyExport.cs`:

```bat
build.cmd
SkipperGalaxyExport.exe -List
SkipperGalaxyExport.exe -Galaxy MyGalaxy -User engineer
SkipperGalaxyExport.exe -Galaxy MyGalaxy -Area Area_1 -Out D:\export
```

| Option | Meaning |
|---|---|
| `-List` | List the galaxies on the node. |
| `-Galaxy` | Galaxy to read. |
| `-Node` | Galaxy Repository node; default this computer. |
| `-User` | Galaxy user when security is on; the password is asked. |
| `-Area` | Only the instances in this area and its sub-areas (templates: always all). |
| `-Out` | Output folder; default `skipper-export-<galaxy>-<date>` here. |
| `-NoDump` | Only `templates.json`. |

Exit code 0 is success, 1 an error, 2 a usage error, 3 finished but some objects were
checked out (their latest edits are not in the export).

A large galaxy takes a while: the dump is written by AVEVA itself, and reading the scripts
of each template takes a fraction of a second. Run it outside busy hours on the Galaxy
Repository.

## What the import does with `templates.json`

- A script that the dump has without code gets its code and trigger from the template
  (or the nearest parent template that has it). Scripts stay QuickScript: the import shows
  them to be rewritten as Skipper (Python) scripts.
- Own templates (derived from `$UserDefined`) without instances are listed: the dump
  cannot rebuild a template without an instance.

## Not tested

The tool was written from AVEVA's GRAccess documentation and examples and compiles, but it
has **not been run against a real galaxy** (there is no System Platform here). Expected
risks: a template whose scripts are protected may return no code; GRAccess may need a
moment to start (`GRAccessApp.exe`). Report the output of `export-log.txt` when something
fails.
