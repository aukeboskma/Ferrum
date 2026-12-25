# Data for other software: SQL Server, DBeaver, Power BI

Other software can read measurements, alarms, events and batches straight from the database of
Skipper, with an account that can only read. It fetches what it needs, when it needs it; nothing
has to be sent.

Skipper stores its data in PostgreSQL. SQL Server Management Studio cannot connect to that by
itself, but there are two ways to use it all the same:

- **SQL Server fetches the data** through a *linked server*. You then query it from Management
  Studio, and a job can copy it to your own data warehouse. See [below](#microsoft-sql-server).
- **[DBeaver](https://dbeaver.io)**, a free query tool, connects directly. See
  [below](#dbeaver-power-bi-and-others).

For writing queries there is a page with every column and examples to copy:
**[Fetching data with SQL](help/en/sql.md)** ([Nederlands](help/nl/sql.md)).

## Give a computer access

On the management VM, with a name of your choice and the IP address of the computer that reads:

```bash
sudo skipper-fleet reader add sqlserver 192.168.1.80
```

It prints the server, database, user and password. Only the databases change; nothing restarts.
All VMs with a database need this version of Skipper, so give `sudo skipper-fleet update` first
when it asks for that.

| Command | What it does |
|---|---|
| `reader list` | who has access |
| `reader show sqlserver` | the details again; with `--sqlserver` the text to paste on a SQL Server |
| `reader password sqlserver` | a new password; the old one stops working |
| `reader remove sqlserver` | takes the access away at once |

Give every computer its own account. An account

- reads the views below and nothing else: no users, no configuration, no audit trail;
- comes in only from its own address, and encrypted;
- has at most 5 connections, 10 minutes per query, one core and 10 GB of temporary disk space, so
  that a heavy query does not get in the way of storing values.

A firewall between the computer and Skipper must let port 5432 through.

## What there is to read

In the database `skipper_history`, schema `export`:

| View | One row per | Filter on |
|---|---|---|
| `export.tag` | tag: `tag_id`, `tag`, `object`, `unit`, `description` | |
| `export.measurement` | stored value: `tag_id`, `tag`, `object`, `ts`, `ts_utc`, `value` or `value_text`, `quality`, `good` | `ts` |
| `export.alarm` | time that an alarm came in: `raised_at`, `cleared_at`, `acked_at`, `acked_by`, `ended_at`, `priority`, `message` | `raised_at` |
| `export.event` | [event](events.md), such as a stop: `began`, `ended`, `reason_group`, `reason`, `comment` | `began` |
| `export.batch` | batch on a unit: `batch_id`, `work_id`, `product`, `recipe`, `started`, `ended`, `status` | `started` |
| `export.batch_step` | step or phase of a batch: `batch_id`, `unit`, `level`, `element`, `step_no`, `started`, `ended` | `started` |
| `export.late_data` | period into which values were written afterwards, for example after an outage | `written_at` |

Good to know:

- **Always give a period** for `export.measurement`. Without one the query reads years of values and
  stops after 10 minutes.
- **A value is stored when it changes**, and now and then without a change. A plain average over the
  rows is therefore wrong: use `export.average`, see below.
- `good` is 1 for a reliable value and 0 when, for example, the PLC did not answer.
- A BOOL is 0 or 1 in `value`. Text, such as a batch number, is in `value_text`.
- Times are local (Europe/Amsterdam). In the hour that the clock goes back a local time comes twice;
  `ts_utc` does not have that. For other columns: `raised_at AT TIME ZONE 'UTC'`.
- A view appears once Skipper uses that part. Without batches there is no `export.batch` yet, and
  without calculated tags no `export.event`.

These names stay the same. New columns may be added at the end, so name the columns you want
instead of `SELECT *` in anything that has to keep working.

### Full, delta, cyclic and average

| Function | Gives |
|---|---|
| `export.full(tags, from, to)` | every stored value, as in `export.measurement` |
| `export.delta(tags, from, to)` | only the changes, starting with the value in force at `from` |
| `export.cyclic(tags, from, to, interval)` | the value at the start of every interval |
| `export.average(tags, from, to, interval)` | average weighted by time, `min`, `max` and `good_s`, per interval |

```sql
SELECT ts, tag, value FROM export.average('TA100100.Temp, TA100200.Temp', current_date - 1, current_date, '1 hour');
```

These are the retrieval modes of AVEVA Historian with the same names. [Fetching data with
SQL](help/en/sql.md) explains them, and which mode goes with which query.

### Averages for years, KPIs and shifts

Skipper has a [data warehouse](datawarehouse.md) of its own, that works out time-weighted averages
per hour, totals, alarm KPIs and shifts. It needs a VM with the role `dwh`. When there is one, every
read account also gets the database `skipper_dwh`, schema `rpt`, such as `rpt.tag_hour` and
`rpt.batch`. The hours are worked out beforehand there, so it is the better source for many tags over a
long time. For a data warehouse of your own, hours are usually better than separate values: far fewer
rows, and already right.

## Microsoft SQL Server

This works on SQL Server on Windows. Linked servers to other databases do not work on Linux or on
Azure SQL.

1. Install the ODBC driver for PostgreSQL on the SQL Server itself: `psqlodbc_x64.msi` from
   [postgresql.org](https://www.postgresql.org/ftp/odbc/releases/). It has to be the 64-bit driver.
2. Give on the management VM:

   ```bash
   sudo skipper-fleet reader show sqlserver --sqlserver
   ```

3. Paste the first part in PowerShell **as administrator** on the SQL Server. It makes a data source
   for each database, with an encrypted connection that checks that it really is Skipper.
4. Paste the second part in Management Studio. It makes the linked server `SKIPPER` (and
   `SKIPPER_DWH`) and shows ten rows as a test. You need to be `sysadmin` for this.

The text contains the password: do not keep it.

### Querying

Always use `OPENQUERY`. The text between the quotes runs on Skipper, so only the answer comes over.
It is PostgreSQL, and a quote inside it is written twice:

```sql
SELECT *
  FROM OPENQUERY(SKIPPER, '
       SELECT ts, tag, value, unit
         FROM export.measurement JOIN export.tag USING (tag_id, tag, object)
        WHERE object = ''TA100100'' AND ts >= now() - interval ''1 day''
        ORDER BY ts');
```

`SELECT ... FROM SKIPPER.skipper_history.export.measurement WHERE ...` can make SQL Server fetch the
whole table and filter afterwards. Do not use that form.

### Copying to your own data warehouse

Read a period that overlaps the previous run, and let the key throw away what you already have. A run
that fails or comes twice then does no harm. Put this in a SQL Server Agent job, for example every
hour:

```sql
-- Once
CREATE TABLE dbo.skipper_measurement (
    tag_id  int          NOT NULL,
    ts_utc  datetime2(6) NOT NULL,
    value   float        NULL,
    good    int          NOT NULL,
    PRIMARY KEY (tag_id, ts_utc) WITH (IGNORE_DUP_KEY = ON)
);
CREATE TABLE dbo.skipper_alarm (
    alarm_id   bigint         NOT NULL PRIMARY KEY,
    tag        nvarchar(400)  NOT NULL,
    alarm      nvarchar(400)  NOT NULL,
    priority   int            NOT NULL,
    message    nvarchar(4000) NULL,
    raised_at  datetime2(6)   NOT NULL,
    cleared_at datetime2(6)   NULL,
    acked_at   datetime2(6)   NULL,
    acked_by   nvarchar(400)  NULL
);
GO
-- Every run: values
INSERT INTO dbo.skipper_measurement (tag_id, ts_utc, value, good)
SELECT tag_id, ts_utc, value, good
  FROM OPENQUERY(SKIPPER, '
       SELECT tag_id, ts_utc, value, good
         FROM export.measurement
        WHERE object IN (''TA100100'', ''TA100200'') AND value IS NOT NULL
          AND ts >= now() - interval ''6 hours''');

-- Every run: alarms, which still change after they came in
MERGE dbo.skipper_alarm AS mine
USING (SELECT * FROM OPENQUERY(SKIPPER, '
       SELECT alarm_id, tag, alarm, priority, message, raised_at, cleared_at, acked_at, acked_by
         FROM export.alarm
        WHERE raised_at >= now() - interval ''14 days''')) AS theirs
   ON mine.alarm_id = theirs.alarm_id
 WHEN MATCHED THEN UPDATE SET cleared_at = theirs.cleared_at, acked_at = theirs.acked_at, acked_by = theirs.acked_by
 WHEN NOT MATCHED THEN INSERT (alarm_id, tag, alarm, priority, message, raised_at, cleared_at, acked_at, acked_by)
      VALUES (theirs.alarm_id, theirs.tag, theirs.alarm, theirs.priority, theirs.message, theirs.raised_at,
              theirs.cleared_at, theirs.acked_at, theirs.acked_by);
```

After an outage Skipper stores the values that were waiting with their original time. If that lasted
longer than your overlap, `export.late_data` says which period to read again (`ts_from`, `ts_to`).

## DBeaver, Power BI and others

- **DBeaver**: *New connection*, *PostgreSQL*, and fill in what `reader show` prints. On the tab
  *SSL* turn on *Use SSL*, with *SSL mode* `require`. The views are under *Schemas*, `export`, *Views*.
- **Power BI and Excel**: use the ODBC driver and a data source as on a SQL Server. `reader show`
  with `--sqlserver` gives the PowerShell for it; leave out the second part.
- **Anything else** that reads PostgreSQL, such as Grafana or Python, works with the same details.

With a [database with a copy](databases-dubbel.md) there are two servers. The data source for SQL
Server has both, so it keeps working after a switch-over. In a tool that takes one address, use the
other one when the first does not answer.

## When something does not work

| Message | Cause |
|---|---|
| `no pg_hba.conf entry for host "..."` | The computer has another address than the one in `reader list`, or the connection is not encrypted. |
| `password authentication failed` | An old password. See `reader show`. |
| `too many connections for role` | Already 5 connections, often of a query tool that is still open. |
| `canceling statement due to statement timeout` | Longer than 10 minutes. Ask for a shorter period or fewer tags. |
| `relation "export...." does not exist` | Skipper does not use that part yet, see [above](#what-there-is-to-read). |
| `certificate verify failed` | The certificate of Skipper on that computer is an old one. Run the PowerShell part again. |
| SQL Server error 7303 or 7399 | The driver is missing or is the 32-bit one, or the data source has another name than the linked server uses. Test it in *ODBC Data Sources (64-bit)*, tab *System DSN*. |
| SQL Server error 7416 | Your login may not use the linked server. Add it with `sp_addlinkedsrvlogin`. |

## Without the management VM

On a single test server that was installed by hand, make the account yourself, as the user `postgres`:

```sql
\c skipper_history
CREATE ROLE read_test LOGIN PASSWORD '...' CONNECTION LIMIT 5;
ALTER ROLE read_test SET statement_timeout = '10min';
GRANT USAGE ON SCHEMA export TO read_test;
GRANT SELECT ON ALL TABLES IN SCHEMA export TO read_test;
```

Then let the computer in with a line in `pg_hba.conf`, such as
`host skipper_history read_test 192.168.1.80/32 scram-sha-256`.
