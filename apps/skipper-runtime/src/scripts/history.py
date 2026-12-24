"""Logged values from a script: history() and history_stats().

Part of the script host, see scripthost.py. The runtime reads the history database.
"""

import collections as _collections
import datetime as _datetime
import types as _types


class HistoryError(RuntimeError):
    """The history could not be read."""


Point = _collections.namedtuple("Point", "time value good")


def _moment(t):
    return t.isoformat() if isinstance(t, (_datetime.datetime, _datetime.date)) else t


def _history(name, days, hours, minutes, seconds, start, end, **more):
    back = ((days * 24 + hours) * 60 + minutes) * 60 + seconds
    return _ask({
        "op": "history", "tag": _full(name), "back_s": back,
        "start": _moment(start), "end": _moment(end), **more,
    }, HistoryError)


def history(name, days=0, hours=0, minutes=0, seconds=0, start=None, end=None, limit=10000):
    """Logged values, oldest first, each with .time, .value and .good:

        for p in history("PV", hours=8): ...
        history("TA100100.Level", start="2026-12-24 06:00", end="2026-12-24 14:00")

    The first one is the value that already held at the start. More than `limit` values is a
    HistoryError."""
    a = _history(name, days, hours, minutes, seconds, start, end, limit=limit)
    return [Point(_datetime.datetime.fromisoformat(t), v, good) for t, v, good in a["rows"]]


def history_stats(name, days=0, hours=0, minutes=0, seconds=0, start=None, end=None):
    """What a period comes down to, weighed by time and with good values only: .average,
    .minimum, .maximum, .first, .last, .increase (of a counter), .starts, .on_seconds and
    .good_seconds."""
    a = _history(name, days, hours, minutes, seconds, start, end, stats=True)
    return _types.SimpleNamespace(**dict(zip(a["columns"], a["rows"][0])))
