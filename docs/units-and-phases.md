# Units: phases, recipes and interlock texts

`ferrum step7 --units` (see [plc-units.md](plc-units.md)) reads more than the line data of a
production unit such as `WW200500`: all its phases, the running and queued recipe, and the
interlocks and running faults with their texts. The built-in faceplate *TP Unit* shows it.

![Unit faceplate, tab Production](images/unit-faceplate.png)

## What is made

**One object per phase**, named `<unit>_<phase>` and placed under the unit:
`WW200500_Prod`, `WW200500_Ster`. A phase is recognised by the members `<phase>_C`,
`<phase>_PL` and `<phase>_HMI` in the unit DB. Template `TP_Fase`:

| Attribute | Member | |
|---|---|---|
| `State` | `<phase>_PL` | state word, as in [plc-units.md](plc-units.md#phase-state-and-commands) |
| `C` | `<phase>_C` | command |
| `StepNo`, `RemTime`, `RemAmount` | `<phase>_Seq` | step, time and amount left; a phase without steps has none |
| `IL`, `RF` | `<phase>_HMI` | interlocked, running fault (summary) |
| `IL1`..., `RF1`... | `<phase>_IL.IL[n].Value`, `<phase>_RF.RF[n].Value` | each condition; true = blocks |
| `Reason` | `<phase>_RF.Header.EvInfoCause` | number of the condition that last changed the phase |

`WW200500_Prod` has the same addresses as `Prod_State`, `Prod_C`, ... of the unit itself.
Those stay, because displays and trends use them.

**`TP_Unit`**, derived from `TP_Lijn`, for units with a recipe DB `<unit>_Recipes`. Everything
that works for `TP_Lijn` (matrix, faceplates, displays) also works for these units. Suffix
`Que` is the queued batch, `Que2` the one after it. A value the DB does not have stays without
an address and the faceplate leaves it out.

**Conditions of transfers**: `TP_Xfer` objects get `IL1`... and `RF1`... too.

The phase commands (`C`, `Prod_C`) work in a simulation environment only, see
[operating.md](operating.md). Everything else is read-only.

## Where the texts come from

The PLC stores a condition as a bit and a text number. The texts are the comments of the DB
`"TextID"`, and the program decides which text goes where. Ferrum reads both ways:

```text
CALL "_USR_Interlock_10x" (
     _1_TextID := "TextID".EStat,
     ...
     Phase_IL  := "WW200500_Cond".Prod_IL);

L "TextID".EStat;
T "WW200500_Cond".Prod_IL.IL[1].Text;
```

The call of the phase block (`Interlock :=`, `RunningFault :=`, `CMD :=`) tells which lists
belong to which phase. The text becomes the description of the attribute. A position without
a text is not in use and gets no address. Phases and transfers for which the sources hold no
texts are counted in the output of `ferrum step7`; the faceplate then shows the summary bits.

Export the function blocks as well as the DBs, otherwise there are no texts.

## Step texts

The comments of the step bits (`Prod_Step125 : BOOL; //Production`) become step texts of the
phase and, for `Prod`, of the unit. The texts of `Reason` are in the same catalogue under
the scope `TextID`. They are in the import file as `step_texts`. The import in `/ide` stores
them; `ferrum import` loads only the templates and objects.

## Faceplate *TP Unit*

Above the tabs: running batch, queue and the batch after that, with batch id, recipe,
material and amounts.

| Tab | |
|---|---|
| Production | sources and destinations (the transfers), production phases, and the conditions of whatever is picked. *Current batch* marks selected and active transfers, *Next batch* queued ones |
| Phases | all phases of the unit with their conditions |
| Parameters | live values of `<unit>_Par` ([parameters.md](parameters.md)), with a search field |
| Alarms | alarms of the unit, its phases and its transfers |
| Notes | notes of the trend tool about this unit; adding one needs the operator role |
| Trends | amounts and fill ratio over the production step |
| Synoptic | the released display that belongs to the template (`template: TP_Unit`, `{me}` = the unit); without one, a drawing of the transfers |

Buttons of a transfer: the lock requests or releases it, the square stops it, the eye shows
its conditions. Buttons of a phase: start (restart when held, reset after a stop), hold and
stop. The conditions panel has every command. By default it lists only what blocks; *all*
shows the rest, and a condition without a good value shows as `?`, never as OK.

Commands need a writable command attribute and the right role; the PLC keeps the real
interlock.

The faceplate belongs to the template, so a template derived from `TP_Unit` gets it as well.
To change it, copy it in the editor and set its templates. `units_demo_plc` simulates
phases, recipes and conditions, to try it without a PLC.

## Not covered

- Phases in another DB than the unit DB, such as CIP in a separate CIP DB.
- Transfers whose logic is in another PLC: import that PLC as well.
- Bypassing a condition (`EnableBypass`, `ByPass`).
