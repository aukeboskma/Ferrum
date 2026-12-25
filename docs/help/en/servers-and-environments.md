# Servers and environments
<!-- screens: /dashboard /system /logs /diagnostics /nodes /environments /simulation -->

## Is everything running?

| Page | Question it answers |
|---|---|
| *Dashboard* (`/dashboard`) | Is everything healthy? One look |
| *System* (`/system`) | What happened, and why? |
| *Diagnostics* (`/diagnostics`) | Does this PLC answer, and how fast? |
| *Logs* (`/logs`) | What exactly did a server write down? |

Start with *System*. It shows every switch-over, lost connection and failed script with its cause in
plain language. The logs are only for what is behind it.

![Dashboard](../../images/dashboard.png)

**Limits and alarms…** on *System* sets when Skipper raises an alarm about itself, such as a disk that
gets full.

## When a server fails

A pair has an active server and a reserve. When the active one fails, the reserve takes over by itself
in a few seconds. You see it on the *Dashboard* and as an alarm.

For maintenance an engineer switches over with the button **Switch over to …** on the *Dashboard*, with
a second click to confirm. Reading the PLCs pauses for a few seconds.

When the history database is away, the servers keep the values on their own disk and send them later.

## Which server reads which PLC

*PLCs per server pair* (`/nodes`) divides the PLCs over the servers. A change works after the next
deploy.

## Environments

An environment is a Skipper of its own, with its own objects, displays, users and history. Its name is
at the top right of every screen.

| Kind | PLCs |
|---|---|
| Production | the real ones |
| Test | real ones, for example a test PLC |
| Simulation | none: Skipper imitates them. Nothing you do reaches the plant |

On *Environments* (`/environments`), **New environment** makes a copy of an existing one. A simulation
as a copy of production is the place to practise and try things out.

In a simulation, *Simulation load* (`/simulation`) makes all values change at once, to see what the
servers can handle.

More, in Dutch: [System monitoring](../../systeembewaking.md) · [Dashboard](../../dashboard.md) ·
[Environments](../../omgevingen.md) · [Servers and updates](../../beheer-vm.md).
In English: [Logs](../../logs.md) · [Diagnostics](../../diagnostics.md).
