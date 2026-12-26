"""Names of the machines. The start of a name is the role: hmi-1 has the role hmi.

To rename a role, change it here and where it is used; a VM keeps the name that it has. VMs that
were made earlier have an old name, and their settings an old role: both stay valid.
"""

RENAMED = {"scherm": "hmi", "stem": "witness"}  # old: new


def current(name):
    """The present form of a role or of the name of a VM: scherm is hmi, scherm-2 is hmi-2."""
    role, dash, rest = name.partition("-")
    return RENAMED.get(role, role) + dash + rest


def as_known(role, there):
    """The role as a VM knows it: `there` is what it answered, an old name before its update."""
    return there if there in RENAMED and current(there) == role else role
