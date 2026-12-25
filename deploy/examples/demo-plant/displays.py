"""The displays of the demo plant: writes demo-displays.json (see README.md)."""

from model import STEP_TEXTS, nl, write

W, H = 1920, 856  # 1920 x 1000 with the menu of 144 on top
RAW, DONE, HOT, STEAM, SIGNAL = "@product", "@product_done", "@hot_water", "@steam", "@signal"
INK, MUTED = "@text", "@muted"
RUNNING = 1152
STATES = [(512, "Idle", "Rust", "@shade"), (1152, "Running", "Loopt", "@active"), (2048, "Complete", "Klaar", "@requested"),
          (4224, "Held", "Held", "@paused"), (8192, "Aborted", "Afgebroken", "@fault"), (16384, "Stopped", "Gestopt", "@muted")]  # fmt: skip
STATE_MAP = [{"value": v, "text": t, "text_i18n": nl(d), "color": c} for v, t, d, c in STATES]
STATE_TEXT = [{k: m[k] for k in ("value", "text", "text_i18n")} for m in STATE_MAP]


class Display:
    def __init__(self, name, title, dutch, order, **more):
        self.name = name
        self.doc = {
            "title": title, "title_i18n": nl(dutch), "area": "Demo", "order": order, "width": W, "height": H,
            "background": "@background", "crossings": "gap", **more,
            "layers": [
                {"id": "back", "name": "Background"},
                {"id": "pipes", "name": "Pipes"},
                {"id": "eq", "name": "Equipment"},
                {"id": "val", "name": "Values", "operator": True},
                {"id": "tags", "name": "Tag names", "name_i18n": nl("Tagnamen"), "operator": True},
            ],
            "elements": [],
        }  # fmt: skip

    def add(self, type_, layer, **e):
        e = {k: v for k, v in e.items() if v is not None}
        self.doc["elements"].append({"id": f"e{len(self.doc['elements']) + 1}", "type": type_, "layer": layer, **e})

    def rect(self, x, y, w, h, **more):
        self.add("rect", "back", x=x, y=y, w=w, h=h, **{"fill": "@field", "stroke": "@border", "sw": 1, "rx": 4, **more})

    def text(self, x, y, text, dutch=None, size=14, **more):
        self.add("text", "val", x=x, y=y, text=text, text_i18n=nl(dutch) if dutch else None, size=size, color=more.pop("color", INK), **more)

    def pipe(self, color, *points, tag=None, value=None, sw=5):
        self.add("line", "pipes", points=[list(p) for p in points], stroke=color, sw=sw, pipe=True, flowTag=tag, flowValue=value)

    def routes(self, color, ways):
        """Pipes that share a header: the pipes themselves, and per valve the way of the flow."""
        for _, points in ways:
            self.pipe(color, *points)
        for valve, points in ways:
            tag = f"{valve}.IsOpen"
            self.add("line", "pipes", points=[list(p) for p in points], stroke=color, sw=5, pipe=True, flowTag=tag, visibleWhen=[{"tag": tag, "op": "==", "value": True}])

    def signal(self, *points):
        self.add("line", "back", points=[list(p) for p in points], stroke=SIGNAL, sw=1.2, dash="5 4")

    def symbol(self, symbol, obj, x, y, w, h, faceplate=None, label="below", **more):
        text = {"show": False} if not label else {"layer": "tags", "size": 12, "pos": label} if isinstance(label, str) else {"layer": "tags", "size": 12, **label}
        self.add("symbol", "eq", symbol=symbol, object=obj, x=x, y=y, w=w, h=h, faceplate=faceplate, label=text, **more)

    def value(self, tag, x, y, w=96, h=26, size=14, decimals=1, **more):
        self.add("value", "val", tag=tag, x=x, y=y, w=w, h=h, size=size, decimals=decimals, **more)

    # Equipment; pipes are given by their centre line.
    def valve(self, obj, x, y, down=False):
        """Centre of the valve on the pipe; `down` for a vertical pipe."""
        if down:
            self.symbol("Klep pneumatisch", obj, x - 11, y - 22, 40, 44, "TP Klep", {"pos": "custom", "dx": 48, "dy": 26, "anchor": "start"}, rot=90)
        else:
            self.symbol("Klep pneumatisch", obj, x - 20, y - 31, 40, 44, "TP Klep")

    def pump(self, obj, x, y):
        """Suction at (x, y), discharge at (x + 42, y - 13.5)."""
        self.symbol("Centrifugaalpomp", obj, x - 6, y - 26, 48, 50, "TP Motor")

    def meter(self, obj, x, y, decimals=1):
        """Flow meter on a horizontal pipe, value above it."""
        self.symbol("Flowmeter magnetisch", obj, x - 22, y - 17, 44, 34, "TP Meting")
        self.value(f"{obj}.PV", x - 48, y - 50, decimals=decimals)

    def bubble(self, obj, x, y, pipe_y, symbol="Instrument veld", decimals=1):
        """Instrument at (x, y) connected to a pipe above or below it."""
        self.add("line", "back", points=[[x, y], [x, pipe_y]], stroke=INK, sw=1.2)
        self.symbol(symbol, obj, x - 22, y - 22, 44, 44, "TP Meting", None)
        self.value(f"{obj}.PV", x - 48, y - 52 if y < pipe_y else y + 26, decimals=decimals)

    def tank(self, tank, x, y, w=150, h=290):
        """Tank with its top centre at (x, y), agitator and values."""
        self.symbol("Tank bolle bodem", tank, x - w / 2, y, w, h, "Demo tank", {"pos": "custom", "dx": w + 14, "dy": 48, "anchor": "start", "bold": True, "size": 16}, attrMap={"Niveau": "Level"})
        s = tank[2:6]
        self.symbol("Propellerroerwerk", f"RW{s}03", x - w / 2 + 14, y - 26, 44, 150, "TP Motor", {"pos": "custom", "dx": -4, "dy": 14, "anchor": "end"})
        side = x + w / 2 + 14
        self.value(f"{tank}.Level", side, y + 60, 110, 30, 17, bold=True)
        self.value(f"{tank}.Temp", side, y + 98, 110)
        self.value(f"{tank}.Volume", side, y + 130, 110, decimals=0)
        for i, (phase, text, dutch) in enumerate((("Fill", "Filling", "Vullen"), ("Empt", "Emptying", "Legen"))):
            self.text(side, y + 184 + i * 26, text, dutch, 13, color=MUTED)
            self.value(f"{tank}.{phase}_State", side + 62, y + 168 + i * 26, 84, 22, 12, map=STATE_TEXT, align="middle", unit="")

    def link(self, target, x, y, text, dutch, out=True):
        """Arrow to or from another sheet; y is the centre of the pipe."""
        w = 190
        self.add("symbol", "eq", symbol="Naar ander beeld" if out else "Van ander beeld", x=x, y=y - 18, w=w, h=36, label={"show": False},
                 action={"type": "display", "target": target})  # fmt: skip
        self.text(x + w / 2 + (0 if out else 10), y + 5, text, dutch, 13, anchor="middle", action={"type": "display", "target": target})

    def frame(self, title, dutch, sheet, legend):
        """Drawing frame with a title block and the colours of the pipes, like on a P&ID."""
        self.rect(10, 10, W - 20, H - 20, fill="@sheet", stroke=INK, sw=1.5, rx=0)
        x, y = W - 430, 10  # the zoom buttons are at the bottom
        self.rect(x, y, 420, 80, stroke=INK, sw=1.5, rx=0)
        self.add("line", "back", points=[[x, y + 48], [x + 420, y + 48]], stroke=INK, sw=1)
        self.add("line", "back", points=[[x + 300, y + 48], [x + 300, y + 80]], stroke=INK, sw=1)
        self.text(x + 14, y + 31, title, dutch, 19, bold=True)
        self.text(x + 14, y + 69, "Demo plant, simulated PLC", "Demofabriek, gesimuleerde PLC", 13)
        self.text(x + 314, y + 69, f"Sheet {sheet} / 3", f"Blad {sheet} / 3", 13)
        for i, (color, text, dutch) in enumerate(legend):
            lx = 40 + i * 230
            self.add("line", "back", points=[[lx, H - 34], [lx + 44, H - 34]], stroke=color, sw=5)
            self.text(lx + 54, H - 29, text, dutch, 13)


