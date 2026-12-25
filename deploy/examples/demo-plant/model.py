"""The objects of the demo plant: writes demo-plant.json (see README.md)."""

import json
from pathlib import Path

HERE = Path(__file__).parent


def nl(text):
    return {"nl": text}


def attr(name, data_type, io, **more):
    return {"name": name, "data_type": data_type, "io": f"DB{{db}}.{io}", **more}


def bit(name, byte, n, **more):
    at = "{base}" if byte == 0 else f"{{base+{byte}}}"
    return attr(name, "BOOL", f"DBX{at}.{n}", scan_group="fast", **more)


def real(name, byte, **more):
    at = "{base}" if byte == 0 else f"{{base+{byte}}}"
    return attr(name, "REAL", f"DBD{at}", role="analog", **more)


def command(name, byte, n, function, status, confirm="none"):
    return bit(name, byte, n, access="read_write", operate={"function": function, "confirm": confirm, "status": status})


def fault(message, dutch, priority):
    return [{"name": "FAULT", "condition": {"op": "equals", "value": True}, "priority": priority,
             "message": message, "message_i18n": nl(dutch)}]  # fmt: skip


def device_commands(function, bit_name, status):
    return [
        command("ManMode", 2, 0, "mode.manual", "Hand", "confirm"),
        command(bit_name, 2, 1, function, status),
        command("AlarmReset", 2, 2, "fault.reset", "Storing"),
        command("AlarmSupressMode", 2, 3, "mode.service", "Onderdrukt", "confirm"),
        command("SimMode", 2, 4, "mode.service", "Simulatie", "confirm"),
    ]


def modes(byte):
    return [bit("Hand", byte, 4, historize=True), bit("Simulatie", byte, 5), bit("Onderdrukt", byte, 6), bit("UnAck_Fault", byte, 7)]


def batch(byte):
    """What a unit tells about its batch, from this even byte on; see demo_plc/batches.rs."""
    return [
        attr("BatchID", "D_INT", f"DBD{byte}", historize=True, role="identity", description="Number of the batch, 0 without one"),
        attr("WorkID", "D_INT", f"DBD{byte + 4}", role="identity", description="Number of the work order"),
        attr("StepNo", "INT", f"DBW{byte + 8}", historize=True, role="state", description="Step of the batch"),
        attr("Product", {"STRING": 20}, f"DBB{byte + 10}", role="identity"),
        attr("Recipe", {"STRING": 20}, f"DBB{byte + 32}", role="identity"),
    ]


BATCH = {"batch_id": "BatchID", "step": "StepNo", "work_id": "WorkID", "product": "Product", "recipe": "Recipe", "held": "AnyPhaseHeld"}

# Steps of the batches: number, text and phase, in English and Dutch. Loaded with the displays.
STEP_TEXTS = [
    {"scope": scope, "step_no": no, "lang": lang, "text": text, "phase": phase}
    for scope, steps in {
        "Demo_Line": [(10, ("Start-up", "Opstarten")), (20, ("Production", "Productie")), (30, ("Push out product", "Product uitduwen")), (40, ("Rinse", "Naspoelen"))],
        "TP_Tank": [(10, ("Fill", "Vullen")), (20, ("Store", "Bewaren")), (30, ("Empty", "Legen"))],
    }.items()
    for no, texts in steps
    for lang, text in zip(("en", "nl"), texts)
    for phase in [text]
]  # fmt: skip


