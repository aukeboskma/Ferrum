<img src="assets/logo.svg" alt="" width="96" align="right">

# Skipper

**Skipper is an open SCADA platform for Siemens PLCs, written in Rust and built to run on Linux.**

It reads and writes S7-300/400/1500 PLCs, logs process data to a time-series historian,
keeps a tamper-evident audit trail of every operator and engineering action, and gives
operators and engineers a browser-based HTML5 interface. The object model follows
ISA-88 and ISA-95, so a plant is configured as areas, process cells, units and control
modules instead of loose tag lists.

> **Status:** early development (v0.1.x). Skipper is being built and tested against real
> S7-300 hardware, but it is not yet ready for production use.

![Process display with layers, faceplates and context menu](docs/images/process-display.png)

## Try it: the demo plant

Skipper comes with a small made-up dairy plant on two simulated PLCs: six tanks, a pasteuriser,
P&ID displays, alarms, trends and batches. No hardware needed, and nothing you do can break
anything. What there is to try and how to install it: **[The demo plant](docs/help/en/demo-plant.md)**
([Nederlands](docs/help/nl/demo-plant.md)).

![Overview of the demo plant](docs/images/demo-overview.png)

## Why Skipper

- **Built for existing Siemens plants.** A native S7Comm driver talks to S7-300/400 over
  their CP cards, with no OPC server in between. STEP 7 Classic symbol tables and AWL
  sources can be imported directly.
- **Efficient.** One Rust runtime handles tens of thousands of tag changes per second;
  measured at 26,500 samples/s sustained (104,000/s stress) on a 4-core server with plain
  PostgreSQL.
- **Everything through a GUI.** Objects, templates, PLCs and deployments are created and
  edited in the browser. Bulk creation from scripts, CSV and JSON is there for large plants.
- **Traceable.** Every change is versioned with Semantic Versioning, and every operator
  action, write and acknowledgement goes to a separate audit database.

## The machines

Every task has its own virtual machine, so a heavy report or script never holds up the reading of
PLCs. A small plant starts with a few of them and adds the rest later. What each one does, and
what happens when it fails: **[The machines](docs/help/en/machines.md)**
([Nederlands](docs/help/nl/machines.md)).

**How data flows**

![PLC servers read the plant; screen servers, script server and engineering server work with the values; databases keep them](docs/images/machines-data.en.svg)

**How they are managed**

![One management VM makes, sets up and updates all other machines on Proxmox](docs/images/machines-manage.en.svg)

## Features

### Connectivity
- **DALI lighting** through an Ethernet router: switch, dim and recall scenes, with failed
  lamps as alarms. Groups and scenes come from the router by name.
  See [docs/dali.md](docs/dali.md).
- **Modbus TCP** for energy meters, drives, weighing terminals and serial devices behind a
  gateway: read and write, scaling, word order, several units per gateway.
  See [docs/modbus.md](docs/modbus.md).
- **SNMP** for network switches and UPSes: ports, battery and faults on the page System, with
  alarms, and any value as a tag. See [docs/snmp.md](docs/snmp.md).
- **S7Comm driver** for S7-300/400 (and S7-1200/1500 with PUT/GET): STEP 7 addresses in
  English and German mnemonics, read optimisation that packs PDUs, per-item error
  isolation, real bit writes.
- **OPC UA client** for the S7-1500 and other OPC UA servers: encrypted with an approved
  server certificate, addresses by symbol, connection test and tag browser on the screen.
  See [docs/opc-ua.md](docs/opc-ua.md).
- **REST and SQL** to read from other software, such as a laboratory or ERP system: JSON web
  services, SQL Server and PostgreSQL, with the answer shown on the screen to pick tags from.
  See [docs/rest-sql.md](docs/rest-sql.md).
- **Stored procedures** in SQL Server and PostgreSQL, with values from tags, started by a
  button, a script, a change, a condition or the clock, each one allowed by an engineer.
  See [docs/stored-procedures.md](docs/stored-procedures.md).
