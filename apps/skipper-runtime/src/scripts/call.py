"""Running a stored procedure or statement of a database from a script: run().

Part of the script host, see scripthost.py. The runtime runs it, with the rules that an
engineer gave the procedure, and answers with one line. Until then new values still come in.
"""

import datetime as _dt
import faulthandler
import json
import sys


class ProcedureError(RuntimeError):
    """The procedure did not run, or the database refused it."""


def _plain(name, v):
    if isinstance(v, (_dt.datetime, _dt.date, _dt.time)):
        return v.isoformat()
    if isinstance(v, float) and v - v != 0:
        raise ValueError(f"{name} is {v}: not a number that a database takes")
    return v


def _ask(msg, error):
    """Ask the runtime something, and wait for the answer."""
    _send({**msg, "script": _current})
    # Waiting is not hanging: the runtime stops the clock of the script as well.
    faulthandler.cancel_dump_traceback_later()
    while True:
        line = sys.stdin.readline()
        if not line:
            raise SystemExit
        msg = json.loads(line)
        if msg["op"] == "values":
            _take(msg)
        elif msg["op"] == "forget":
            _forget(msg["id"])
        elif msg["op"] == "answer":
            break
    faulthandler.dump_traceback_later(max(msg["left_ms"] * 0.8, 1) / 1000, exit=False)
    if "error" in msg:
        raise error(msg["error"])
    return msg


def run(procedure, object=None, wait=True, **values):
    """Run a procedure that an engineer made under a database, for example

        rows = run("ERP.report_batch", batch=me.BatchId, state="done")

    Gives the rows of the answer as dicts. `object` is what {me} is in its text: the own
    object, unless another name is given. With wait=False the script goes on at once,
    without an answer. Raises ProcedureError when it fails."""
    msg = {
        "op": "run", "procedure": procedure, "wait": bool(wait),
        "object": str(object or _current.split(".")[0]),
        "values": {k: _plain(k, v) for k, v in values.items()},
    }
    if not wait:
        _send({**msg, "script": _current})
        return None
    msg = _ask(msg, ProcedureError)
    return [dict(zip(msg["columns"], row)) for row in msg["rows"]]
