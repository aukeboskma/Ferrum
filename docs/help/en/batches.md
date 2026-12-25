# Batches
<!-- screens: /batches -->

*Batches* (`/batches`) lists the batches of every unit. Choose one on the left for its report.

![Batch report](../../images/batch-report.png)

## What is in the report

- product, recipe, start, end and time on hold;
- the steps with their duration;
- trends, alarms and operator actions during the batch;
- notes, and other batches with the same work ID.

**Download PDF** saves the report. **Choose trends** changes which measurements are in it. **Excel**
saves the list of batches.

A batch that still runs has a report up to now. *End unknown* means that the unit began another
batch while the end of this one was not recorded.

## Comparing with a good batch

1. An engineer opens a batch that went well and clicks **Pin as reference…**.
2. Every later batch of that unit with the same product and recipe is compared with it.
3. You see per step how much longer or shorter it took, and the good batch as a dashed line.

![A batch against its reference](../../images/batch-reference.png)

★ in the list marks a reference.

## A unit is missing

For batches, the template of the unit must tell which attributes hold the batch ID and the step. An
engineer sets that in the template under *Batch binding (ISA-88)*.

More: [Batch report in detail](../../batch-report.md).