RAW_KEY = (RAW, "Raw milk", "Rauwe melk")
DONE_KEY = (DONE, "Pasteurised milk", "Gepasteuriseerde melk")


def overview():
    d = Display("Demo overview", "Overview", "Overzicht", 1, home=True)

    def panel(x, w, title, dutch, target):
        d.rect(x, 16, w, 496)
        d.text(x + 20, 50, title, dutch, 20, bold=True)
        d.add("button", "eq", x=x + w - 136, y=28, w=120, h=32, text="Open P&ID", text_i18n=nl("Naar P&ID"), size=14, action={"type": "display", "target": target})

    panel(16, 610, "1  Intake", "1  Ontvangst", "Demo intake")
    panel(655, 610, "2  Pasteuriser", "2  Pasteur", "Demo pasteuriser")
    panel(1294, 610, "3  Storage", "3  Opslag", "Demo storage")

    def tanks(x0, plc, color, end):
        ways = []
        for n in (1, 2, 3):
            t, x = f"TA{plc}00{n}00", x0 + (n - 1) * 190
            d.symbol("Tank bolle bodem", t, x - 60, 110, 120, 230, "Demo tank", {"pos": "above", "bold": True, "size": 14}, attrMap={"Niveau": "Level"})
            d.value(f"{t}.Level", x - 48, 190, 96, 30, 17, bold=True)
            d.value(f"{t}.Temp", x - 48, 226)
            ways.append((f"PV{plc}00{n}0{2 if plc == 1 else 1}", [(x, 322), (x, 440), (end, 440)]))
        d.routes(color, ways)

    tanks(131, 1, RAW, 560)
    tanks(1409, 2, DONE, 1300)
    d.pump("PU100050", 560, 440)
    d.pipe(RAW, (602, 426.5), (810, 426.5), (810, 330), tag="PU100050.Draait")
    d.symbol("Pasteur", None, 760, 190, 400, 140, label=None, action={"type": "faceplate", "object": "WW150100", "faceplate": "Demo line"})
    d.pipe(DONE, (1110, 330), (1110, 440), (1300, 440), tag="PV150190.IsOpen")
    d.valve("PV150190", 1200, 440)
    d.value("WW150100.Prod_State", 675, 84, 180, 40, 19, map=STATE_TEXT, align="middle", bold=True, unit="",
            anim=[{"type": "color", "target": "fill", "rules": [
                {"when": [{"attr": "Prod_State", "op": "==", "value": 1152}], "color": "@requested"},
                {"when": [{"attr": "Prod_State", "op": "==", "value": 4224}], "color": "@paused"}], "else": "@equipment"}], object="WW150100")  # fmt: skip
    for x, tag, text, dutch in ((875, "TT150160.PV", "Temperature", "Temperatuur"), (1010, "FT150130.PV", "Flow", "Debiet"), (1140, "WW150100.Total", "Total", "Totaal")):
        d.text(x, 90, text, dutch, 13, color=MUTED)
        d.value(tag, x, 98, 112, 30, 17, bold=True)
    d.text(1185, 300, "Too cold", "Te koud", 15, bold=True, color="@fault", visibleWhen=[{"tag": "WW150100.Diverted", "op": "==", "value": True}])
    d.add("alarm_list", "val", x=16, y=528, w=932, h=276, size=13, columns="short")
    d.add("trend", "val", x=964, y=528, w=940, h=276, span_s=3600,
          tags=["TA100100.Level", "TA100200.Level", "TA200100.Level", "TA200200.Level", "TT150160.PV"])  # fmt: skip
    d.text(20, 832, "Click a tank, valve, pump or the pasteuriser to operate it. Right-click for more.",
           "Klik op een tank, klep, pomp of de pasteur om hem te bedienen. Klik rechts voor meer.", 14, color=MUTED)  # fmt: skip
    return d


