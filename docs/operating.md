# Operating: commands, rights and confirmation

An operator gives a command from a faceplate, a button on a display, the context menu or the
live table. Every one of them goes through the same check in the runtime (`POST /api/write`).

![Control tab of a valve](images/operate-valve.png)

## Simulation only

An attribute has an access in its template:

| Access | Meaning |
|---|---|
| read | never written |
| read/write | written in every environment |
| read/write, simulation only (`simulation`) | written in an environment of the kind simulation, refused everywhere else |

The commands that `skipper step7 --units` makes are all `simulation`. The runtime refuses them
in a production or test environment for every user and for scripts, whatever the rights say.
The buttons are grey there, with the reason next to them.

Releasing a command for the real PLC is a separate step: change the access to read/write in the
template, save and deploy. That is a new version of the template, with a warning in the editor.
Check the command against the PLC program first.

## Rights

`/rights` (engineers) shows every function against the roles. A user can
get an exception, which wins from the role. A viewer never operates. Changes are in the audit
trail and count on every node within ten seconds.

By default:

| Function | For | Operator | Maintenance | Supervisor |
|---|---|---|---|---|
| `valve.operate`, `motor.operate` | open, close, start, stop in manual | yes | yes | yes |
| `light.operate` | [lighting](dali.md): switch, dim, recall scenes | yes | yes | yes |
| `mode.manual` | automatic / manual | yes | yes | yes |
| `mode.service` | suppress alarms, simulate feedback | no | yes | no |
| `fault.reset` | reset a fault | yes | yes | yes |
| `alarm.ack`, `alarm.shelve` | acknowledge and shelve alarms | yes | yes | yes |
| `procedure.run` | [stored procedures](stored-procedures.md) in a database, unless the procedure has its own function | yes | no | yes |
| `phase.command`, `xfer.command` | phases and transfers | yes | no | yes |
| `parameter.write` | every writable [parameter](parameters.md) without its own function | no | no | yes |
| `recipe.edit`, `recipe.approve`, `recipe.download` | [recipes](recipes.md): change, approve, put in the PLC | no | no | yes |
| `notice.write` | write messages for the operators | no | no | yes |
| `package.edit`, `package.approve`, `package.test` | [packages](packages.md) of visual changes | no | no | no |
| `value.write` | every other writable attribute without its own function | yes | no | yes |

An engineer has every function by default; engineering itself always needs the role engineer.
A template can use other names; they then appear on the page, and maintenance does not have them. While the rights have not been read
from the configuration database since the start, nobody can operate.

## Roles per area

Rights say what somebody may do; `/roles` (engineers) says where. For each role, an area has one of
three levels, which counts for everything below it until something deeper has its own:

| Level | Meaning |
|---|---|
| `operate` | commands, acknowledging and shelving alarms, recipes, filling in reasons of events |
| `view` | everything is visible, nothing can be operated |
| `none` | hidden: objects, values, alarms, trends, batches, recipes, parameters, exports |

*Rest of the plant* is the level where no area says anything, and for tags without an object and
alarms of Skipper itself. A command needs both the function and `operate`; a second person too.

An engineer can make roles, such as an operator per department. Such a role is based on a fixed role
and has its functions, until `/rights` says otherwise. The fixed roles can be limited too, except the
engineer. Without settings they operate everywhere, as before. A user has one role. In several Windows
groups the highest role counts, and of equal ones the first in the list on `/directory`.

The server refuses what a role may not do and leaves hidden objects out of every answer. Open screens
follow a change within seconds. Displays whose objects are all hidden are not listed; on a display
with some hidden objects, those have no value. Limits to know:

- The history of a tag whose object is gone, follows *Rest of the plant*. The alarm history of such
  tags is for roles without limits only.
- Screenshots, messages between operators, reports by mail, MQTT and the datawarehouse are not
  limited: they show what they contain to everybody who can open them.
- The definition of a display and the names on it are not hidden inside a display that is visible.

The rules are in the table `access_role`. A server that does not know a role (deleted, or not read yet)
shows somebody with that role nothing.

## Confirmation

From light to heavy: none, a dialog, the own password again, or the own password and a second
person with the same right. The heaviest of these counts: the attribute, the value (abort asks
for more than hold) and the minimum of the function on `/rights`. Wrong passwords count for the
same lockout as logging in.

In the engineering screen the button in the column Access opens these settings: function,
confirmation, allowed values and the attribute that shows the result. A value that operators fill in themselves gets its limits there
too, see [manual-entry.md](manual-entry.md).

## Audit trail

Every attempt is recorded, refused ones too: user, tag, old and new value, function, name of the
command, where it was given, the confirmation with the second person, and the state before it.
Passwords are never recorded.

## What the simulated PLC does

Valves, motors, phases and transfers react to their commands with the command bits and state words
of the PLC program:

* a valve loses its closed feedback, travels for a second and reports open; manual, suppressed
  alarms and simulated feedback are toggles, as in the PLC;
* a phase follows its state model, with interlock and running fault; an end state stays visible for
  two seconds;
* a transfer is requested, selected, and runs together with the line in its name;
* the level of a tank moves while a phase fills or empties it.

Times and amounts are made up. There are no interlocks between devices and no phase drives a
valve, so this does not test the PLC program.
