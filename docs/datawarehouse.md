# Data warehouse: model, equipment, alarms and shifts

The data warehouse (`skipper_dwh`, loaded by `skipper-dwh`) holds hourly and minute
aggregates, batches and steps; see the section *Datawarehouse* in
[handleiding.md](handleiding.md) for the basics. This page covers what phase 2 adds:

- the **kind and unit of every tag from the deployed model**;
- the **ISA-95 equipment hierarchy**, with its history;
- **alarm occurrences** and **alarm KPIs** after ISA-18.2;
- a **time dimension** in the plant's time zone, with **shifts**.

The report views carry version `1.2.0` (`COMMENT ON SCHEMA rpt`). Since `1.0.0`
only views, and columns at the end of existing views, were added, so older reports still work.

## Kind and unit from the model

```bash
export SKIPPER_CONFIG_DB="host=127.0.0.1 user=skipper password=... dbname=skipper_config"
export SKIPPER_DWH_NODE="A"          # optional, node(s) whose deployment is the model: A,B
skipper-dwh run
```

With `--config` (`SKIPPER_CONFIG_DB`) the loader reads the deployed model of the nodes in
`--node` (`SKIPPER_DWH_NODE`, comma separated; with several servers the models are merged)
and applies it again after every new deployment. Without `--node` it takes every node with a
deployment. Without `--config` nothing changes.

| Column of `dim_tag` | From the model |
|---|---|
| `kind` | the `role` of the attribute (analog, flow, counter, digital, state, identity); without a role, a BOOL is `digital` and a STRING or CHAR `identity` |
| `kind_source` | `model`, `manual` (set with `skipper-dwh kind`) or `default` (by data type) |
| `unit_name` | the nearest instance at level *unit* above the tag's object, the object itself included |

A kind set by hand stays, whatever the model says. To hand tags back to the model:

```bash
skipper-dwh kind 'TA1001%' auto
```

Step statistics (`fact_step_tag`) use `unit_name`, so the tags of the valves and motors
below a unit count for its batches too. Without a model a tag belongs to the object in
its name, as before. A tag that becomes a dimension loses its fact rows.

## Equipment (ISA-95)

`dim_equipment` has one row per instance and version: `name`, `template`, `level`
(`enterprise` .. `control_module`), `parent`, and the names of the `area`, `process_cell`
and `unit` above it (or itself). When the version, template, parent or level of an
instance changes, its row gets a `valid_to` and a new row starts (`valid_from`); an
instance that leaves the model only gets a `valid_to`.

| View | What |
|---|---|
| `rpt.equipment` | the current rows |
| `rpt.tag_hour` | now also `unit_name`, `area`, `process_cell` |

## Alarms

The alarm journal in the history database already groups the events of one alarm: one
row in `alarm_occurrence` per time it came in (see [alarms.md](alarms.md)). The loader
copies those rows to `fact_alarm` and adds the tag, the unit and the batch that was
running on that unit. Rows that are not over yet are read again on every run, because the
clear and the acknowledgement come later.

| Column | Meaning |
|---|---|
| `raised_at`, `cleared_at`, `acked_at`, `ended_at` | came in, condition gone, acknowledged, out of the alarm list |
| `active_s`, `unacked_s` | seconds from coming in to cleared and to acknowledged |
| `acked_by` | who acknowledged it |
| `shared_ack` | one acknowledgement covered this and other occurrences (it came in again before anyone acknowledged it) |
| `shelved` | it was shelved during this occurrence |
| `chattering` | the same alarm came in 3 times or more in the 60 s before |
| `priority` | 1 (most urgent) .. 999 |

| View | What |
|---|---|
| `rpt.alarm` | occurrences with unit, area, batch, work order, product, date and shift |
| `rpt.alarm_kpi_hour` | per hour and unit: `raised`, `peak_10min` (the busiest fixed 10 minutes), `standing` (still in the list at the end of the hour), `chattering`, `avg_unacked_s` |

ISA-18.2 aims at about 6 alarms an hour per operator (at most 12), no 10 minutes with
more than 10 and few standing alarms. Group `rpt.alarm_kpi_hour` by the units of one
operator to compare.

## Events with a reason

`fact_event` has the [events](events.md), such as the stops of a machine, and follows them: an
end, a reason or a correction afterwards comes in with the next run.

`rpt.event` gives per event `began`, `ended` (empty while it goes on), `duration_s`,
`reason_group`, `reason`, `comment` and `filled_by`, with the unit, area, batch, work order,
product, date and shift. The batch is the one that ran on the unit when the event began.

```sql
SELECT reason_group, reason, count(*), sum(duration_s) / 3600 AS hours
  FROM rpt.event WHERE date >= current_date - 30
 GROUP BY 1, 2 ORDER BY hours DESC;
```

## Time and shifts

Every loaded hour gets a row in `dim_time`: `date`, `iso_year`, `iso_week`, `month`,
`weekday` (1 = Monday), `hour_of_day` and `shift`, in the plant's time zone
(`--timezone`, `SKIPPER_DWH_TIMEZONE`, default `Europe/Amsterdam`), so summer and winter
time are right.

```bash
skipper-dwh shift set early 06:00 14:00 --days 1-5
skipper-dwh shift set late 14:00 22:00 --days 1-5
skipper-dwh shift set night 22:00 06:00 --days 1-5 --from 2027-01-04
skipper-dwh shift list [--all]
skipper-dwh shift remove late
```

`--days` are the weekdays on which a shift *starts*: the night from Friday to Saturday is
Friday's. Shifts may not overlap. An hour gets the shift that holds its start, so a shift
from 06:30 counts from 07:00. Changing or removing a shift ends its old version; hours
that were loaded before keep their shift until they are loaded again (late data).

| View | What |
|---|---|
| `rpt.tag_hour`, `rpt.alarm`, `rpt.alarm_kpi_hour` | `date`, `iso_week`, `shift` |
| `rpt.batch_shift` | per product, date and shift: `batches`, `done`, `hours`; a batch counts in the shift in which it started |

## Examples

Alarms per shift and unit last week:

```sql
SELECT date, shift, unit, sum(raised) AS raised, max(peak_10min) AS peak,
       sum(chattering) AS chattering
  FROM rpt.alarm_kpi_hour
 WHERE date >= current_date - 7
 GROUP BY date, shift, unit ORDER BY date, shift, unit;
```

The ten alarms that came in most often this month, with how long it took to acknowledge:

```sql
SELECT tag, alarm, count(*) AS times, avg(unacked_s) AS avg_unacked_s,
       count(*) FILTER (WHERE chattering) AS chattering
  FROM rpt.alarm
 WHERE raised_at >= date_trunc('month', now())
 GROUP BY tag, alarm ORDER BY times DESC LIMIT 10;
```

Batches per product and shift:

```sql
SELECT product, shift, sum(batches) AS batches, sum(hours) / sum(batches) AS hours_per_batch
  FROM rpt.batch_shift WHERE date >= current_date - 30
 GROUP BY product, shift ORDER BY product, shift;
```