def tank_sheet(d, plc, color, first, into, out):
    """Three tanks between an inlet header on top and an outlet header below, to the pump at `out`."""
    xs = [first + i * 420 for i in range(3)]
    names = [f"{plc}00{n}" for n in (1, 2, 3)]
    d.routes(color, [(f"PV{s}01", [*into, (x, 80), (x, 200)]) for s, x in zip(names, xs)])
    x1, y1 = out
    d.routes(color, [(f"PV{s}02", [(x, 467), (x, 600), (x1 - 50, 600), (x1 - 50, y1), out]) for s, x in zip(names, xs)])
    for s, x in zip(names, xs):
        d.valve(f"PV{s}01", x, 135, down=True)
        d.valve(f"PV{s}02", x, 550, down=True)
        d.tank(f"TA{s}00", x, 200)


def intake():
    d = Display("Demo intake", "P&ID intake", "P&ID ontvangst", 2)
    d.frame("Intake", "Ontvangst", 1, [RAW_KEY])
    tank_sheet(d, 1, RAW, 640, [(480, 80)], (1600, 660))
    d.symbol("Tankwagen", None, 40, 612, 180, 74, label=None)
    d.text(130, 706, "Road tanker", "Tankwagen", 13, anchor="middle")
    d.pipe(RAW, (216, 660), (266, 660), tag="PU100010.Draait")
    d.pump("PU100010", 266, 660)
    d.pipe(RAW, (308, 646.5), (480, 646.5), (480, 80), tag="PU100010.Draait")
    d.meter("FT100020", 390, 646.5)
    d.bubble("TT100030", 420, 330, 330)
    d.add("line", "back", points=[[442, 330], [480, 330]], stroke=INK, sw=1.2)
    d.pump("PU100050", 1600, 660)
    d.pipe(RAW, (1642, 646.5), (1690, 646.5), tag="PU100050.Draait")
    d.link("Demo pasteuriser", 1690, 646.5, "Pasteuriser", "Pasteur")
    return d


