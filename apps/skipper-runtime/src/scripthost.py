"""Skipper script host: runs the Python scripts of deployed objects.

Started by skipper-runtime as a separate process. Protocol: one JSON object per line,
runtime -> host on stdin, host -> runtime on stdout. Runs one script at a time; the
runtime enforces timeouts by restarting this process.
"""

import faulthandler
import json
import math
import sys
import time
import traceback
import warnings

_out = sys.stdout
_scripts = {}
_sources = {}
_current = None


def _send(obj):
    _out.write(json.dumps(obj, separators=(",", ":"), default=str) + "\n")
    _out.flush()


def write(name, value):
    """Write a tag (goes to the PLC through the runtime)."""
    _send({"op": "write", "tag": name, "value": value, "script": _current})


def log(*parts):
    _send({"op": "log", "script": _current, "msg": " ".join(str(p) for p in parts)})


def warn(*parts):
    """A warning that shows on the System page with the script's name."""
    _send({"op": "log", "level": "warn", "script": _current, "msg": " ".join(str(p) for p in parts)})


def error(*parts):
    """An error that shows on the System page with the script's name; the script goes on."""
    _send({"op": "log", "level": "error", "script": _current, "msg": " ".join(str(p) for p in parts)})


def _show_warning(message, category, filename, lineno, file=None, line=None):
    where = f" (line {lineno})" if filename == _current else ""
    _send({"op": "log", "level": "warn", "script": _current, "msg": f"{category.__name__}: {message}{where}"})


warnings.showwarning = _show_warning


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


def _tools():
    """What every script and every shared function can use."""
    return {
        "__builtins__": __builtins__,
        "tag": tag,
        "write": write,
        "quality": quality, "is_good": is_good,
        "history": history, "history_stats": history_stats, "HistoryError": HistoryError,
        "log": log,
        "run": run, "ProcedureError": ProcedureError,
        "warn": warn,
        "error": error,
        "math": math,
        "time": time,
    }


def _load(scripts):
    _scripts.clear()
    errors = []
    for s in scripts:
        try:
            code = compile(s["code"], s["id"], "exec")
        except SyntaxError as e:
            why = f"line {e.lineno}: {e.msg}"
            errors.append({"id": s["id"], "msg": why})
            if s.get("shared"):
                _share(s["id"], why)
            continue
        _sources[s["id"]] = s["code"].splitlines()
        if s.get("shared"):
            _share(s["id"], code)
            continue
        env = {
            **_tools(),
            "__name__": s["id"],
            "me": Me(s["instance"]),
            "state": {},
            "first_scan": False,
        }
        _remember(s, env)
        _scripts[s["id"]] = (code, env)
    _send({"op": "loaded", "count": len(_scripts), "errors": errors})


def _source(script_id, line):
    lines = _sources.get(script_id, [])
    return lines[line - 1].strip() if line and 0 < line <= len(lines) else None


def _run(script_id, timeout_ms=None, first=False):
    global _current
    entry = _scripts.get(script_id)
    if entry is None:
        _send({"op": "error", "id": script_id, "msg": "not loaded"})
        return
    code, env = entry
    env["first_scan"] = first
    _current = script_id
    t0 = time.perf_counter()
    if timeout_ms:
        # Shortly before the runtime stops this process for a time-out, write where every
        # thread is to stderr: the runtime reads the script's line from it.
        faulthandler.dump_traceback_later(timeout_ms * 0.8 / 1000, exit=False)
    try:
        _exec(script_id, code, env)
        _send({"op": "done", "id": script_id, "ms": (time.perf_counter() - t0) * 1000})
    except Exception as e:  # noqa: BLE001 - every script error goes back to the runtime
        line = None
        trace = []
        inside = ""
        for frame in traceback.extract_tb(e.__traceback__):
            if frame.filename == script_id:
                line = frame.lineno
                inside = ""
                trace.append({"line": frame.lineno, "function": frame.name, "text": _source(script_id, frame.lineno)})
            elif frame.filename in _shared:
                text = _source(frame.filename, frame.lineno)
                inside = f" (in {frame.filename}, line {frame.lineno}: {text})"
                trace.append({"line": frame.lineno, "function": f"{frame.filename}.{frame.name}", "text": text})
        _send({
            "op": "error", "id": script_id, "msg": f"{type(e).__name__}: {e}{inside}", "line": line,
            "type": type(e).__name__, "text": _source(script_id, line), "trace": trace,
        })
    finally:
        if timeout_ms:
            faulthandler.cancel_dump_traceback_later()
        _current = None


def main():
    _send({"op": "ready", "python": sys.version.split()[0]})
    for line in sys.stdin:
        msg = json.loads(line)
        op = msg.get("op")
        if op == "values":
            _take(msg)
        elif op == "load":
            _load(msg["scripts"])
        elif op == "run":
            _run(msg["id"], msg.get("timeout_ms"), msg.get("first", False))
        elif op == "forget":
            _forget(msg["id"])
        elif op == "ping":
            _send({"op": "pong"})


if __name__ == "__main__":
    main()
