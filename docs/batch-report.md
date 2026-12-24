# Batch report

*Batches* (`/batches`) lists the batches of every unit and shows what happened in one of them.
**Download PDF** gives the same report as a file.

![Batch report](images/batch-report.png)

## What is in it

| Part | Source |
|---|---|
| Work ID, product, recipe, start, end, status, time on hold | batch events |
| Steps with text, phase, start, end and duration; holds | batch events and the step texts |
| Trends, with the steps as background | historian |
| Alarms: each time one came up, when it returned, who acknowledged it | alarm history |
| Operator actions: old and new value, who, remark; also the ones that failed | audit trail |
| Notes | notes of the trend tool |
| Other batches of the same work ID | batch events |

Alarms, actions and notes are those of the unit, everything below it in the plant model
(its phases), its transfers (`<from>_<to>_Xfer`), and the valves, motors and instruments with
the same section number (the first four digits of the tag). If two units share a section,
these valves and motors are in the reports of both.

Only times within the batch are shown. An alarm that returned after the end of the batch has
no *Returned* time. An alarm that was already active at the start is in the list.

The report is made from the logged data each time and is not stored itself. If a source
cannot be read, the report says so instead of showing an empty list.

A batch that is still running gives a report up to now. *End unknown* means that the unit
started another batch while the end of this one was not recorded. A batch ID that is used
again in the same unit is a new batch.

## Which units have batches

The template of a unit tells which attributes hold the batch ID, the step and optionally the
work ID, product, recipe and hold (*Batch* in the template editor). The templates `TP_Lijn` and
`TP_Unit` of `skipper step7 --units` have this. For objects imported before this
report existed, make and import a new file, or set *Batch* on the template yourself:
`BatchID`, `Prod_StepNo` and `WorkID`.

## Choosing the trends

By default the report shows up to eight measurements (role analog or flow) of the unit.
**Choose trends** changes that for the report on the screen and its PDF, up to sixteen. An
engineer can save the choice for all units with the same template. Trends with the same
engineering unit share a chart, at most four in one.

## Compare with a reference batch

Pin a batch that went well, and every later batch of that unit is compared with it.

![A batch against its reference](images/batch-reference.png)

An `engineer` opens the good batch and clicks **Pin as reference…**. It counts for batches of the
same unit with the same product and recipe; untick those to use it for all. There is one
reference for each combination, and a batch takes the one that fits best. ★ marks them in the
list. The audit trail has who pinned what.

The report of another batch then shows:

- how much longer or shorter each step took;
- the reference as a dashed line in the trends. **Line up steps** puts every step of the
  reference at the start of the same step, so a step that took longer does not push the rest out
  of place. **Line up starts** only puts the starts together;
- per measurement the averages, and when the two were furthest apart. Only times at which both
  have a value count;
- in a batch that still runs, what the reference did next.

Steps that run at the same time cannot be lined up; then the starts are. A reference must be a
batch that is done. The values stay in the history, only the choice is stored
(`batch_reference` in the configuration database). The PDF does not have the comparison.

In the trend tool, **Compare batches** has the references at the top, and the one that fits comes
along with the first batch that you tick.

## PDF

The PDF is A4, in the language of the user and the time zone of the browser. It is a PDF/A-2b
file, the format for long-term storage, with its fonts inside (Liberation Sans, SIL Open Font
License). These cover Latin, Greek and Cyrillic; other characters become `?`.

## API

| Route | What |
|---|---|
| `GET /api/batches?from=&to=` | Batches in a period, newest first; `unit`, or `search` instead of the period |
| `GET /api/batches/report?unit=&batch=` | One report as JSON; `start` (ms) for an earlier batch with the same ID, `tags`, `lang` |
| `GET /api/batches/report.pdf?unit=&batch=` | The PDF; also `tz`, such as `Europe/Amsterdam` (default UTC) |
| `GET /api/batches/references` | The reference batches; `PUT` pins one and `DELETE …/{id}` lets go, both for engineers |

Reading needs the viewer role.
