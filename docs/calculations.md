# Calculated values

A formula over tags, tried out in the trend tool and kept as a tag that Skipper calculates and
stores all the time. The result is a tag like any other: in trends, displays, alarms, MQTT,
Excel and the data warehouse.

![A formula beside measured values](images/calculation-trend.png)

## Try a formula in the trend tool

1. Open `/trend` and add the tags you want to compare with.
2. Click **Formula…** next to the pens and type, for example,
   `avg(PA100100.Power, 1h) / avg(PA100100.Flow, 1h)`. Skipper checks it while you type.
3. Click **Show in the trend**.

The line is calculated from the history for the window you look at. Nothing is stored, and the
`viewer` role is enough. It can be zoomed, shifted in time, compared between batches, shared
as a link and saved in the trend library. The Excel export leaves formulas out.

## Keep it as a tag

![Keep a formula as a tag](images/calculation-save.png)

An `engineer` opens **Keep as a tag** in the same window, gives a name such as `EC100100` and a
unit, and clicks **Save**. This makes an object of the template `Calculation`, with the tag
`EC100100.Value`. It is calculated and stored **after the next deploy** (Engineering > Deploy),
from that moment on. Filling in the period before it is not possible yet; the trend tool does
show the formula over the past.

## A formula on a template

In Engineering, type `=` and a formula where an attribute has its PLC address, and next to it
how often it is calculated (every 10 seconds unless you say otherwise). Every object of the
template then has the value.

- `Power` is an attribute of the same object, `PA100200.Power` one of another object.
- `{meter}.Energy` uses the parameter `meter` of the object.
- One object can have a formula of its own in its overrides.
- A formula can use the result of another one. A circle is refused when you save.

A change of a formula gives a new version, like every other change, and works from the next
deploy. Results that are already stored stay as they are.

## The language

| | |
|---|---|
| Arithmetic | `+ - * / %`, brackets |
| Compare | `== != < <= > >=`, `and`, `or`, `not`. True is 1, false is 0 |
| Functions | `min max avg abs floor ceil`, `round(x, decimals)`, `clamp(x, low, high)`, `if(condition, a, b)`, `bit(x, number)` |
| Names with other characters | between braces: `{TA100100.PL100100-Out}` |

Over time, with a tag and a period:

| | |
|---|---|
| `avg(tag, 10m)`, `min`, `max` | average weighted by time, lowest and highest value |
| `total(tag, 8h)` | sum of a value per hour: m³/h gives m³, kW gives kWh |
| `increase(tag, day)` | how much a counter went up, also when it was reset in between |
| `hours(tag, week)` | hours that the tag was not zero |
| `count(tag, day)` | how often it went from zero to something else |
| `ago(tag, 1h)` | the value of an hour ago |

A period is `30s`, `10m`, `8h` or `7d` (31 days at most) back from now, or `hour`, `day`, `week` or
`month` since it began.

When less than half of a period has values there is no result; when less than 90% has, the
result is marked uncertain. Texts cannot be used.

## Which server calculates

On **Engineering > Servers** (`/nodes`) *Calculated values* is a row between the PLCs. Choose the
server or pair that calculates them, and deploy. By default that is the pair that new PLCs go
to. To keep heavy formulas away from the servers that read PLCs, add a pair of the same kind,
give it no PLCs and choose it here:

```bash
sudo skipper-fleet add calc-1a plc 192.168.1.71
sudo skipper-fleet add calc-1b plc 192.168.1.72
sudo skipper-fleet apply
```

![Calculated values on a server pair of their own](images/calculation-servers.png)

All results come from the stored values, not from memory:

- The second server of a pair goes on where the first one stopped, without a gap and without
  double results.
- After a standstill the missed results are caught up, for up to seven days.
- Values that reach the history late, for example after a network failure, are worked into the
  results.

Results are therefore a few seconds behind the measured values. Use a PLC, not a formula, for
interlocks and other fast reactions.

When calculating stops or a formula has to be skipped, the cause is on the System page.

## Settings

In `runtime.toml`, only when the defaults do not fit:

```toml
[calc]
lag_s = 5                        # how far results stay behind the clock
max_catch_up_h = 168             # after a longer standstill, go on from the present
time_zone = "Europe/Amsterdam"   # whose midnight begins a day, week or month
```

The formula of a tag and the time from which it was used are in the table `calc_formula` of the
history database.
