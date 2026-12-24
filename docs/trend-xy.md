# Two measurements against each other

**X against Y** in the trend tool (`/trend`) sets two pens against each other, such as pressure
against flow. It shows whether they move together, and whether that changed: a pump that wears
gives less pressure at the same flow, and its points move away from the old ones.

![Pressure against flow of a pump](images/trend-xy.png)

1. Add the two measurements as pens, or a [formula](calculations.md) or a pen shifted in time.
2. Click **X against Y** and choose which is X and which is Y. ⇄ swaps them.
3. Choose the period as in a normal trend.

| Setting | Meaning |
|---|---|
| Y later | For a measurement that reacts later, such as a temperature after a valve: takes Y this many seconds after X |
| Colour by time | The older, the fainter |
| Colour by step or batch | Those of the unit of the pens. When that has no batch, of the batch that ran then, if there was only one |
| Scale (table of pens) | A fixed minimum and maximum instead of the automatic scale |

Hover over a point for its time, values, batch and step. Click it to see that moment in time.

The dashed line is the straight line that fits best. *Explains 94%* means that this line
accounts for 94% of the spread in Y; the rest has another cause, or the relation is not a
straight line. It does not prove that X causes Y.

A point is one of 1000 moments, spread evenly over the period, at which both have a good value.
Between two stored values the last one counts. Over a long period the server summarises the
values first, so short peaks can be missing here; the normal trend does show them.

The choice is saved with **Save** and goes along in **Link**.
