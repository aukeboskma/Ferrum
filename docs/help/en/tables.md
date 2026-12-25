# Values in a table
<!-- screens: /query -->

*Table* (`/query`) shows history as rows and columns: values, alarms, events and batches. You do
not need to know a database for it, and you cannot break anything: you only look.

It is not in the menu, because few people use it. Open it from a [trend](trends.md) with the
button **Table**, which takes the tags and the period along, or type `/query` behind the address of
Skipper. Then keep it as a bookmark.

![Table with averages](../../images/query.png)

## Making a table

1. Choose the **Data**: values of tags, alarms, events with a reason or batches. Engineers also have
   the audit trail.
2. Choose the **Period**, or fill in *From* and *To* yourself.
3. For values: add tags. Type part of a name, or click **Object…** for a whole tank or line.
4. Click **Show table**.

| Rows | What you get |
|---|---|
| Average per interval | one row per minute, hour or day; the easiest for a report |
| Value at a fixed interval | what the value was at 10:00, 11:00 and so on |
| Every change | a row for every moment that one of the tags changed |

An empty cell means that the value was not reliable then, or that nothing was stored yet.

## More than fits

The screen shows at most 1,000 rows and says so when there are more. **Excel** takes everything along.

## Using it again

**Link** copies the address of this table. With *Last 24 hours* or *Yesterday* the link always gives
the newest values; with your own period it always gives the same ones. **Trend** draws the same tags.

More: [Excel and the audit trail](excel-and-audit.md) · [Export to Excel](../../excel.md).
