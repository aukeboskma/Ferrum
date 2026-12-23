# Central I/O list

Every PLC address is in one list, under a tag name. An attribute of an object links to the
tag name; the PLC and address come from the list. You never type an address in an object,
and when an address changes in the PLC you change it in one place.

![I/O list](images/io-list.png)

Open it with **I/O list** in the development environment (`/ide`) or the engineering screen, or at `/io` (role *engineer*,
`[config_db]` needed). The list belongs to the configuration database, so systems with
their own database have their own list.

## Filling the list

A line has a tag name, PLC, STEP 7 address, data type and description. Tag names may hold
dots, brackets and spaces, like STEP 7 symbols; every name occurs once.

- **Like a spreadsheet.** Type in a cell, or in the empty line at the bottom. Copy and
  paste blocks from and to Excel (Ctrl+C/V), fill down (Ctrl+D), clear (Delete), undo
  (Ctrl+Z), sort by clicking a heading. The data type is filled in from the address when
  you leave it empty (`DBX` = BOOL, `DBW` = WORD, `DBD` = DWORD).
- **Import from STEP 7**: a symbol table (`.sdf`, `.asc`, `.seq`) together with AWL
  sources. Choose the data blocks to take; each member becomes a tag `<DB name>.<member>`.
- **Import from CSV or Excel**: columns tag, PLC, address, type and description, with
  English or Dutch headings in any order. System Platform references such as
  `PLC1.Slow.DB10,X4.02` are understood too.
- **From objects that already have addresses**: see *Link in bulk* below.

An import first shows what is new, changed or skipped. When two PLCs use the same symbol
names, give one of them a prefix. Nothing is stored until you press **Save**.

The column *Used by* shows which attributes use a tag; the filter **Not used anywhere**
finds the rest. A tag that is linked cannot be deleted. When you rename one, the links
follow.

## Linking attributes

The tab **Attributes** lists every attribute of every object with its tag, address and
status. The filter **Without I/O** shows what still has to be linked. Type a few letters
in the column *I/O tag* to pick a tag, or paste a column of tag names from Excel.

![Linking in bulk](images/io-list-link.png)

**Link in bulk** works on the selected lines, or on all lines shown:

- **By name**: with the pattern `{object}.{attribute}`, attribute `Open` of `YV100100`
  gets tag `YV100100.Open`. By default capitals, dots, dashes and spaces do not matter, so
  `yv-100100_open` is found as well.
- **By address**: attributes with a typed address get the tag with that address, and if
  you want, tags are added for addresses that are not in the list yet. This moves an
  existing project to the list.

You see beforehand how many attributes will be linked, and how many have no tag, a tag of
another type or a name that is not unique.

In the engineering screen the address fields take a tag as well: type `@` or part of the
name and choose. Below the field you see the PLC and address.

### On a template

A link on a template, such as `@{name}.Open`, links that attribute for every object of the
template; `{name}` is the object name, and parameters of the object work too. New objects
then find their I/O by themselves. One object can still have its own tag or address, or
`-` for none.

Addresses and patterns such as `DB{db}.DBD{base+4}` keep working next to links.

## Going live

An object keeps the PLC and address behind its links as they were when it was saved. When
you save a changed address in the list, every object linked to it gets a new version, and
**Deploy** puts it into use. The history of an object and the audit trail show old and new
addresses.

- A link to a tag that is not in the list (yet) can be saved: the attribute has no address
  until the tag arrives. It is reported when saving and shown in red.
- The attribute decides how the bytes are read, so a WORD tag can be linked to an INT
  attribute. A tag of another size is refused.
- An object may use tags from more than one PLC.

## API

| Route | What |
|---|---|
| `GET /api/eng/io` | List and the I/O of all attributes |
| `GET /api/eng/io/search?q=` | Tags containing all words |
| `POST /api/eng/io/lookup` | `{"names": []}` -> these tags |
| `POST /api/eng/io/import` | Files (base64) -> tags, saves nothing |
| `POST /api/eng/io/save` | `upsert`, `delete`, `rename`, `links`, `comment`, `dry_run` |

`/api/eng/save` and `skipper import` take the same changes to the list under `io`, next to
templates and objects.