- **MQTT publishing** of values and alarms in a unified namespace that follows the object
  hierarchy, with per-attribute selection, deadband, retained messages and TLS.
  See [docs/mqtt.md](docs/mqtt.md).
- **MQTT broker** on a VM of its own, with an account per device, encrypted, and its load on
  the page System. See [docs/mqtt-broker.md](docs/mqtt-broker.md).
- **MQTT receiving** from smart sensors, cameras and gateways: listen to a broker, pick the
  values you need, and use them as ordinary tags. See [docs/mqtt-receive.md](docs/mqtt-receive.md).

### Data and logging
- **Historian** on PostgreSQL/TimescaleDB with binary bulk writes, compression and
  **deadband logging** per attribute (with a maximum interval).
- **Audit trail** in a separate database: append-only and protected with a hash chain.
  Old and new value, user and comment for every operator action.
- **Calculated values:** try a formula over tags as a line in the trend tool, such as
  `avg(PA100100.Power, 1h)`, and keep it as a tag that is calculated and stored all the time,
  with catch-up after a standstill, and over the past afterwards ([docs](docs/calculations.md)).
- **Events with a reason:** a condition, such as a machine that stands still, gives a list of
  periods. Operators choose the reason, and an overview shows the time per reason
  ([docs](docs/events.md)).
- **Data warehouse** with time-weighted hourly and minute values, batches, steps and a
  KPI base in a star schema, plus **ISA-88 batch events** derived from the PLC. Kinds and
  units come from the deployed model; ISA-95 equipment with history, alarm KPIs after
  ISA-18.2 and shifts ([docs](docs/datawarehouse.md)).
- **Plant simulator** (a dairy plant with a pasteuriser and fermentation tanks) to fill a
  historian with realistic data for testing and demos.

### Object model and engineering
- **ISA-88 / ISA-95 object model:** templates and instances, area → process cell → unit →
  control module, with an attribute role (analog, flow, counter, digital, step, ID) and
  batch binding per unit.
- **Semantic Versioning per object**, a versioned configuration database, deployment plans
  and "what runs where" tracking. See [docs/versioning.md](docs/versioning.md).
- **Bulk creation** of objects from CSV, JSON or numbered series.
- **Browser-based engineering screen** for objects, templates, PLCs and deployments.
- **Python scripts** on templates (interval, on change of any tag, at a time), run in a supervised
  script host. They read the history and the quality of values, share functions and keep tags
  without a PLC; the editor colours the code ([docs](docs/scripts.md)).
  They keep their memory at a switch-over, and can run on a server pair of their own with the
  values of all PLCs ([docs](docs/scriptserver.md)).
- **Imports:** DEXPI 2.0 P&IDs (equipment, instruments and valves as proposed objects),
  STEP 7 Classic symbol tables and AWL sources (DB member addresses calculated;
  tanks, lines and transfers from standard unit blocks as ready-made objects), and
  **AVEVA System Platform** Galaxy dumps: templates rebuilt from their instances (attributes,
  S7 addresses as `{db}`/`{base}` patterns, alarms, historisation), PLC mapping, preview of
  every version change, bulk creation of thousands of objects from the browser. See
  [docs/aveva-import.md](docs/aveva-import.md); a read-only Windows tool exports a whole
  galaxy with the code of locked scripts in one go ([docs/aveva-galaxy-export.md](docs/aveva-galaxy-export.md)).
- **Central I/O list:** every PLC address once, under a tag name that attributes link to.
  Edited like a spreadsheet, filled from STEP 7, CSV or Excel, thousands of attributes
  linked in one go, with unused I/O and unlinked attributes in view
  ([docs](docs/io-list.md)).
- **Template library:** export templates (or any objects) as a Skipper file and import them
  in another system; per-object alarm limits on top of the template's alarms.

### Operation
- **HTML5 operator screen** with live values over WebSocket, quality per tag, writes with
  role-based access (viewer, operator, maintenance, supervisor, engineer) and an object view with an ISA-95 tree
  and faceplates.