def storage():
    d = Display("Demo storage", "P&ID storage", "P&ID opslag", 4)
    d.frame("Storage", "Opslag", 3, [DONE_KEY])
    tank_sheet(d, 2, DONE, 480, [(230, 80)], (1440, 690))
    d.link("Demo pasteuriser", 40, 80, "Pasteuriser", "Pasteur", out=False)
    d.pump("PU200010", 1440, 690)
    d.pipe(DONE, (1482, 676.5), (1712, 676.5), tag="PU200010.Draait")
    d.meter("FT200020", 1550, 676.5)
    d.bubble("TT200030", 1660, 630, 676.5)
    d.symbol("Tankwagen", None, 1708, 628, 180, 74, label=None, flip=True)
    d.text(1798, 722, "Delivery", "Aflevering", 13, anchor="middle")
    return d


def pasteuriser():
    d = Display("Demo pasteuriser", "P&ID pasteuriser", "P&ID pasteur", 3)
    d.frame("Pasteuriser", "Pasteur", 2, [RAW_KEY, DONE_KEY, (HOT, "Hot water", "Heet water"), (STEAM, "Steam", "Stoom")])
    runs = "PU150120.Draait"

    def section(x, y, w, h, text="", dutch="", dx=0):
        d.symbol("Platenwarmtewisselaar", None, x, y, w, h, label=None)
        if text:
            d.text(x + w / 2 + dx, y + h + 18, text, dutch, 13, anchor="start" if dx else "middle")

    # Raw milk: balance tank, pump, flow meter, regeneration, heating, holding tube.
    d.link("Demo intake", 40, 80, "Intake", "Ontvangst", out=False)
    d.pipe(RAW, (230, 80), (270, 80), (270, 250), tag="PU100050.Draait")
    d.symbol("Open bak", "LT150110", 230, 250, 150, 110, "TP Meting", "left", attrMap={"Niveau": "PV"})
    d.value("LT150110.PV", 257, 290)
    d.pipe(RAW, (305, 360), (305, 420), (400, 420), tag=runs)
    d.pump("PU150120", 400, 420)
    d.pipe(RAW, (442, 406.5), (660, 406.5), tag=runs)
    d.meter("FT150130", 560, 406.5)
    d.pipe(RAW, (780, 406.5), (960, 406.5), tag=runs)
    d.bubble("TT150150", 870, 340, 406.5)
    coil = [(1080, 406.5), (1160, 406.5)]
    for x in (1160, 1220, 1280):
        coil += [(x, 300), (x + 30, 300), (x + 30, 406.5), (x + 60, 406.5)]
    d.pipe(RAW, *coil, (1550, 406.5), tag=runs)
    d.text(1235, 432, "Holding tube, 15 s", "Houderbuis, 15 s", 13, anchor="middle")
    d.bubble("TT150160", 1470, 330, 406.5)
    # Too cold: back to the balance tank. Warm enough: through regeneration and cooling to storage.
    d.pipe(RAW, (1550, 406.5), (1550, 130), (340, 130), (340, 250), tag="WW150100.Diverted")
    d.text(1000, 120, "Too cold: back to the balance tank", "Te koud: terug naar de voorloopbak", 13, anchor="middle")
    d.pipe(DONE, (1550, 406.5), (1700, 406.5), (1700, 730), (720, 730), (720, 466), tag="PV150190.IsOpen")
    d.valve("PV150190", 1645, 406.5)
    d.pipe(DONE, (720, 340), (720, 200), (960, 200), tag="PV150190.IsOpen")
    d.pipe(DONE, (1080, 200), (1690, 200), tag="PV150190.IsOpen")
    d.bubble("TT150170", 1190, 232, 200)
    d.bubble("PT150210", 1330, 232, 200, decimals=2)
    d.link("Demo storage", 1690, 200, "Storage", "Opslag")
    # Hot water, heated by steam.
    hot = "PU150200.Draait"
    d.pipe(HOT, (990, 466), (990, 660), (1040, 660), tag=hot)
    d.pump("PU150200", 1040, 660)
    d.pipe(HOT, (1082, 646.5), (1400, 646.5), (1400, 590), (1330, 590), tag=hot)
    d.pipe(HOT, (1180, 590), (1050, 590), (1050, 466), tag=hot)
    d.symbol("Buizenwarmtewisselaar", None, 1180, 565, 150, 50, label=None)
    d.pipe(STEAM, (1600, 520), (1255, 520), (1255, 565), tag="TIC150160.Actief")
    d.text(1608, 525, "Steam", "Stoom", 14)
    d.symbol("Regelklep", "CV150180", 1450, 489, 40, 44, "TP Meting")
    d.value("CV150180.PV", 1498, 480, 80, 24, 13, decimals=0)
    # Control loop.
    d.signal((1448, 330), (1420, 330), (1420, 446), (1448, 446))
    d.signal((1470, 468), (1470, 489))
    d.symbol("Instrument SCADA", "TIC150160", 1448, 424, 44, 44, "Demo controller", None)
    d.text(1500, 442, "SP", size=12, color=MUTED)
    d.value("TIC150160.SP", 1522, 426, 88, 22, 13)
    section(660, 340, 120, 126, "Regeneration", "Regeneratie", 12)
    section(960, 340, 120, 126)
    section(960, 148, 120, 104, "Cooling", "Koeling")
    d.text(1020, 330, "Heating", "Verhitting", 13, anchor="middle")
    d.add("card", "val", x=40, y=540, w=430, object="WW150100", faceplate="Demo line", title="{object}  {description}", size=14, rowH=26,
          statusAttr="Prod_State", statusMap=STATE_MAP, rows=[
              {"label": "Production", "label_i18n": nl("Productie"), "attr": "Prod_State", "map": STATE_TEXT},
              {"label": "Temperature", "label_i18n": nl("Temperatuur"), "attr": "TT150160.PV", "decimals": 1},
              {"label": "Flow", "label_i18n": nl("Debiet"), "attr": "FT150130.PV", "decimals": 1},
              {"label": "Total", "label_i18n": nl("Totaal"), "attr": "Total", "decimals": 1}])  # fmt: skip
    d.text(40, 706, "Click the block to start, hold or stop production.", "Klik op het blok om de productie te starten, te pauzeren of te stoppen.", 13, color=MUTED)
    return d