TEMPLATES = [
    {"name": "Demo_Valve", "level": "control_module", "parameters": ["db", "base"],
     "description": "Valve of the demo plant", "attributes": [
        bit("IsOpen", 0, 0, historize=True), bit("IsDicht", 0, 1, historize=True), bit("Open", 0, 2, historize=True),
        bit("Storing", 0, 3, historize=True, alarms=fault("Valve fault", "Klepstoring", 600)),
        *modes(0), bit("Main_Fault", 1, 0), *device_commands("valve.operate", "ManMain1", "Open")]},
    {"name": "Demo_Motor", "level": "control_module", "parameters": ["db", "base"],
     "description": "Pump or agitator of the demo plant", "attributes": [
        bit("Draait", 0, 0, historize=True), bit("Fwd_FB", 0, 1, historize=True),
        bit("Storing", 0, 3, historize=True, alarms=fault("Motor fault", "Motorstoring", 300)),
        *modes(0), bit("Fwd_Fault", 1, 0), *device_commands("motor.operate", "ManRun", "Draait")]},
    {"name": "Demo_Measurement", "level": "control_module", "parameters": ["db", "base"],
     "description": "Measurement of the demo plant", "attributes": [
        real("PV", 0, historize=True, log_deadband=0.05), bit("Storing", 4, 0)]},
    {"name": "Demo_Controller", "level": "control_module", "parameters": ["db", "base"],
     "description": "PID controller of the demo plant", "attributes": [
        # A parameter, so that an operator sees it and a supervisor changes it.
        real("SP", 0, historize=True, unit="°C", access="read_write", parameter=True,
             operate={"function": "parameter.write", "confirm": "confirm"}),
        real("PV", 4, historize=True, unit="°C", log_deadband=0.05),
        real("CV", 8, historize=True, unit="%", log_deadband=0.2), bit("Actief", 12, 0, historize=True)]},
    {"name": "Demo_Line", "level": "unit", "parameters": ["db"],
     "description": "Pasteuriser of the demo plant", "batch": BATCH, "attributes": [
        attr("Prod_State", "INT", "DBW0", historize=True, description="State of the production phase"),
        attr("Prod_C", "D_INT", "DBD2", access="read_write", description="Command to the production phase"),
        attr("Prod_StepNo", "INT", "DBW6"),
        attr("AnyPhaseRunning", "BOOL", "DBX8.0"), attr("AnyPhaseHeld", "BOOL", "DBX8.1", historize=True),
        attr("Diverted", "BOOL", "DBX8.2", historize=True,
             alarms=fault("Temperature too low: product goes back to the balance tank",
                          "Temperatuur te laag: product gaat terug naar de voorloopbak", 200)),
        attr("Total", "REAL", "DBD10", unit="m³", historize=True, log_deadband=0.1, role="analog"), *batch(14)]},
]  # fmt: skip

# The parts of the plant, so that a role can operate one and only look at another.
TEMPLATES.append({"name": "Demo_Area", "level": "area", "parameters": [], "description": "Part of the demo plant", "attributes": []})
AREAS = {"10": ("Intake", "Raw milk intake", "Ontvangst rauwe melk"), "15": ("Pasteurising", "Pasteuriser", "Pasteur"),
         "20": ("Storage", "Pasteurised milk storage", "Opslag gepasteuriseerde melk")}  # fmt: skip

INSTANCES = [{"name": n, "template": "Demo_Area", "description": d, "description_i18n": nl(t)} for n, d, t in AREAS.values()]


def area(name):
    """By the first digits of the number: `PU100010` is in section 10."""
    return AREAS[name.lstrip("ABCDEFGHIJKLMNOPQRSTUVWXYZ")[:2]][0]


_next = {}


def add(name, template, plc, description, dutch, parent=None, unit=None, alarms=None):
    size, db = {"Demo_Valve": (4, 10), "Demo_Motor": (4, 11), "Demo_Measurement": (6, 12), "Demo_Controller": (14, 13), "Demo_Line": (0, 14)}[template]
    db += plc * 100
    base = _next.get(db, 0)
    _next[db] = base + size
    i = {"name": name, "template": template, "device": f"PLC{plc}", "description": description, "description_i18n": nl(dutch),
         "parameters": {"db": str(db), **({"base": str(base)} if size else {})}}  # fmt: skip
    i["parent"] = parent or area(name)
    if unit:
        i["overrides"] = {"PV": {"unit": unit, **({"alarms": alarms} if alarms else {})}}
    INSTANCES.append(i)