- **Alarms according to ISA-18.2:** limit and discrete alarms with priorities, deadband,
  acknowledgement and an alarm journal. A banner on every operator screen, an alarm page with
  filters, counts per area and history, and optional shelving with a reason and an end time. See
  [docs/alarms.md](docs/alarms.md).
- **E-mail about alarms and events:** rules on a screen say who gets which alarms, by priority,
  object and hours, and who hears that a line stands still for too long; after a switchover
  nothing is mailed twice ([docs](docs/mail.md)).
- **Environments:** fully separate installations on one server (production, test, simulation), each with its own process and databases; a simulation never reaches a PLC ([docs](docs/omgevingen.md)).
- **Workspaces:** operation, analysis, recipes, engineering and administration each have their own colour and menu, with one button to switch ([docs](docs/workspaces.md)). All screens share one style ([rules](docs/ui-style.md)).
- **Tour:** a button below every screen explains its parts one by one, only those that the user may use ([docs](docs/tour.md)).
- **Help on every screen:** the button *?* or F1 opens the page about that screen, in English or Dutch, with search and without internet. The same pages are on GitHub: [help](docs/help/en/README.md) ([Nederlands](docs/help/nl/README.md)).
- **Heavy load in a simulation:** one switch makes every value of every simulated PLC change with each scan, and shows what the server, the database and each core do ([docs](docs/performance.md)).
- **Operating with rights:** commands with a right per function, a confirmation, password or second person for critical ones, and simulation-only commands that the runtime refuses for a real PLC. Roles of your own say per area what somebody may operate, only see, or not see at all ([docs](docs/operating.md)).
- **Manual entry:** operators fill in a value by hand, such as a laboratory result, and write it to the PLC, within limits and only where an engineer allows it ([docs](docs/manual-entry.md)).
- **Screen layout:** a fixed header, footer or side strip of your own size for a menu and submenu that you draw in the display editor. Only the middle changes when an operator navigates ([docs](docs/screen-layout.md)).
- **Packages for visuals:** change several displays, test them with live values while operators keep the old ones, have them approved and publish them all at once, with a message to the operators and a way back ([docs](docs/packages.md)).
- **Screenshots:** a camera button on every screen saves what is on it, ready to mail, copy or download, and a page shows them all ([docs](docs/screenshots.md)).
- **Workstations with several monitors:** a small Windows client shows the web screens full screen on every monitor, at any resolution. It finds the servers on its network by itself. An engineer sets up in the browser what each monitor shows and where a chosen display opens ([docs](docs/workstations.md)).
- **Development environment** (`/ide`): templates and visuals in your own folders, objects by model, deployment and derivation, every editor in a tab, and check-out so that one person at a time changes an object ([docs](docs/ontwikkelomgeving.md)).
- **Daily parameter backup:** settings read from the PLC every day, with a table of what
  changed, from which value to which, and whether that was done through Skipper
  ([docs](docs/parameters.md)).
- **Change sets for parameters:** up to 50 settings in one go, with a preview, limits per
  parameter, and every write read back ([docs](docs/parameter-sets.md)).
- **Recipe management** (ISA-88): master recipes per unit with parameters, limits and a
  procedure. Versions are approved by a second person and then fixed, taken over from the PLC
  and compared with it all the time ([docs](docs/recipes.md)).
- **Logs page:** the technical logs of all VMs together, with search and filters on machine,
  service, time and severity ([docs](docs/logs.md)).
- **Updates without internet:** one update server passes on Ubuntu, TimescaleDB, Rust and Skipper
  to virtual machines that have no internet ([docs](docs/updateserver.md)).
- **Diagnostics page:** scan times per PLC, queues of the historian, MQTT and browser
  traffic ([docs](docs/diagnostics.md)).
- **System monitoring:** CPU per core, memory, disks and services of every VM on one page,
  and every switch-over, period of buffering, lost PLC connection and script error with its
  cause in plain words, such as the line a script hung on. Limits per VM are set on the page;
  system alarms go to the alarm list and by mail ([docs](docs/systeembewaking.md)).
