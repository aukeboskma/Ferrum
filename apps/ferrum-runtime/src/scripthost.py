"""Ferrum script host: runs the Python scripts of deployed objects.

Started by ferrum-runtime as a separate process. Protocol: one JSON object per line,
runtime -> host on stdin, host -> runtime on stdout. Runs one script at a time; the
runtime enforces timeouts by restarting this process.
"""

import json
import math
import sys
import time
import traceback

_out = sys.stdout
_values = {}
_scripts = {}
_current = None


def _send(obj):
    _out.write(json.dumps(obj, separators=(",", ":"), default=str) + "\n")
    _out.flush()


def tag(name, default=None):
    """Current value of any tag, e.g. tag("TA-110129.Niveau")."""
    return _values.get(name, default)


def write(name, value):
    """Write a tag (goes to the PLC through the runtime)."""
    _send({"op": "write", "tag": name, "value": value, "script": _current})


def log(*parts):
    _send({"op": "log", "script": _current, "msg": " ".join(str(p) for p in parts)})


class Me:
    """The own instance: me.PV reads <instance>.PV, me.Start = True writes it."""

    __slots__ = ("_name",)

    def __init__(self, name):
        object.__setattr__(self, "_name", name)

    def __getattr__(self, attr):
        key = self._name + "." + attr
        if key not in _values:
            raise AttributeError(f"{key} has no value (yet)")
        return _values[key]

    def __setattr__(self, attr, value):
        write(self._name + "." + attr, value)

    def __getitem__(self, attr):
        return self.__getattr__(attr)

    def __setitem__(self, attr, value):
        self.__setattr__(attr, value)

    def __repr__(self):
        return f"<{self._name}>"


def _load(scripts):
    _scripts.clear()
    errors = []
    for s in scripts:
        try:
            code = compile(s["code"], s["id"], "exec")
        except SyntaxError as e:
            errors.append({"id": s["id"], "msg": f"line {e.lineno}: {e.msg}"})
            continue
        env = {
            "__builtins__": __builtins__,
            "__name__": s["id"],
            "me": Me(s["instance"]),
            "tag": tag,
            "write": write,
            "log": log,
            "state": {},
            "math": math,
            "time": time,
        }
        _remember(s, env)
        _scripts[s["id"]] = (code, env)
    _send({"op": "loaded", "count": len(_scripts), "errors": errors})


def _run(script_id):
    global _current
    entry = _scripts.get(script_id)
    if entry is None:
        _send({"op": "error", "id": script_id, "msg": "not loaded"})
        return
    code, env = entry
    _current = script_id
    t0 = time.perf_counter()
    try:
        _exec(script_id, code, env)
        _send({"op": "done", "id": script_id, "ms": (time.perf_counter() - t0) * 1000})
    except Exception as e:  # noqa: BLE001 - every script error goes back to the runtime
        line = None
        for frame in traceback.extract_tb(e.__traceback__):
            if frame.filename == script_id:
                line = frame.lineno
        _send({"op": "error", "id": script_id, "msg": f"{type(e).__name__}: {e}", "line": line})
    finally:
        _current = None


def main():
    _send({"op": "ready", "python": sys.version.split()[0]})
    for line in sys.stdin:
        msg = json.loads(line)
        op = msg.get("op")
        if op == "values":
            _values.update(msg["v"])
        elif op == "load":
            _load(msg["scripts"])
        elif op == "run":
            _run(msg["id"])
        elif op == "forget":
            _forget(msg["id"])
        elif op == "ping":
            _send({"op": "pong"})


if __name__ == "__main__":
    main()