def tanks(plc, product, dutch):
    for n in (1, 2, 3):
        s = f"{plc}00{n}"
        tank = f"TA{s}00"
        add(f"PV{s}01", "Demo_Valve", plc, f"Inlet {tank}", f"Inlaat {tank}", tank)
        add(f"PV{s}02", "Demo_Valve", plc, f"Outlet {tank}", f"Uitlaat {tank}", tank)
        add(f"RW{s}03", "Demo_Motor", plc, f"Agitator {tank}", f"Roerwerk {tank}", tank)


# Section 10: intake.
tanks(1, "raw milk", "rauwe melk")
add("PU100010", "Demo_Motor", 1, "Intake pump", "Ontvangstpomp")
add("FT100020", "Demo_Measurement", 1, "Intake flow", "Debiet ontvangst", unit="m³/h")
add("TT100030", "Demo_Measurement", 1, "Intake temperature", "Temperatuur ontvangst", unit="°C")
add("PU100050", "Demo_Motor", 1, "Pump to the pasteuriser", "Pomp naar de pasteur")
# Section 15: pasteuriser, on PLC1 so that it follows the intake tanks.
add("WW150100", "Demo_Line", 1, "Pasteuriser", "Pasteur")
P = "WW150100"
add("LT150110", "Demo_Measurement", 1, "Level balance tank", "Niveau voorloopbak", P, "%")
add("PU150120", "Demo_Motor", 1, "Product pump", "Productpomp", P)
add("FT150130", "Demo_Measurement", 1, "Product flow", "Productdebiet", P, "m³/h")
add("TT150150", "Demo_Measurement", 1, "Temperature after regeneration", "Temperatuur na regeneratie", P, "°C")
add("TT150160", "Demo_Measurement", 1, "Pasteurising temperature", "Pasteurisatietemperatuur", P, "°C")
add("TIC150160", "Demo_Controller", 1, "Pasteurising temperature control", "Regeling pasteurisatietemperatuur", P)
add("TT150170", "Demo_Measurement", 1, "Outlet temperature", "Uitlaattemperatuur", P, "°C")
add("CV150180", "Demo_Measurement", 1, "Steam valve position", "Stand stoomklep", P, "%")
add("PV150190", "Demo_Valve", 1, "Diversion valve (open = to storage)", "Omloopklep (open = naar opslag)", P)
add("PU150200", "Demo_Motor", 1, "Hot water pump", "Heetwaterpomp", P)
add("PT150210", "Demo_Measurement", 1, "Product pressure", "Productdruk", P, "bar")
# Section 20: storage.
tanks(2, "pasteurised milk", "gepasteuriseerde melk")
add("PU200010", "Demo_Motor", 2, "Delivery pump", "Afleverpomp")
add("FT200020", "Demo_Measurement", 2, "Delivery flow", "Debiet aflevering", unit="m³/h")
add("TT200030", "Demo_Measurement", 2, "Delivery temperature", "Temperatuur aflevering", unit="°C")


def model():
    """The tanks of redundancy-test.json, with everything around them."""
    m = json.loads((HERE.parent / "redundancy-test.json").read_text())
    for a in m["templates"][0]["attributes"]:
        for alarm in a.get("alarms", []):
            alarm["condition"]["limit"] = 90  # that test wants an alarm sooner
    tank = m["templates"][0]
    tank["attributes"] += [*batch(28), attr("AnyPhaseHeld", "BOOL", "DBX82.0", historize=True)]
    tank["batch"] = BATCH
    m["templates"] += TEMPLATES
    for i in m["instances"]:
        i["parent"] = area(i["name"])
    m["instances"] += INSTANCES
    return m


def write(name, value):
    (HERE / name).write_text(json.dumps(value, indent=1, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    write("demo-plant.json", model())
