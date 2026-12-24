# Logs

The page **Logs** (`/logs`, workspace Administration, engineers only) shows the technical logs
of all VMs together: Skipper itself, PostgreSQL, the votes and Ubuntu. For what happened *and
why*, look at [System](systeembewaking.md) first; the logs are for what is behind it.

![The logs of all machines around a switch-over](images/logs.png)

## Searching

- **Machine, service, severity, period:** the services of Skipper and the databases come first,
  the parts of Ubuntu after them.
- **Search:** every word must be in the line, `"text between quotes"` stays together and
  `-word` must not be there. Capitals make no difference.
- **Follow** adds new lines every few seconds. **Older lines** goes back and stops following.
- **Click a line** for the whole text. *All machines around this moment* shows what every machine
  wrote from a minute before to a minute after. An event on the page System has the same link.
- **Save as file** gives the lines of the filters as text (20,000 at most, times in UTC).
- The filters are in the address, so a search can be bookmarked or sent.

A search for a rare word in everything that is kept can take many seconds; after 15 seconds it
stops and the page asks for a shorter period.

## How it works

`skipper-agent` on every VM reads the journal of systemd (`journalctl --follow`) and writes it to
the database `skipper_monitor`. The place in the journal is stored together with the lines, so
after an outage of the database or the agent it goes on exactly where it was. The journal of the
VM is the buffer: only what the VM itself has deleted by then is missing.

- The severity comes from the text for programs that give none to the journal, such as Skipper.
- Passwords in the form `password=...` or `PASSWORD '...'` are replaced by `***`.
- A yellow box on top names the machines of which the log is missing or behind, and why.

To protect the VM with the configuration database, there are limits, in
`/etc/skipper/agent.toml` (the values here are the defaults):

```toml
[logs]
enabled = true
days = 14               # older lines are deleted
max_lines = 1000000     # per VM, about 330 MB; beyond this the oldest go sooner
max_per_minute = 1000   # per service; the rest is counted in one line, not copied
```

`skipper-fleet` writes this file again when it installs a VM; it does not know `[logs]` yet.

## Not here

- The management VM and the Windows client: they have no agent.
- Lines of the level *debug*. They stay in the journal of the VM.
