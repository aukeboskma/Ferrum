# Trends
<!-- screens: /trend -->

*Trend* (`/trend`) draws the history of values. You cannot break anything here: you only look.

![Trend with steps and phases](../../images/trend-phase.png)

## Making a trend

1. Add a tag: type part of its name. Or click **Object…** and choose a tank, line or motor with
   everything below it.
2. Choose the period: from 15 minutes to 30 days, or drag in the chart to zoom in.
3. **Save** keeps the trend under a name. **Trends…** opens it again, on every workstation. An operator
   or engineer can share it with everybody.

| In the chart | What it does |
|---|---|
| drag | zoom in |
| Shift + drag | move in time |
| arrow keys ← and → | back and forward in time |
| arrow keys ↑ and ↓ | zoom out and zoom in, around the cursor |
| click | put a reference cursor to measure from |
| double-click | back to the previous zoom |
| right mouse button | write a note at that moment |

**● Live** lets the chart follow the clock. **Link** copies a link to exactly this trend for a
colleague.

## What you can see

- **Colours in the background** are the steps of the unit.
- **Bars above the chart** are the batches, phases, alarms and events. Click one to zoom in on it.
- **Dashed lines** are the alarm limits.
- **Actions**: who changed which value, and notes.
- **A grey hatched area** means that Skipper was not collecting data at that time.

A line stays level until a new value is stored. Small changes are left out on purpose, so a straight
line does not have to be a fault.

## Comparing

| You want to compare with | Use |
|---|---|
| yesterday or last week | **Compare…** at the pen |
| other batches | **Compare batches** |
| another measurement, such as pressure against flow | **X against Y** |
| a calculation | **Formula…**, see [Calculations and scripts](calculations-and-scripts.md) |

**Table** shows the same tags as [rows and columns](tables.md). **Excel** saves the values of the
period, see [Excel and the audit trail](excel-and-audit.md).

More: [X against Y](../../trend-xy.md) · [Calculated values](../../calculations.md).
