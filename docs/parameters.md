# Parameters: daily backup and differences

Parameters are settings in the PLC: valve delays, controller gains, level limits, flush
times. The PLC is the master. Skipper reads them, keeps a backup of every day, and records
each value that differs from the previous backup. It never writes a backup to the PLC.

![Parameter screen](images/parameters.png)

## Which attributes are parameters

Tick **Param.** for the attribute in its template (Engineering > Templates), save and
deploy. For a program with standard unit blocks, `skipper step7 --parameters parameters.json`
makes the objects for every parameter DB at once, see [plc-units.md](plc-units.md#parameters).

Use scan group `parameters` for them (the import does): a PLC that has no interval set
for that group reads it once a minute. Set another interval on the PLC in Engineering if
that is too much or too little.

## The screen

Open **Parameters** from Engineering, or `/parameters`. Everyone who can log in may look;
changing the schedule and *Back up now* need the engineer role.

- **PLC servers:** on a [screen server](schermserver.md) with several pairs, choose the pair.
  Every pair backs up its own PLCs and has its own schedule.
- **Daily backup:** time and time zone. When the runtime was down at that time, the backup
  is made after the start. If some parameters have no value yet, it waits up to ten
  minutes and then goes on without them. With redundancy only the active node does it.
  The time zone starts as that of the database server.
- **Backups:** each with the number of parameters, differences, new and removed ones, and
  those that could not be read. Click one to see only that backup.
- **Differences / All values in the backup:** search, and download everything as CSV.

A parameter that cannot be read (PLC off) is not a difference. The next backup that can
read it compares with the last known value.

### Changed via

| | Meaning |
|---|---|
| Skipper | The new value is the last one written through Skipper, with the user (or `script:...`) and time |
| Outside Skipper | Anything else: STEP 7, another panel, the PLC program |
| Address changed | The attribute points to another PLC address since the previous backup |

Only the values at the moment of the backup are compared: a value that was changed and put
back in between leaves no trace here. Turn on *Log* for a parameter to see every change.

## Tables (history database)

| Table | Contents |
|---|---|
| `param_change` | The differences: tag, old and new value, when found, previous backup, source, user |
| `param_backup` | One row per backup |
| `param_value` | Values, stored once in the backup where they first appear |
| `param_unread` | Parameters without a good value in a backup |
| `param_write` | Parameters written through Skipper |
| `param_settings` | Schedule per node |

Nothing is deleted. An unchanged parameter takes no space, so years of backups stay small.
Each backup and each change of the schedule is in the audit trail.
