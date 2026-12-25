# Your first object
<!-- screens: /ide /eng /io -->

This page takes you from a PLC address to a value on the screen. You need the role *engineer*. Try it
in a [simulation](servers-and-environments.md) first.

## How it fits together

| Word | Meaning | Example |
|---|---|---|
| PLC | where the values come from | `PLC1` |
| Template | what every object of a kind has | `Tank`, with a level and a temperature |
| Object | one real thing, made from a template | `TA100100` |
| Attribute | one value of it | `Level` |
| Tag | object and attribute together | `TA100100.Level` |

You describe a tank once, in the template. A hundred tanks are then a hundred objects. A change in
the template goes to all of them.

## Step by step

Open *Objects and displays* (`/ide`) in the workspace *Engineering*. Is that workspace not in the list?
Then engineering is done on a server of its own: open the address of that one.

1. **The PLC.** Choose **+ New ▾**, then *New PLC*. Fill in the IP address and the rack and slot:
   usually 0 / 2 for an S7-300 and 0 / 3 for an S7-400. Other devices: see
   [Connections](connections.md).
2. **The template.** Choose **+ New ▾**, then *New template*, and add attributes with
   **+ Attribute**. Fill in the type and the PLC address. With a pattern such as
   `DB{db}.DBD{base+4}` one template serves every tank.
3. **Logging and alarms.** Tick **Log** to keep the history. The *deadband* leaves out small changes.
   Under **Alarms** you add limits.
4. **The object.** Drag the template to the model at the bottom left. Give it a name, choose the PLC
   and fill in the parameters, such as `db` and `base`.
5. **Save** (Ctrl+S). Nothing changes in the plant yet.
6. **Deploy.** Click the object with the right mouse button and choose **Deploy**. Skipper shows what
   will happen. From then on it reads the values.

The dot in front of an object shows how it stands:

| Dot | Meaning |
|---|---|
| green | runs as you saved it |
| orange | changed since the last deploy |
| open | does not run |
| red | deleted, but still running |

## Checking out

An object opens read-only. Click **Check out** to change it; colleagues then cannot. **Check in** saves
it and gives it back. 🔒 with a name means that a colleague has it.

## All addresses in one list

*I/O list* (`/io`) holds every PLC address under a tag name. You can paste from Excel, or import a
STEP 7 symbol table with its sources. An attribute then refers to the name (`@TA100100.Level`), so an
address only has to be changed in one place.

![I/O list](../../images/io-list.png)

## Many objects at once

- **Import** takes a file that was made with **Export**.
- **All objects** has the bulk import from CSV or from AVEVA System Platform.

More: [The development environment](../../ontwikkelomgeving.md) (Dutch) · [I/O list](../../io-list.md) ·
[Import from System Platform](../../aveva-import.md) · [Versions](../../versioning.md).
