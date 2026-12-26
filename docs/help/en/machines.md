# The machines

Skipper runs on virtual machines (VMs) that each have one task. The beginning of the name tells which:
`plc-1a` reads PLCs, `hmi-1` shows the screens. You do not need them all: see
[Which ones do you need?](#which-ones-do-you-need)

## How data flows

![The machines and the data between them](../../images/machines-data.en.svg)

- **From the plant to the screen:** a PLC server reads the value, a screen server fetches it there and
  sends it to the browser or the Windows client.
- **From a button to the PLC:** the screen server checks your rights and writes the audit trail. The
  active PLC server of the right pair then writes to the PLC.
- **To the history:** the PLC servers store values, alarms and batches in `hist`. Is that one away, then
  they keep them on their own disk and send them later.
- **From engineering to the plant:** what an engineer makes is stored in `conf`. After a deploy the PLC
  servers work with it.

Traffic between the machines is encrypted. Traffic with the PLCs over S7 is not, because the protocol
cannot do that: keep it in a network of its own.

## Every kind of machine

| Name | Task | Needed? | How many | When it fails |
|---|---|---|---|---|
| `plc-1a`, `plc-1b` | Read and write PLCs, alarms, batches, e-mail | Yes; the standby `b` is optional | One or more servers or pairs | The standby takes over within seconds |
| `conf-1` | Configuration, users, audit trail, monitoring | Yes | 1, or 2 with a copy | Without a copy all PLC servers stop reading |
| `hist-1` | Values, alarms and batches | Yes | 1, or 2 with a copy | Reading goes on; no trends for a while |
| `witness-1` | Third vote on which server is active | Only when databases have a copy | 1 | Nothing, as long as the other two votes run |
| `hmi-1` | All screens for operators | Optional with one PLC pair, which then shows the screens itself; needed with more | 1 or more | The Windows client goes to the other one |
| `ide-1` | Engineering | Optional; without it you engineer on `hmi-1` | 1 | Operators do not notice; no engineering for a while |
| `script-1a`, `script-1b` | Scripts, apart from reading PLCs | Optional; without it scripts run on the PLC servers | 1 server or pair | The standby takes over and keeps the script memory |
| `mqtt-1` | Broker for sensors, cameras and other systems | Optional | 1 | Only values over MQTT turn bad |
| `dwh-1` | Data warehouse for reports over long periods | Optional | 1 | Reports wait |
| `manage-1` | Installs, updates and backs up all others | Yes, for installing and updating | 1 | Everything keeps running; no updates for a while |
| `update-1` | Passes on updates when the VMs have no internet | Only when the VMs have no internet | 1 | Everything keeps running; no updates for a while |
| `plc-sim` | Simulated PLCs for the [demo plant](demo-plant.md) | Only for the demo, never in a real plant | 1 | The demo stands still |
| `db-1` | `conf` and `hist` together, for a small test | Only for a small test, instead of `conf` and `hist` | 1, or 2 with a copy | As with `conf-1` |

An installation from before these names keeps its own: there `manage-1` is called `beheer-1`, `hmi-1` is
`scherm-1` and `witness-1` is `stem-1`. They do the same.

## How you manage them

![One management VM for all others](../../images/machines-manage.en.svg)

| What you want to do | Where |
|---|---|
| Make a VM, update Skipper or Ubuntu, make a backup, see the load of Proxmox | Management page of `manage-1`, or `sudo skipper-fleet` there |
| Back up `manage-1` and `hist-1` | Proxmox, *Datacenter > Backup* |
| See whether everything runs, and why not | *System* (`/system`) and *Logs* (`/logs`) |
| Force a switch-over to the standby | *Dashboard* (`/dashboard`), or the management page |
| Users, rights and e-mail | Workspace *Administration* |
| Objects, displays, scripts and deploying | `ide-1`; without it on `hmi-1` |
| Which pair reads which PLC | *PLCs per server pair* (`/nodes`), on `ide-1` |
| What each monitor shows, and updates of the Windows client | *Workstations* (`/stations`) |

Updating a pair goes one server at a time: first the standby, then a check, then the switch-over, then
the other. The plant keeps running.

## Which ones do you need?

| Situation | Machines |
|---|---|
| Trying it out | `manage-1`, `db-1`, `plc-1a`, `plc-sim` |
| A plant with few PLCs | `manage-1`, `conf-1`, `hist-1`, `plc-1a`, `plc-1b`, `hmi-1` |
| Any one server may fail | The above with `conf-1a`/`b`, `hist-1a`/`b`, `witness-1` and a second `hmi`, on three physical servers |
| Many PLCs, engineers and reports | Add pairs `plc-2a`/`b` and so on, `script-1a`/`b`, `ide-1` and `dwh-1` |

Never put the `a` and the `b` of a pair on the same physical server.

More, in Dutch: [Every VM and how to install it](../../beheer-vm.md) ·
[Management page](../../beheer-pagina.md) · [Databases with a copy](../../databases-dubbel.md) ·
[Screen server](../../schermserver.md) · [Engineering server](../../ontwikkelserver.md) ·
[Script server](../../scriptserver.md) · [MQTT broker](../../mqtt-broker.md) ·
[Update server](../../updateserver.md).
