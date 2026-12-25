# Manual entry
<!-- screens: /entry -->

Some values are filled in by hand, such as a result from the laboratory that did not come in by
itself. An engineer decides which values those are.

![The page Manual entry](../../images/manual-entry.png)

## Filling in a value

1. Open *Manual entry* (`/entry`). You see every value that you may fill in, with its limits and who
   filled it in last. On a process display you can also click the value itself.
2. Click **Fill in** and type the value. A comma and a dot are both a decimal sign.
3. Add a remark, such as the number of the sample.
4. Click **Save**.

Skipper then watches for five seconds whether the value stays. When the PLC program overwrites it,
you are told so.

> The value counts from the moment you save it, not from the moment the sample was taken.

Your name, the old and new value and the remark are in the audit trail and in the
[batch report](batches.md).

## For engineers

On the attribute in the template, choose the access *read/write*, open **Security** and tick that
operators fill it in, with a minimum and maximum. Save and deploy.

More: [Manual entry in detail](../../manual-entry.md).
