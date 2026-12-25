# Fetching data with SQL

With SQL you get measurements, alarms, events and batches straight from the database of Skipper: from
SQL Server Management Studio, DBeaver, Power BI or a program of your own. You cannot break anything,
because your account can only read. Rather not write SQL? Use [Values in a table](tables.md).

The administrator gives your PC or server access and connects a SQL Server. How to do that is in
[Data for other software](../../data-for-others.md).

## Where to type the query

- **DBeaver** and other programs for PostgreSQL: type the examples as they are here.
- **SSMS**: put the query in `OPENQUERY`, with the name of the linked server. Every `'` in the query
  becomes `''`, and the `;` at the end goes away:

```sql
SELECT *
  FROM OPENQUERY(SKIPPER, '
       SELECT ts, value, min, max
         FROM export.average(''TA100100.Temp'', current_date - 1, current_date, ''1 hour'')');
```

The language is that of PostgreSQL, also inside `OPENQUERY`. So `LIMIT 10` instead of `TOP 10`, and
`now() - interval '1 day'` instead of `DATEADD`.

## Fetching values

There are four ways. You always give the tags, the start and the end, and for the last two the
interval as well.

| Function | What you get |
|---|---|
| `export.full(tags, from, to)` | everything that was stored |
| `export.delta(tags, from, to)` | only the rows where the value or the quality changed, and first the value in force at the start |
| `export.cyclic(tags, from, to, interval)` | the value at fixed moments, such as 10:00, 10:05, 10:10 |
| `export.average(tags, from, to, interval)` | the average, minimum and maximum per interval |

- **Tags**: one or more names with a comma between them. `%` stands for any piece of text:
  `'TA100100.%'` is every tag of that tank.
- **From and to**: a time such as `'2026-12-24 06:00'`, or a calculation such as `now() - interval '8 hours'`.
  `current_date` is today at midnight. The end itself is not included.
- **Interval**: from `'1 second'` to `'1 day'`, in whole seconds. A day starts at midnight.

The columns:

| Column | Meaning |
|---|---|
| `tag` | name of the tag |
| `ts` | time on the clock in the Netherlands; of an interval, its start |
| `ts_utc` | the same time in UTC, without summer time |
| `value` | the value; a BOOL is 0 or 1 |
| `value_text` | the value of a tag with text, such as a batch number (not with `average`) |
| `quality`, `good` | `good` is 1 when the value is reliable; `quality` is 0 then (not with `average`) |
| `min`, `max` | lowest and highest value in the interval (only `average`) |
| `good_s` | seconds in the interval with a reliable value (only `average`) |

Skipper stores a value when it changes, and now and then without a change. So do not work out an average
with `avg(value)` over `full` or `delta`: a value that lasted a second then counts as much as one that
lasted an hour. `export.average` weighs every value by how long it lasted.

`cyclic` and `average` give the same answers as [Values in a table](tables.md).

## Compared with AVEVA Historian

| `wwRetrievalMode` | In Skipper |
|---|---|
| `Full` | `export.full`, or the view `export.measurement` |
| `Delta` | `export.delta` |
| `Cyclic` | `export.cyclic` |
| `Average` | `export.average`, column `value` |
| `Minimum`, `Maximum` | `export.average`, columns `min` and `max`; without the moment itself |
| `Integral` | `export.average`, with `value * good_s` |
| `Interpolated`, `BestFit`, `Counter`, `ValueState` | not yet |

- `wwResolution` is the *interval* here. Instead of `wwCycleCount` you give the interval too.
- An interval has the time of its start, as with `wwTimeStampRule = 'Start'`.
- Skipper holds a value until the next one. Where AVEVA draws a straight line between two values of a
  measurement, an average can come out slightly different.

## Tables

| View | One row per | Columns |
|---|---|---|
| `export.tag` | tag | `tag_id`, `tag`, `object`, `data_type`, `unit`, `description` |
| `export.measurement` | stored value | `tag_id`, `tag`, `object`, `ts`, `ts_utc`, `value`, `value_text`, `quality`, `good` |
| `export.alarm` | time that an alarm came in | `alarm_id`, `tag`, `object`, `alarm`, `priority`, `message`, `value`, `raised_at`, `cleared_at`, `acked_at`, `acked_by`, `ended_at`, `active_s`, `unacked_s` |
| `export.event` | event, such as a stop | `event_id`, `tag`, `object`, `began`, `ended`, `duration_s`, `reason_group`, `reason`, `comment`, `filled_by`, `filled_at`, `changed` |
| `export.batch` | batch on a unit | `batch_key`, `unit`, `batch_id`, `work_id`, `product`, `recipe`, `recipe_version`, `started`, `ended`, `duration_s`, `status` |
| `export.batch_step` | step or phase of a batch | `step_key`, `unit`, `batch_id`, `level`, `element`, `step_no`, `started`, `ended`, `duration_s` |
| `export.late_data` | period in which values came in later | `late_id`, `ts_from`, `ts_to`, `samples`, `written_at` |

