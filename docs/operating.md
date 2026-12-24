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

`/rights` (engineers) shows every function against the roles operator and engineer. A user can
get an exception, which wins from the role. A viewer never operates. Changes are in the audit
trail and count on every node within ten seconds.

| Function | For | Operator by default |
|---|---|---|
| `valve.operate`, `motor.operate` | open, close, start, stop in manual | yes |
| `light.operate` | [lighting](dali.md): switch, dim, recall scenes | yes |
| `mode.manual` | automatic / manual | yes |
| `mode.service` | suppress alarms, simulate feedback | no |
| `fault.reset` | reset a fault | yes |
| `procedure.run` | [stored procedures](stored-procedures.md) in a database, unless the procedure has its own function | yes |
| `phase.command`, `xfer.command` | phases and transfers | yes |
| `recipe.edit`, `recipe.approve`, `recipe.download` | [recipes](recipes.md): change, approve, put in the PLC | no |
| `value.write` | every writable attribute without its own function | yes |

A template can use other names; they then appear on the page. While the rights have not been read
from the configuration database since the start, nobody can operate.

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
