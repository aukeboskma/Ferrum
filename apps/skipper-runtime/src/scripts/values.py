"""Current values of the tags, and how good they are: tag(), quality(), is_good().

Part of the script host, see scripthost.py.
"""

_values = {}
# Only the tags whose value is not good.
_quality = {}


def _take(msg):
    """New values from the runtime."""
    v = msg["v"]
    bad = msg.get("q")
    if _quality:
        for name in _quality.keys() & v.keys():
            del _quality[name]
    if bad:
        _quality.update(bad)
    _values.update(v)


def _full(name):
    """PV is an attribute of the own object, TA100100.PV a tag of any object."""
    return name if "." in name else f"{_current.split('.')[0]}.{name}"


def tag(name, default=None):
    """Current value of any tag, e.g. tag("TA100100.Level")."""
    return _values.get(name, default)


def quality(name):
    """How good a value is: "good", "uncertain", "initial" (nothing read yet), "not_connected",
    "comm_failure", "device_failure", "config_error" or "out_of_service"."""
    name = _full(name)
    return _quality.get(name) or ("good" if name in _values else "initial")


def is_good(*names):
    """Whether all these values are good: if is_good("PV", "TA100100.Level"): ..."""
    return all(quality(n) == "good" for n in names)
