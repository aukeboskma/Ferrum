# Manual entry

Operators can fill in a value by hand and write it to the PLC, or to an internal tag, for example a laboratory result
that normally comes in by itself. An engineer decides per value whether that is possible. Every
other value stays as it was.

![The page Manual entry](images/manual-entry.png)

## For operators

* **Operation → Manual entry** (`/entry`) lists all values you may fill in: the value now, the
  limits, and who filled it in last, when and with what remark.
* On a **process display** or a **faceplate**, click the value itself. The same dialog opens.

A comma and a dot are both a decimal sign. After saving, Skipper checks for five seconds whether
the value stays. If the PLC program overwrites it at once, you see that.

The entry is in the audit trail with your name, the old and new value and the remark. The trend
shows it as an operator action on the time axis, and the [batch report](batch-report.md) lists it
with the actions. The history has the value from the moment it was entered, not from the moment
the sample was taken.

## For engineers

In the template, per attribute:

1. **Access:** read/write. With "read/write, simulation only" the value can be tried in a
   simulation, and is refused for a real PLC ([operating.md](operating.md)).
2. **Security** (button below Access): tick **Filled in by operators** and give a minimum and a
   maximum. The runtime refuses a value outside them, on every screen. Leave them empty for a text.
3. Save and deploy.

The function on the same dialog is the right that is needed. `value.write` is there for every
operator; use an own name such as `lab.entry` to give it to some of them on `/rights`. A
confirmation with a password or a second person works here too.

In an import file:

```json
{ "name": "pH", "data_type": "REAL", "io": "DB{db}.DBD0", "access": "read_write",
  "operate": { "function": "lab.entry", "entry": { "min": 4.0, "max": 9.0 } } }
```

The limits are for people. A script writes without them.

## Automatic, and by hand when needed

There is one value, and the last one to write wins:

* **The laboratory system writes to the PLC:** make that same address available for manual entry.
  The next automatic result replaces what was filled in.
* **Skipper reads the result from the laboratory system** ([rest-sql.md](rest-sql.md)): that
  attribute (`LabResult`) is read-only. Make a second attribute for manual entry, in the PLC or as
  an [internal tag](scripts.md) without a PLC, and use that one everywhere else. A template script
  that starts on a change of `LabResult` copies every new result:

  ```python
  me.Moisture = me.LabResult
  ```

  What an operator filled in stays until the next result with another value, also after a restart.