- The `status` of a batch is `running`, `done`, `aborted` or `no_end` (the end was not reported).
- An empty `ended` or `cleared_at` means that it is still going on.
- Columns that end in `_s` are seconds.
- A view exists once Skipper uses that part. Without calculated tags, for example, there is no
  `export.event` yet.

## Examples

Replace the tags and the period with your own.

**Which tags does a tank have?**

```sql
SELECT tag, unit, description
  FROM export.tag
 WHERE tag LIKE 'TA1001%'
 ORDER BY tag;
```

**What is the last value?**

```sql
SELECT ts, value, unit
  FROM export.measurement JOIN export.tag USING (tag_id, tag, object)
 WHERE tag = 'TA100100.Temp' AND ts >= now() - interval '1 hour'
 ORDER BY ts DESC
 LIMIT 1;
```

**Everything that was stored during a shift (Full)**

```sql
SELECT ts, value, quality
  FROM export.full('TA100100.Temp', '2026-12-24 06:00', '2026-12-24 14:00');
```

**Average per hour of yesterday**

```sql
SELECT ts, value, min, max
  FROM export.average('TA100100.Temp', current_date - 1, current_date, '1 hour');
```

**Two tags side by side, every five minutes**

```sql
SELECT ts,
       max(value) FILTER (WHERE tag = 'TA100100.Temp')  AS temperature,
       max(value) FILTER (WHERE tag = 'TA100100.Level') AS level
  FROM export.cyclic('TA100100.Temp, TA100100.Level', now() - interval '8 hours', now(), '5 minutes')
 GROUP BY ts
 ORDER BY ts;
```

**How many m³ per day, from a flow in m³/h**

```sql
SELECT ts::date AS day, value * good_s / 3600 AS m3
  FROM export.average('FT100100.Flow', current_date - 7, current_date, '1 day')
 ORDER BY ts;
```

**Running hours of pumps per day**

```sql
SELECT tag, ts::date AS day, value * good_s / 3600 AS hours
  FROM export.average('PU100100.Running, PU100200.Running', current_date - 7, current_date, '1 day')
 ORDER BY tag, ts;
```

**How often did a valve open?**

```sql
SELECT ts::date AS day, count(*) AS times
  FROM export.delta('YV100100.Open', current_date - 7, current_date)
 WHERE value = 1 AND ts > current_date - 7
 GROUP BY 1
 ORDER BY 1;
```

**The ten alarms that came in most often**

```sql
SELECT tag, alarm, count(*) AS times, round(avg(active_s)) AS seconds_active
  FROM export.alarm
 WHERE raised_at >= now() - interval '7 days'
 GROUP BY tag, alarm
 ORDER BY times DESC
 LIMIT 10;
```

**Batches of the past week**

```sql
SELECT unit, batch_id, product, started, ended, round(duration_s / 60) AS minutes, status
  FROM export.batch
 WHERE started >= now() - interval '7 days'
 ORDER BY started DESC;
```

**Average temperature during every batch**

```sql
SELECT b.batch_id, b.product, b.started,
       sum(a.value * a.good_s) / nullif(sum(a.good_s), 0) AS average,
       min(a.min) AS lowest, max(a.max) AS highest
  FROM export.batch b
 CROSS JOIN LATERAL export.average(b.unit || '.Temp', b.started, coalesce(b.ended, now()), '1 hour') a
 WHERE b.unit = 'TA100100' AND b.started >= now() - interval '7 days'
 GROUP BY b.batch_key, b.batch_id, b.product, b.started
 ORDER BY b.started;
```

**How long does every step take on average?**

```sql
SELECT step_no, count(*) AS times, round(avg(duration_s) / 60) AS minutes
  FROM export.batch_step
 WHERE unit = 'TA100100' AND level = 'step' AND started >= now() - interval '30 days'
 GROUP BY step_no
 ORDER BY step_no;
```

**Downtime per reason**

```sql
SELECT reason_group, reason, count(*) AS times, round((sum(duration_s) / 3600)::numeric, 1) AS hours
  FROM export.event
 WHERE began >= now() - interval '30 days'
 GROUP BY reason_group, reason
 ORDER BY hours DESC;
```

## Keeping it fast

- Always give a period, certainly for `export.measurement`. Filter on `ts` there.
- Name the tags you need, and prefer an interval of an hour to all separate values.
- A query stops after 10 minutes. Fetch a long period in pieces, such as per month.
- An account has 5 connections at a time. Close a program that you no longer use.

Copying to your own data warehouse every hour? There is an example in
[Data for other software](../../data-for-others.md#copying-to-your-own-data-warehouse), with the
[messages](../../data-for-others.md#when-something-does-not-work) and what they mean.
