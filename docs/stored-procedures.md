# Stored procedures

Skipper can run a stored procedure or a statement in another database, for example to report a
finished batch to an ERP system or to fetch a new order number. A button, a script, a change of
a tag, a condition or the clock starts it. It works for Microsoft SQL Server and PostgreSQL;
the database itself is added as in [Values from other software](rest-sql.md).

## Allow a procedure

Only what an engineer has made here can run; nobody can send a text of their own. In the
engineering screen, on the tab **PLCs**, open the database, add a request and set **When** to
*on command*.

![A procedure that runs on command](images/procedure-request.png)

```sql
EXEC dbo.ReportBatch @line = {me}, @batch = {me.BatchId}, @kg = {me.Kg}, @note = {note?}
```

In PostgreSQL that is `SELECT * FROM report_batch({me}, {me.BatchId})` or `CALL ...`.

| Setting | Meaning |
|---|---|
| Right (function) | Who may start it from a screen, see [Operating](operating.md). `procedure.run` when you change nothing |
| Confirmation | None, a dialog, the own password, or a second person |
| May change data | Without this tick everything it changes is undone afterwards |
| Starts by itself | See below; a procedure can have several starts |

After saving, deploy. The database user also needs the right to run the procedure; give it
nothing more.

**Try…** runs it in the real database and undoes what it changed. A procedure that commits by
itself, sends mail or calls another system really does that.

## Values

| Written as | Value |
|---|---|
| `{TA100100.Level}` | That tag |
| `{me.BatchId}` | Attribute `BatchId` of the object for which it runs |
| `{me}` | The name of that object |
| `{note}` | Given by the button, the script or the start |
| `{note?}`, `{me.Kg?}` | The same, but it may be missing: then it is NULL |

What a button or start gives for `{note}` is again a tag (`{me.State}`), a number (`12.5`),
`true` or `false`, or a text (`'0012'`; without quotes it is a text as well, unless it looks
like a number).

Values go to the database as parameters, never as part of the text. A tag without a good value
stops the run, unless it has a `?`.

## Start with a button

In the display editor, give a button or another element the action **Run a procedure**, choose
the procedure and fill in its values. `?` as a value asks the operator for it. The first row of
the answer is shown at the bottom of the screen.

![The operator fills in a value and confirms](images/procedure-button.png)

In a [display script](procesbeelden.md):

```
run('ERP.report_batch', note: 'done')
var nr = run('ERP.new_order', object: 'PL100200')
message('Order', nr)
```

`var nr =` keeps the first value of the answer. When the operator cancels, the script stops.

## Start from a Python script

```python
rows = run("ERP.report_batch", note="shift " + str(me.Shift))
me.ReportNo = rows[0]["report_no"]

try:
    run("ERP.close_order", object="PL100200")
except ProcedureError as e:
    warn(str(e))
```

`run` gives the rows as a list of dicts and raises `ProcedureError` when it fails. `object` is
the own object unless you name another. The script waits for the answer, and all other scripts
wait with it; that time does not count for its time limit. With `wait=False` it goes on at once
and gets no answer.

## Starts by itself

| Start on | For example |
|---|---|
| Change of a tag | `me.State` |
| Condition becomes true | `me.State == 5 and me.Level > 80` |
| Every so many seconds | `60` |
| Every day at a time | `06:00` |

- **For** is an object, or a template: then it works for every object of that template.
- **Wait** gives other tags time to change before the values are read.
- The present value starts nothing when a start is new; the next change does.
- Runs for one database go one after the other, in the order in which they started, with the
  values of that moment.
- Without a connection Skipper keeps up to 1000 runs per database in memory and tries again,
  every 2 seconds to a minute. A run on an interval is not kept.
- Once a run has reached the database it is **never sent again**, also when the answer did not
  come. Let the procedure itself cope with a run that is missing or came twice, for example
  with the batch number as a key.
- A change during a switch-over to the other server still starts it, with the last value. Runs
  that were waiting on the server that failed are lost, except the last one per start. A time
  of day that was missed is done up to an hour later.
- It runs on the server that has the database, and knows the tags of that server only. A button
  on a [screen server](schermserver.md) and a script on a [script server](scriptserver.md) can
  use all tags.

## The result as a tag

The first result of the last run can be used as a tag, also as the trigger of a script:

| Address | Value |
|---|---|
| `sql:report_batch@PL100100#report_no` | Column `report_no` of the first row |
| `sql:report_batch@PL100100#ok()` | Whether the last run succeeded |
| `sql:report_batch@PL100100#error()` | Why not; empty when it did |
| `sql:report_batch@PL100100#time()` | When it ran |

Without `{me}` in the text leave out `@PL100100`; in a template write `@{name}`. The tags have
no value until the first run after a start of the server.

## What is recorded

The [audit trail](operating.md) has every run that a person starts, every run that may change
data, and every run that fails: who or what started it, the values, how long it took and the
first row of the answer. A failed run that nobody started by hand is also on the page *System*,
with its cause.

In a [simulation environment](omgevingen.md) nothing is ever run.