def trends(name, title, dutch, order, upper, lower):
    d = Display(name, title, dutch, order)
    d.add("time_range", "val", x=16, y=12, w=900, h=44, span_s=3600, presets="1h,8h,24h,7d")
    d.add("trend", "val", x=16, y=68, w=944, h=440, period=True, tags=upper)
    d.add("trend", "val", x=976, y=68, w=928, h=440, period=True, tags=lower)
    d.add("alarm_history", "val", x=16, y=524, w=1888, h=282, size=13)
    return d


def menu():
    d = Display("Demo menu", "Demo menu", "Demomenu", 9)
    d.doc.pop("area")
    d.doc.update(width=W, height=144, layers=[{"id": "menu", "name": "Menu"}])

    def item(i, text, dutch, **more):
        return {"id": i, "text": text, "text_i18n": nl(dutch), **more}

    def section(i, text, dutch, name):
        return item(i, text, dutch, items=[
            item(i + "a", "P&ID", "P&ID", target=f"Demo {name}"),
            item(i + "b", "Trends and alarms", "Trends en alarmen", icon="trend", target=f"Demo {name} trends")])  # fmt: skip

    d.add("menu", "menu", x=0, y=0, w=W, h=144, title="Demo plant", title_i18n=nl("Demofabriek"), items=[
        item("m5", "Plant", "Fabriek", icon="process", items=[
            item("m0", "Overview", "Overzicht", icon="home", target="Demo overview"),
            section("m1", "Intake", "Ontvangst", "intake"),
            section("m2", "Pasteuriser", "Pasteur", "pasteuriser"),
            section("m3", "Storage", "Opslag", "storage")]),
        item("m6", "Alarms", "Alarmen", icon="alarm", sep=True, target="/alarms"),
        item("m7", "Trends", "Trends", icon="trend", target="/trend"),
        item("m8", "Engineering", "Engineering", icon="service", **{"for": "engineer"}, target="/eng")])  # fmt: skip
    return d


