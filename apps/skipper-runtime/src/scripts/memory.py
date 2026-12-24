"""The memory of a script (`state`) as text, so that it survives a restart and a switch-over.

Part of the script host, see scripthost.py. JSON, with a mark for what JSON does not know:
{"$": "tuple", "v": [...]}. Reading it back gives the same types.
"""

import collections as _collections
import datetime as _datetime
import json

# More than this per script would hold up the other scripts and fill the database.
_MEMORY_MAX = 256 * 1024
_kept = {}
_complained = {}
# Found while loading: told at the first run, because the runtime then waits for one answer.
_unread = {}

_LISTS = {"tuple": tuple, "set": set, "frozenset": frozenset}
_TIMES = {"datetime": _datetime.datetime, "date": _datetime.date, "time": _datetime.time}


def _pack(v, where):
    t = type(v)
    if v is None or t in (bool, int, str):
        return v
    if t is float:
        return v if v - v == 0 else {"$": "float", "v": repr(v)}
    if t is list:
        return [_pack(x, f"{where}[{i}]") for i, x in enumerate(v)]
    if t is dict:
        if all(type(k) is str for k in v) and "$" not in v:
            return {k: _pack(x, f"{where}[{k!r}]") for k, x in v.items()}
        return {"$": "dict", "v": [[_pack(k, where), _pack(x, f"{where}[{k!r}]")] for k, x in v.items()]}
    if t.__name__ in _LISTS and t is _LISTS[t.__name__]:
        items = [_pack(x, where) for x in v]
        if t is not tuple:  # a set has no order: the same set must give the same text
            items.sort(key=repr)
        return {"$": t.__name__, "v": items}
    if t is _collections.deque:
        return {"$": "deque", "v": [_pack(x, where) for x in v], "max": v.maxlen}
    if t.__name__ in _TIMES and t is _TIMES[t.__name__]:
        return {"$": t.__name__, "v": v.isoformat()}
    if t is _datetime.timedelta:
        return {"$": "timedelta", "v": [v.days, v.seconds, v.microseconds]}
    raise TypeError(f"{where} is a {t.__name__}")


def _unpack(v):
    if type(v) is list:
        return [_unpack(x) for x in v]
    if type(v) is not dict:
        return v
    kind = v.get("$")
    if kind is None:
        return {k: _unpack(x) for k, x in v.items()}
    x = v["v"]
    if kind == "float":
        return float(x)
    if kind == "dict":
        return {_unpack(k): _unpack(y) for k, y in x}
    if kind in _LISTS:
        return _LISTS[kind](_unpack(y) for y in x)
    if kind == "deque":
        return _collections.deque((_unpack(y) for y in x), v["max"])
    if kind in _TIMES:
        return _TIMES[kind].fromisoformat(x)
    if kind == "timedelta":
        return _datetime.timedelta(*x)
    raise ValueError(f"unknown type {kind}")


def _complain(script_id, why):
    """Once for every reason, not at every run."""
    if _complained.get(script_id) != why:
        _complained[script_id] = why
        _send({"op": "log", "level": "warn", "script": script_id, "msg": why})


def _remember(script, env):
    """Give a script that is loaded the memory it had."""
    text = script.get("state")
    _kept.pop(script["id"], None)
    if text:
        try:
            env["state"].update(_unpack(json.loads(text)))
            _kept[script["id"]] = text
        except Exception as e:  # noqa: BLE001 - the script must start, but not in silence
            _unread[script["id"]] = f"memory cannot be read back, starting empty: {type(e).__name__}: {e}"


def _forget(script_id):
    entry = _scripts.get(script_id)
    if entry:
        entry[1]["state"] = {}
        _kept.pop(script_id, None)


def _exec(script_id, code, env):
    """Run the script, and hand its memory over when that changed; also after an error."""
    if script_id in _unread:
        _complain(script_id, _unread.pop(script_id))
    ran = {"op": "ran", "id": script_id}
    try:
        exec(code, env)
        ran["ok"] = True
    finally:
        try:
            state = env.get("state")
            if type(state) is not dict:
                raise TypeError(f"state is a {type(state).__name__} and no dict")
            text = json.dumps(_pack(state, "state"), separators=(",", ":"))
            if len(text) > _MEMORY_MAX:
                raise TypeError(f"state is {len(text) // 1024} kB, more than {_MEMORY_MAX // 1024} kB")
            if text != _kept.get(script_id, "{}"):
                _kept[script_id] = ran["state"] = text
            _complained.pop(script_id, None)
        except (TypeError, ValueError, RecursionError) as e:
            _complain(script_id, f"memory is not kept at a switch-over: {e}")
        _send(ran)
