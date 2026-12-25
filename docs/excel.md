# Export to Excel

The button **Excel** makes an `.xlsx` file of what a screen is about:

| Screen | In the file | Who |
|---|---|---|
| Trend | The visible pens in the period on the screen | everybody |
| Alarms, *History* | The filtered list, a row per alarm or per event | everybody |
| Batches | The list with its filters, with start, end and duration | everybody |
| Audit trail | A period that you choose, with the station and the old and new value | engineer |

Times and numbers are real Excel times and numbers, in the time zone of your PC. The headings
are in the language of the screen, with a filter on every column. The last sheet, *About*,
tells who made the file and when, the period and the filters, and warns when not everything
fitted.

## Values of a trend

Skipper stores a value when it changes, so a value holds until the next one. You choose the
rows:

- **Every change:** a row for every moment that one of the tags changed.
- **Value per step:** what the value was at 10:00, 10:01 and so on.
- **Average per step:** weighted by how long each value lasted.

A cell is empty where the quality was bad or nothing was stored yet.

A step of 24 hours is a day on the clock of your PC, from midnight to midnight.

## The same rows on the screen

`/query` shows these rows as a table: values of tags, alarms, events, batches and, for engineers,
the audit trail. It is not in the menu; the button **Table** of the trend tool opens it, and the
address holds the question, so it can be a bookmark. It asks for the same addresses as below with
`rows=1000` (at most 5,000): the answer is then JSON with the first rows, and `cut` says whether
there is more. For averages it reads only as much history as those rows need.

## Limits

At most 50 tags, 500,000 stored values per tag and 3 million cells for a trend, and 100,000 rows
for the lists. Choose a shorter period or a larger step when *About* says that the file is not
complete. When a tag has more stored values than that, the rows stop at the last one that was read.

The same files are at `/api/export/trend.xlsx`, `alarms.xlsx`, `batches.xlsx` and `audit.xlsx`,
for a script with a user of Skipper:

```bash
curl -u report -OJ 'https://scada.example.com:8443/api/export/trend.xlsx?tags=TA100100.Level&from=2026-01-05T06:00:00Z&to=2026-01-05T14:00:00Z&how=average&every=60&tz=Europe/Amsterdam&lang=en'
```