def label(text, dutch, **more):
    return {"label": text, "label_i18n": nl(dutch), **more}


def tab(title, dutch, *controls):
    return {"title": title, "title_i18n": nl(dutch), "controls": list(controls)}


COMMANDS = [
    {"text": "Start", "value": 65536, "allowedIn": [512], "confirm": True},
    {"text": "Hold", "value": 262144, "allowedIn": [1152]},
    {"text": "Restart", "value": 524288, "allowedIn": [4224]},
    {"text": "Stop", "value": 4194304, "allowedIn": [1152, 4224], "confirm": True},
    {"text": "Reset", "value": 131072, "allowedIn": [2048, 8192, 16384]},
]


def phase(i, text, dutch, prefix):
    return label(text, dutch, id=i, type="phase", stateAttr=f"{prefix}_State", commandAttr=f"{prefix}_C", states=[{k: m[k] for k in ("value", "text", "text_i18n")} for m in STATE_MAP], commands=COMMANDS)


def faceplates():
    alarms = tab("Alarms", "Alarmen", {"id": "a1", "type": "alarms"})
    tank = {"title": "{object}", "appliesTo": [], "tabs": True, "width": 520, "sections": [
        tab("Values", "Waarden",
            label("Level", "Niveau", id="c1", type="value", attr="Level", decimals=1, big=True),
            label("Volume", "Volume", id="c2", type="value", attr="Volume", decimals=0),
            label("Temperature", "Temperatuur", id="c3", type="value", attr="Temp", decimals=1)),
        tab("Phases", "Fasen", phase("c4", "Fill", "Vullen", "Fill"), phase("c5", "Empty", "Legen", "Empt")),
        tab("Graph", "Grafiek", {"id": "c6", "type": "trend", "inline": True, "attrs": ["Level", "Temp"], "span_s": 3600}),
        alarms]}  # fmt: skip
    line = {"title": "{object}", "appliesTo": ["Demo_Line"], "tabs": True, "width": 560, "sections": [
        tab("Production", "Productie", phase("c1", "Production", "Productie", "Prod"),
            label("Total", "Totaal", id="c2", type="value", attr="Total", decimals=1)),
        tab("Graph", "Grafiek", {"id": "c3", "type": "trend", "inline": True, "attrs": ["Total", "Diverted"], "span_s": 3600}),
        alarms]}  # fmt: skip
    controller = {"title": "{object}", "appliesTo": ["Demo_Controller"], "tabs": True, "width": 460, "sections": [
        tab("Control", "Regeling",
            label("Setpoint", "Setpunt", id="c1", type="setpoint", attr="SP", min=60, max=80, decimals=1),
            label("Process value", "Proceswaarde", id="c2", type="value", attr="PV", decimals=1, big=True),
            label("Output", "Uitsturing", id="c3", type="value", attr="CV", decimals=0)),
        tab("Graph", "Grafiek", {"id": "c4", "type": "trend", "inline": True, "attrs": ["SP", "PV", "CV"], "span_s": 3600})]}  # fmt: skip
    return [("Demo tank", tank), ("Demo line", line), ("Demo controller", controller)]


