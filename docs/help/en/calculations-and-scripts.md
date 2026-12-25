# Calculations and scripts
<!-- screens: /calc -->

## Which one do you need?

| You want | Use |
|---|---|
| a value from other values, such as consumption per hour | a **formula** |
| to know how often and how long something happened | a formula with [events](events.md) |
| to do something when a value changes | a **script** |
| safety, or a reaction within a second | the **PLC**, not Skipper |

## A formula

1. Click **Formula…** in the [trend tool](trends.md) and type, for example,
   `avg(PA100100.Power, 1h)`. You see the line at once.
2. Is it right? Open **Keep as a tag**, give it a name and save.
3. Deploy. From then on Skipper calculates and stores it all the time.

![A formula beside measured values](../../images/calculation-trend.png)

| Formula | Gives |
|---|---|
| `avg(tag, 10m)` | the average of the last 10 minutes |
| `total(tag, 8h)` | the amount from a flow per hour |
| `increase(tag, day)` | how much a counter went up today |
| `hours(tag, week)` | how many hours it was on this week |
| `ago(tag, 1h)` | the value of an hour ago |

*Calculated values* (`/calc`) lists them all. **Calculate the past…** also fills in the time before you
made the formula.

## A script

A script is a piece of Python on a template. Every object of that template runs it: at an interval,
when a value changes, or at a time.

```python
if me.Running and me.Flow < 0.5:
    me.Warning = True
```

`me` is the object itself. `tag('TA100100.Level')` reads another object.

![The script editor](../../images/script-editor.png)

**What can a script do?** above the editor lists all functions. A script that fails is on the page
*System* (`/system`), with the line that went wrong. A script that hangs is switched off until the
next deploy.

A tag does not need a PLC: **+ Internal tag** on the template makes one that Skipper itself keeps.

More: [Calculated values](../../calculations.md) · [Scripts](../../scripts.md).
