# Change sets for parameters

A change set changes up to 50 parameters in one go, with a preview, a reason and a check of
every row. Open **Change sets** from Engineering or Parameters, or `/parameter-sets`. It is
separate from the [daily backup](parameters.md): Skipper never writes a backup back.

1. Choose parameters and enter the new values and a reason. **Make preview** reads the
   current values from the PLC and saves the proposal. Nothing is written.
2. Check the old and new values, the address and the limits.
3. **Execute this set** asks for confirmation and starts.
4. Every row is checked again, written, and read back from the PLC.

## What may be written

An attribute must be marked as a parameter and be writable. A row also passes the checks of a
single write ([operating.md](operating.md)):

- *simulation only* attributes are refused in every other environment;
- the user needs the right for the function of the attribute;
- a command attribute only takes its allowed values;
- an attribute or function that needs a password or a second person cannot be in a set. Write
  it by itself.

On top of that an engineer can set a minimum, a maximum and a role per parameter. Without
such a rule a set needs the role supervisor or engineer. These rules hold for change sets only, not for
single writes, scripts or the PLC's own panels.

A row is refused when, after the preview, the PLC value, address, deployment or rule has
changed.

## Execution and failure

- One set runs at a time per history database. A set runs once, also after a restart or a
  double click. It goes on when the browser closes.
- The intention to write a row is stored before the write is sent.
- The set stops at a refusal, a different value on reading back, or an unknown result. The
  rows after it are skipped. **Earlier rows stay changed; there is no rollback.**
- A row that is *unconfirmed* may have been written. After a crash a set can stay on
  *started*. Check the PLC; Skipper never resumes or repeats by itself.

This is not a transaction in the PLC. Between the check and the write, the PLC program can
change the value. If several parameters must change at the same moment, the PLC program has to
support that.

Every row that was tried goes to the audit trail with the set number, reason, user, old and
new value and result. The daily backup shows the change as made through Skipper.

## Database and API

The tables `parameter_set` and `parameter_set_rule` are made in the history database at first
use. Existing tables do not change.

| Route | Role | What |
|---|---|---|
| `GET /api/parameter-sets` | viewer | Last 100 sets, writable parameters and rules |
| `GET /api/parameter-sets/detail?id=1` | viewer | One set with its rows |
| `POST /api/parameter-sets` | operator | Proposal: `reason`, `changes: [{tag, value}]`, value as text |
| `POST /api/parameter-sets/execute` | operator | Execute once: `{"id": 1}` |
| `PUT /api/parameter-sets/rules` | engineer | `tag`, `reason`, `rule: {min, max, role}` |