def documents():
    displays = [
        overview(), intake(), pasteuriser(), storage(),
        trends("Demo intake trends", "Trends intake", "Trends ontvangst", 5,
               ["TA100100.Level", "TA100200.Level", "TA100300.Level"], ["FT100020.PV", "TT100030.PV"]),
        trends("Demo pasteuriser trends", "Trends pasteuriser", "Trends pasteur", 6,
               ["TT150160.PV", "TIC150160.SP", "TT150150.PV", "TT150170.PV"], ["FT150130.PV", "CV150180.PV", "LT150110.PV", "PV150190.IsOpen"]),
        trends("Demo storage trends", "Trends storage", "Trends opslag", 7,
               ["TA200100.Level", "TA200200.Level", "TA200300.Level"], ["FT200020.PV", "TT200030.PV"]),
        menu(),
    ]  # fmt: skip
    layout = {"title": "Demo plant", "title_i18n": nl("Demofabriek"), "default": True, "width": W, "height": 1000,
              "areas": [{"id": "top", "size": 144, "display": "Demo menu"}]}  # fmt: skip
    return [
        *({"kind": "faceplate", "name": n, "doc": f} for n, f in faceplates()),
        *({"kind": "display", "name": d.name, "doc": d.doc} for d in displays),
        {"kind": "layout", "name": "Demo", "doc": layout},
    ]


if __name__ == "__main__":
    write("demo-displays.json", {"documents": documents(), "step_texts": STEP_TEXTS})
