# Python scripts

Scripts belong to a template: every object made from it runs them. Edit them in `/ide` or `/eng`,
on the template under **Scripts (Python)**. The editor colours the code, and underlines `me.X`
when the template has no attribute `X`.

![The script editor](images/script-editor.png)

| Key | |
|---|---|
| Tab, Shift+Tab | indent more or less, also for several lines |
| Enter | next line with the same indent, and one deeper after a `:` |
| Ctrl+/ | turn lines into comments and back |
| Esc, then Tab | go to the next field |

**What can a script do?** above the scripts lists the functions; a click puts one at the cursor.

## When a script starts

| In the editor | JSON `trigger` | |
|---|---|---|
| every … ms | `{"on": "interval", "ms": 1000}` | |
| on change of | `{"on": "change", "attribute": "Level"}` | attribute of the own object |
| on change of another object | `{"on": "change", "attribute": "TA100100.Level"}` | also `{tank}.Level`, with a parameter of the template |
| at a time | `{"on": "time", "at": ["06:00", "14:00"], "days": [1, 2, 3, 4, 5]}` | 1 is Monday; without `days` every day |
| only at the start | `{"on": "start"}` | see *First scan* in the [manual](handleiding.md) |
| shared functions | `{"on": "shared"}` | does not run by itself, see below |

Times are on the clock of the plant (`[calc] time_zone`). When no server ran the scripts at that
moment, the script starts up to an hour later. It never starts twice for the same moment, not after
a switch-over and not when the clock goes back in autumn.

## Tags of Skipper itself

A tag does not need a PLC. Press **+ Internal tag** on the template, or type `:=` and the first
value in the address field:

| Address | |
|---|---|
| `:= 5` | starts at 5 |
| `:=` | starts at 0, false or an empty text |

- Such a tag is a normal tag: on displays, in trends, alarms, the history and over MQTT.
- Scripts can always write it. Operators only when the access is *read/write*.
- The value is kept in the history database and survives a restart, a switch-over and a deploy.
  The first value only counts for a new tag.
- An object can have another first value than its template, or an address in a PLC instead.

In JSON: `"internal": {"initial": "5"}`.

## Is the value good?

```python
if is_good('PV', 'TA100100.Level'):
    me.Total = me.PV + tag('TA100100.Level')
else:
    warn('no good value:', quality('PV'))
```

`quality()` gives `good`, `uncertain`, `initial` (nothing read yet), `not_connected`,
`comm_failure`, `device_failure`, `config_error` or `out_of_service`. A name without a dot is an
attribute of the own object.

## History

```python
for p in history('PV', hours=8):
    log(p.time, p.value, p.good)

shift = history_stats('Flow', start='2026-12-24 06:00', end='2026-12-24 14:00')
me.Average = shift.average
```

- The period is `days`, `hours`, `minutes` and `seconds` back from now, or `start` and `end`.
- `history()` begins with the value that already held at the start. It gives at most 10,000 values;
  `limit=` raises that up to 100,000. More is an error, so that nothing goes missing silently.
- `history_stats()` gives `.average`, `.minimum`, `.maximum`, `.first`, `.last`, `.increase` (of a
  counter), `.starts`, `.on_seconds` and `.good_seconds`. The average is weighed by time, and only
  good values count.
- Only tags that are logged have a history. When it cannot be read, the script gets a
  `HistoryError`.
- Waiting for the database does not count for the timeout of the script, up to 30 seconds. Other
  scripts wait in the meantime, so do not ask for long periods every second.

## Shared functions

Make a script that starts with **shared functions**, for example `Dosing`:

```python
def dose(level, factor):
    return round(level * factor, 2)
```

Every script, on any template, can then use it:

```python
from shared.Dosing import dose

me.Dose = dose(me.Level, 0.5)
```

The name is unique in the whole configuration and has only letters, digits and `_`. The functions
do not know `me` or `state`; pass what they need. They are versioned and deployed with their
template, which does not need any objects.

## Other functions

`me`, `tag`, `write`, `state`, `first_scan`, `log`, `warn` and `error` are in the
[manual](handleiding.md), `run` in [stored-procedures.md](stored-procedures.md) and running scripts
on their own servers in [scriptserver.md](scriptserver.md).