- **Dashboard of servers and engines:** every VM as a tile, and per engine (server pair) which
  server is active, its PLCs, scan groups with real interval and cycle time, and the objects
  in them. An engineer can force a switch-over to the standby. The same views are elements
  for process displays ([docs](docs/dashboard.md)).
- **Trend analysis for shifts and engineers:** a shared trend library in folders, notes
  and operator actions (from the audit trail) on the time axis, alarm limit lines, stacked
  strips and pens shifted back in time to compare with yesterday or last week. The same
  trend sits in faceplates (a *Graph* tab) and as an element in process displays.
- **Trend tool** with step-line rendering, steps shown as background, batch and phase
  bands, alarms, batch comparison (up to 8 batches), two measurements against each other
  ([docs](docs/trend-xy.md)) and a step-text catalogue. Min/max per
  pixel column keeps short peaks visible over long periods.
- **History as a table** at `/query`: values, alarms, events and batches without SQL ([docs](docs/excel.md#the-same-rows-on-the-screen)).
- **Batch report** per batch: steps with times, holds, alarms, operator actions, notes and
  trends, on screen and as a PDF/A file for the archive. Pin a good batch as reference and the
  report shows per step and per measurement where another one differs
  ([docs/batch-report.md](docs/batch-report.md)).
- **Data for other software:** a data warehouse on Microsoft SQL Server, DBeaver or Power BI reads
  measurements, alarms, events and batches with an account that can only read, one per computer
  ([docs](docs/data-for-others.md)).
- **Export to Excel** of trends, alarms, batches and the audit trail ([docs](docs/excel.md)).
- **Process displays** with layers, faceplates and a library of over 100 SVG symbols, in block or ISA-101 style
  ([docs/symbolen.md](docs/symbolen.md), Dutch): an editor for displays,
  symbols and faceplates (per template, with ISA-88 phase commands), each versioned with
  SemVer and released to operators. Tank/line overviews with object cards and transfer
  (xfer) blocks, generated from a matrix; line faceplates with tabs, source/destination
  lists and a phase list with interlocks; unit faceplates with recipe queue, phases, interlock
  texts, parameters, notes, trends and synoptic ([docs/units-and-phases.md](docs/units-and-phases.md)). Animations per element (colour, blink, fill, move, rotate, tooltip), click actions, groups, an element tree and find & replace of tags in the editor, which has a menu bar, arrange and format toolbars, a property grid and symbols with parameters. Pipes can carry a medium colour (product, CIP, water, steam, control signal). Colours come from one theme with a colour per meaning ([docs](docs/theme-colours.md)). The viewer has area tabs with alarm marks, back/forward/home and displays as popup windows. Values, bars, animations and conditions can use formulas such as `Niveau / Max * 100` or `Draait and not Storing`. Operators can show all tag names on a display with one button (Alt+T). A time picker sets the period for an alarm history, trends and web pages on the same display. The editor has a test mode with live or hand-set test values, smart guides while dragging and an automatic draft. Buttons and displays can run short scripts (write, if/then, popup, message) through the same rights and audit trail. See [docs/procesbeelden.md](docs/procesbeelden.md).

### Availability
- **Active/standby redundancy:** two runtime nodes compete for a lease in the
  configuration database (database clock, self-fencing), so there is never more than one
  node polling and writing. The alarm list, with its acknowledgements, carries over to the
  node that takes over, and survives a restart.
- **Databases with a copy:** the configuration database and the historian can run on two
  servers, with automatic takeover (Patroni). Three votes (etcd) then decide who is active, so
  polling goes on while a database is away ([docs/databases-dubbel.md](docs/databases-dubbel.md)).
- **Store-and-forward:** process data, alarm transitions and audit events that cannot reach
  their database are kept on local disk and written later, in order, oldest first. Survives
  a restart of the runtime.
- **HTTPS built in:** the runtime serves HTTPS itself (rustls), with your own CA
  certificate (reloaded when it is renewed) or a self-signed one it makes on first start,
  plus an optional HTTP-to-HTTPS redirect.
- **Login sessions:** a login screen with a session cookie and a log-out button on every
  screen. Sessions survive a failover and a restart, wrong passwords lock the account for a
  few minutes, and every login and logout goes to the audit trail. Scripts keep using HTTP
  Basic auth.
- **Windows accounts:** log in with the Windows name and password; groups in Active Directory
  decide the role ([docs](docs/windows-accounts.md)).
- **User management in the browser:** accounts and roles in the configuration database,
  every change in the audit trail, emergency accounts in the configuration file for when the
  database is down.

## Screenshots

The user interface is currently in Dutch; English and other languages are on the roadmap.

| Trend with batch phases and steps | Engineering: editing an object |
|---|---|
| ![Trend tool](docs/images/trend-phase.png) | ![Engineering screen](docs/images/engineering-object.png) |

| Operator screen with ISA-18.2 alarms |
|---|
| ![Operator screen](docs/images/operator-alarms.png) |

## Roadmap

- **ISA-88 batch phases** with a full step-text catalogue and phase control from the HMI.
- **System monitoring** of servers, databases, PLC connections and runtime nodes.
- **TIA Portal bridge** (Windows, TIA Openness) to import projects directly.
- **Multilingual UI**, with English as the default language.
- **MQTT batch context** for camera and vision systems.
- **ISA-101** HMI guidelines and **IEC 62443** security hardening.

## Architecture

| Component | Purpose |
|---|---|
| `crates/skipper-core` | Shared types: values, data types, quality, samples, SemVer helpers |
| `crates/skipper-driver` | What the drivers have in common |
| `crates/skipper-dali` | Driver for DALI lighting routers |
| `crates/skipper-modbus` | Modbus TCP driver |
| `crates/skipper-s7` | S7Comm driver |
| `crates/skipper-opcua` | OPC UA client driver |
| `crates/skipper-fetch` | Reads from other software over REST and SQL |
| `crates/skipper-historian` | Process data to PostgreSQL/TimescaleDB |
| `crates/skipper-analytics` | Formulas over tags and time, for calculated values |
| `crates/skipper-audit` | Audit trail in a separate database with a hash chain |
| `crates/skipper-model` | ISA-88/95 object model, templates, deploy plans, bulk import |
| `crates/skipper-config` | Versioned configuration database and deployments |
| `crates/skipper-alarms` | ISA-18.2 alarm engine and journal |
| `crates/skipper-mqtt` | MQTT publisher (unified namespace) and receiver |
| `crates/skipper-dexpi` | DEXPI 2.0 import |
| `crates/skipper-step7` | STEP 7 Classic symbol table and AWL import, unit objects ([docs](docs/plc-units.md)) |
| `crates/skipper-aveva` | AVEVA System Platform (Galaxy dump) import |
| `crates/skipper-events` | ISA-88 batch events |
| `crates/skipper-dwh` | Data warehouse |
| `crates/skipper-sim` | Plant simulator |
| `crates/skipper-snmp` | SNMP: state and values of switches and UPSes ([docs](docs/snmp.md)) |
| `apps/skipper-runtime` | Runtime node: drivers, historian, alarms, REST/WebSocket API and HTML5 UI |
| `apps/skipper-cli` | Engineering CLI `skipper` |
| `apps/skipper-s7-cli` | `skipper-s7`, a tool to test the driver against a PLC |
| `apps/skipper-dwh-cli` | `skipper-dwh`, the data warehouse loader |
| `apps/skipper-sim-cli` | `skipper-sim`, the simulator |

## Getting started

```bash
cargo build --release
target/release/skipper-s7 --help
target/release/skipper-runtime --help
```

Installation, configuration and every tool are described step by step in the detailed
manual: **[docs/handleiding.md](docs/handleiding.md)** (Dutch for now; an English version
will follow).

## Development

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Requires Rust 1.92 or newer. Changes are listed in [CHANGELOG.md](CHANGELOG.md).
