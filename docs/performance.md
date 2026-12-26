# Performance and heavy load

How to put a heavy load on Skipper, what was measured, and which part uses which core.

## Heavy load in a simulation

Open a simulation environment (see [omgevingen.md](omgevingen.md)) and go to `/simulation`, or
click *Load* next to the name of the environment. Everyone can look; an engineer can switch.

![Heavy load page](images/simulation-load.png)

- **Every value changes with each scan** of its scan class, in every simulated PLC. A lower
  percentage changes only part of the values.
- **Values with an alarm change once a minute,** otherwise nothing but alarms would be left.
  With *Alarm storm too* they change with each scan as well. Batch numbers and other identities
  always change once a minute.
- **Valves, motors and phases do not react** while the load runs, because their values are being
  overwritten.
- **It ends by itself,** after 8 hours at most. The memory of every PLC then goes back to what it
  was before the load started. A restart of the runtime also ends it.
- Start and stop are in the audit trail. Outside a simulation environment the runtime refuses.

The history really is written, at about 100 bytes per value before compression. 100,000 values
per second is about 36 GB per hour. Use a simulation environment whose databases you can miss.

The same is available as `GET` and `POST /api/simulation/load`
(`{"percent":100,"minutes":15,"alarms":false}`, or `null` to stop).

## What uses which core

| Part | Cores |
|---|---|
| PLC drivers | One task per PLC, spread over all cores. |
| History | One to four writers side by side (one per core), only as many as needed. |
| PostgreSQL | One process per connection, so per writer. |
| Web server | Every browser connection on any core. |
| Screens | **One core per browser window.** Each monitor with its own window has its own core. |

A browser draws one window on one core; no web page can change that. Panes within one window
share that core. So the way to use more cores on a client is a window per monitor, and the way to
keep one window fast is to draw less:

- Only what really changed is drawn again.
- Drawing is spread over frames, so a click is handled in between. When more changes than fit,
  the screen skips intermediate values and shows the latest one.
- Hidden layers, and windows that are not visible, are not drawn until you look at them.
- All blinking runs on one clock.

## Measured

On one machine with 4 cores, with the runtime, PostgreSQL and the load together. The PLCs are
simulated in the runtime, so network and PLC response times are not included.

| Load | Before | Now |
|---|---|---|
| 172,000 tags, 4 times per second: changes per second | 470,000 (all cores full, late scans) | 650,000 (no late scans) |
| The same: values stored per second | 120,000 | 400,000 |
| 344,000 tags, 4 times per second: changes per second | not measured | 1,300,000 with 1.9 cores |

Above about 400,000 values per second the database was the limit. The rest then waits on disk
(store-and-forward) and is stored later.

A screen on which every element changes every second (without a graphics card, so a normal
workstation should do better):

| Elements | Before | Now |
|---|---|---|
| 500, use of its core | 43% | 15% |
| 2,000 | 3 frames/s, blocked up to 0.4 s | 43 frames/s, blocked up to 0.08 s |
| 5,000 | 1 frame/s, blocked up to 2 s | 7 frames/s, blocked up to 0.24 s |

A real display of about 100 elements takes 7% of one core. 5,000 changing elements on one screen
still is not smooth: split such a display.

## PostgreSQL

With the default settings PostgreSQL could not sustain 100,000 values per second: it wrote almost
1 GB per second to disk, because `max_wal_size` (1 GB) was full every second or so and every page
was then written in full again. With `deploy/tune-postgres.sh` the same load took 20 to 40 MB per
second and nothing was left waiting.

The installation scripts run it. For a server that already exists:

```bash
sudo deploy/tune-postgres.sh --dry-run   # shows what would change
sudo deploy/tune-postgres.sh             # changes it; restarts PostgreSQL if needed
```

It sets `max_wal_size` (a tenth of the disk, 16 GB at most), `checkpoint_timeout`,
`wal_compression`, `wal_buffers` and, only when nobody set it yet, `shared_buffers`. Values that
are already higher stay. After a crash PostgreSQL may need a few minutes longer to start.

### Connections

A PLC server keeps 12 to 14 connections to the databases open, an operator or engineering server
11 to 14, and every simulation environment on a server as many again. PostgreSQL allows 100 by
default, which about nine VMs use up. `skipper-fleet apply` therefore allows 100, plus 25 for every
server that runs Skipper and 5 for every VM, rounded up to a hundred and at least 300. PostgreSQL
restarts when the limit goes up, so not for every new VM. A higher value that is already there stays.

A new database pair starts with the same number. A pair that already exists keeps its limit of 200:
change `max_connections` with `patronictl -c /etc/patroni/config.yml edit-config` and restart both.

A system alarm warns from 80 % and becomes a fault at 95 %.
