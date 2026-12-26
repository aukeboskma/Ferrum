#!/usr/bin/env python3
"""Draws the diagrams of docs/help/<lang>/machines.md: every kind of machine, and how they connect.

  scripts/machines.py     writes docs/images/machines-{data,manage}.{en,nl}.svg

Change a text or a box here and run it again; do not edit the SVG files. A viewer in dark mode
gets the dark colours. Every text is a pair: English, Dutch.
"""

from html import escape
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "docs" / "images"
LANGS = ("en", "nl")
# The names of these roles, to change them in one place. The help pages have them too.
MANAGE, HMI, WITNESS = "manage", "hmi", "witness"

STYLE = """
svg { --bg:#f6f7f8; --box:#ffffff; --out:#e6e9ec; --line:#aab1b7; --text:#1d2329; --muted:#4d5761;
      --live:#2457c5; --hist:#1f7a3d; --conf:#7a3fc4; --work:#a15c07; }
@media (prefers-color-scheme: dark) {
  svg { --bg:#14171a; --box:#1d2227; --out:#2a3036; --line:#4a535c; --text:#e6e9ec; --muted:#a9b3bc;
        --live:#6c9cff; --hist:#4cc27a; --conf:#b388f0; --work:#f0a33a; }
}
text { font-family:system-ui, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif; font-size:14px; fill:var(--text); }
.name { font-size:16px; font-weight:600; }
.small { font-size:13px; fill:var(--muted); }
.head { font-size:13px; font-weight:600; fill:var(--muted); }
.box { fill:var(--box); stroke:var(--line); }
.outside { fill:var(--out); stroke:none; }
.optional { fill:var(--box); stroke:var(--work); stroke-width:1.5; stroke-dasharray:6 4; }
.opt { font-size:13px; fill:var(--work); }
.frame { fill:none; stroke:var(--line); stroke-dasharray:3 4; }
.halo { fill:none; stroke:var(--bg); stroke-width:8; }
.label { font-size:13px; paint-order:stroke; stroke:var(--bg); stroke-width:5px; stroke-linejoin:round; }
""" + "".join(
    f".{k} {{ fill:none; stroke:var(--{k}); stroke-width:2; }} .t-{k} {{ fill:var(--{k}); }}\n"
    for k in ("live", "hist", "conf", "work")
) + ".conf { stroke-dasharray:7 4; }\n"


class Drawing:
    def __init__(self, lang, width, height, title):
        self.n = LANGS.index(lang)
        self.size = (width, height)
        self.lines, self.boxes = [], []
        self.title = title[self.n]

    def t(self, text):
        return escape(text if isinstance(text, str) else text[self.n])

    def text(self, x, y, text, cls="", anchor="start"):
        self.boxes.append(f'<text x="{x}" y="{y}" class="{cls}" text-anchor="{anchor}">{self.t(text)}</text>')

    def box(self, x, y, w, h, name, *lines, outside=False, stack=False, optional=None, note=None):
        """A machine of Skipper, or with `outside` something that Skipper only talks to.

        `optional` says when it is needed; `note` stands next to the name."""
        cls = "outside" if outside else "optional" if optional else "box"
        if stack:
            self.boxes.append(f'<rect x="{x + 6}" y="{y - 6}" width="{w}" height="{h}" rx="8" class="{cls}"/>')
        self.boxes.append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" class="{cls}"/>')
        self.text(x + 14, y + 26, name, "name")
        for i, line in enumerate(lines):
            self.text(x + 14, y + 47 + i * 18, line, "small")
        if optional:
            self.text(x + 14, y + 47 + len(lines) * 18, optional, "opt")
        if note:
            self.text(x + w - 12, y + 26, note, "opt", "end")

    def frame(self, x, y, w, h, text, text_y=22):
        self.boxes.insert(0, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="12" class="frame"/>')
        self.text(x + 14, y + text_y, text, "head")

    def line(self, kind, points, start=False, end=True, halo=True):
        """Through these points; an arrow head at the end, and with `start` at both. `halo` cuts what it crosses."""
        d = "M" + " L".join(f"{x} {y}" for x, y in points)
        heads = (f' marker-end="url(#{kind})"' if end else "") + (f' marker-start="url(#{kind})"' if start else "")
        if halo:
            self.lines.append(f'<path d="{d}" class="halo"/>')
        self.lines.append(f'<path d="{d}" class="{kind}"{heads}/>')

    def label(self, x, y, text, kind, anchor="middle"):
        self.text(x, y, text, f"label t-{kind}", anchor)

    def legend(self, x, y, items):
        for kind, text, width in items:
            self.boxes.append(f'<path d="M{x} {y - 4} h28" class="{kind}"/>')
            self.text(x + 36, y, text, "small")
            x += width[self.n]

    def svg(self):
        w, h = self.size
        markers = "".join(
            f'<marker id="{k}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="5" markerHeight="5"'
            f' orient="auto-start-reverse"><path d="M0 0 L10 5 L0 10 z" fill="var(--{k})"/></marker>'
            for k in ("live", "hist", "conf", "work")
        )
        return "\n".join([
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" role="img">',
            f"<title>{escape(self.title)}</title>",
            f"<style>{STYLE}</style><defs>{markers}</defs>",
            f'<rect width="{w}" height="{h}" rx="12" fill="var(--bg)"/>',
            *self.lines, *self.boxes, "</svg>\n",
        ])  # fmt: skip


def data(lang):
    d = Drawing(lang, 1240, 880, ("How data flows between the machines", "Hoe data tussen de machines loopt"))
    a, b, c, e = 30, 350, 710, 1010  # columns
    wa, wb, wc, we = 210, 250, 220, 200
    for x, text in (
        (a, ("PLANT AND OTHER SYSTEMS", "FABRIEK EN ANDERE SYSTEMEN")),
        (b, ("READING AND WATCHING", "LEZEN EN BEWAKEN")),
        (c, ("WORKING WITH IT", "ERMEE WERKEN")),
        (e, ("WHO USES IT", "WIE HET GEBRUIKT")),
    ):
        d.text(x, 36, text, "head")

    d.box(a, 60, wa, 84, "Siemens PLC's" if lang == "nl" else "Siemens PLCs", "S7-300, S7-400,", "S7-1200, S7-1500", outside=True)
    d.box(a, 176, wa, 84, ("Devices", "Apparaten"), ("meters, drives, lighting,", "meters, aandrijvingen,"),
          ("switches, UPSes", "verlichting, switches, UPS"), outside=True)  # fmt: skip
    d.box(a, 292, wa, 84, ("Laboratory, ERP", "Laboratorium, ERP"), ("over REST or SQL", "via REST of SQL"), outside=True)
    d.box(a, 454, wa, 84, ("Sensors, cameras", "Sensoren, camera's"), ("send their values", "sturen hun waarden"), outside=True)

    d.box(b, 60, wb, 316, "plc-1a / plc-1b",
          ("one active, one standby", "één actief, één reserve"), "",
          ("• read and write the PLCs", "• PLC's lezen en schrijven"),
          ("• alarms and events", "• alarmen en gebeurtenissen"),
          ("• batches and calculations", "• batches en berekeningen"),
          ("• e-mail about alarms", "• mail bij alarmen"),
          ("• scripts, without script-1", "• scripts, zonder script-1"), "",
          ("More PLCs? Add pairs:", "Meer PLC's? Extra paren:"),
          "plc-2a / plc-2b, …", stack=True, note=("1b optional", "1b optioneel"))  # fmt: skip
    d.box(b, 454, 180, 84, "mqtt-1", ("MQTT broker", "MQTT-broker"), optional=("optional", "optioneel"))

    d.box(c, 60, wc, 84, "script-1a / script-1b", ("scripts on their own", "scripts apart"), optional=("optional, else on plc-1", "optioneel, anders op plc-1"), stack=True)
    d.box(c, 176, wc, 84, f"{HMI}-1, {HMI}-2, …", ("all screens of all pairs", "alle schermen, alle paren"), optional=("optional with one plc pair", "optioneel bij één paar plc"), stack=True)
    d.box(c, 292, wc, 84, "ide-1", ("engineering", "ontwikkelen"), optional=(f"optional, else on {HMI}-1", f"optioneel, anders op {HMI}-1"))

    d.box(e, 176, we, 84, "Operators", ("Windows client or browser,", "Windows-client of browser,"),
          ("1 to 4 monitors", "1 tot 4 monitoren"), outside=True)  # fmt: skip
    d.box(e, 292, we, 84, "Engineers", "browser", outside=True)
    d.box(e, 454, we, 84, ("Dashboards, MES", "Dashboards, MES"), ("listen over MQTT", "luisteren via MQTT"), outside=True)

    d.frame(b - 16, 600, c + wc - b + 32, 250, "DATABASES", 214)
    d.text(b - 2, 834, (f"plc, script, {HMI} and ide read conf-1", f"plc, script, {HMI} en ide lezen conf-1"), "small")
    d.box(b, 640, wb, 84, "conf-1a / conf-1b", ("configuration, users,", "configuratie, gebruikers,"), ("audit trail, monitoring", "audit trail, bewaking"), note=("1b optional", "1b optioneel"))
    d.box(c, 640, wc, 84, "hist-1a / hist-1b", ("values, alarms, batches", "waarden, alarmen, batches"), note=("1b optional", "1b optioneel"))
    d.box(c, 752, wc, 84, "dwh-1", ("hours, KPIs, shifts", "uren, KPI's, ploegen"), optional=("optional", "optioneel"))
    d.box(a, 640, wa, 84, f"{WITNESS}-1", ("third vote: who is active?", "derde stem: wie is actief?"), optional=("only with conf-1b", "alleen met conf-1b"))
    d.box(e, 640, we, 196, ("Reports", "Rapportage"), "Power BI, Excel,", "SQL Server, DBeaver", "", ("with an account that", "met een account dat"),
          ("can only read", "alleen kan lezen"), outside=True)  # fmt: skip

    # Live values and commands
    for y in (102, 218):
        d.line("live", [(a + wa, y), (b, y)], start=True)
    d.line("live", [(a + wa, 334), (b, 334)], start=True)
    d.label(295, 93, ("read, write", "lezen, schrijven"), "live")
    d.line("live", [(a + wa, 496), (b, 496)])
    d.line("live", [(b + 90, 454), (b + 90, 376)], start=True)
    d.label(b + 80, 421, ("receive, publish", "ontvangen, versturen"), "live", "end")
    for y in (102, 218, 334):
        d.line("live", [(b + wb + (6 if y < 370 else 0), y), (c, y)], start=True)
    d.label(658, 93, ("values", "waarden"), "live")
    d.label(658, 209, ("values", "waarden"), "live")
    d.label(658, 236, ("commands", "opdrachten"), "live")
    d.line("live", [(c + wc + 6, 218), (e, 218)], start=True)
    d.line("live", [(c + wc, 334), (e, 334)], start=True)
    d.line("live", [(b + 180, 496), (e, 496)])

    # Configuration
    d.line("conf", [(c + 60, 376), (c + 60, 576), (b + 130, 576), (b + 130, 640)])
    d.label(c + 70, 442, ("save, deploy", "opslaan, deployen"), "conf", "start")
    d.line("conf", [(b + 215, 640), (b + 215, 376)])
    d.label(b + 225, 560, ("what to do", "wat te doen"), "conf", "start")
    d.line("conf", [(a + wa, 682), (b, 682)], start=True)

    # History
    d.line("hist", [(b + wb, 360), (660, 360), (660, 682), (c, 682)])
    d.label(668, 540, ("store", "opslaan"), "hist", "start")
    d.line("hist", [(c + wc, 660), (970, 660), (970, 240), (c + wc + 6, 240)])
    d.line("hist", [(970, 356), (c + wc, 356)])
    d.label(978, 570, ("trends, reports", "trends, rapporten"), "hist", "start")
    d.line("hist", [(c + 110, 724), (c + 110, 752)])
    d.line("hist", [(c + wc, 700), (e, 700)])
    d.line("hist", [(c + wc, 794), (e, 794)])

    d.legend(b, 868, [
        ("live", ("live values and commands", "actuele waarden en opdrachten"), (225, 260)),
        ("hist", ("stored values", "bewaarde waarden"), (150, 175)),
        ("conf", ("configuration", "configuratie"), (150, 150)),
    ])  # fmt: skip
    d.boxes.append('<rect x="30" y="760" width="16" height="16" rx="4" class="box"/>'
                   '<rect x="30" y="786" width="16" height="16" rx="4" class="optional"/>'
                   '<rect x="30" y="812" width="16" height="16" rx="4" class="outside"/>')  # fmt: skip
    d.text(54, 773, ("needed", "nodig"), "small")
    d.text(54, 799, ("optional", "optioneel"), "small")
    d.text(54, 825, ("not part of Skipper", "hoort niet bij Skipper"), "small")
    return d.svg()


def manage(lang):
    d = Drawing(lang, 1240, 760, ("How the machines are managed", "Hoe de machines beheerd worden"))
    d.box(30, 40, 200, 84, "Internet", ("Ubuntu, GitHub", "Ubuntu, GitHub"), outside=True)
    d.box(300, 40, 210, 104, "update-1", ("updates for every VM, when", "updates voor alle VM's, als"),
          ("they have no internet", "die geen internet hebben"), optional=("optional", "optioneel"))  # fmt: skip
    d.box(610, 40, 270, 104, f"{MANAGE}-1", ("installs, updates, switches over,", "installeren, bijwerken,"),
          ("makes backups of the", "omschakelen, back-up van de"), ("configuration", "configuratie"))  # fmt: skip
    d.box(1010, 40, 200, 104, ("Administrator", "Beheerder"), ("management page in", "beheerpagina in de"), ("the browser, or", "browser, of"),
          "skipper-fleet", outside=True)  # fmt: skip
    d.line("work", [(230, 82), (300, 82)])
    d.line("work", [(510, 82), (610, 82)])
    d.label(560, 73, "updates", "work")
    d.line("work", [(1010, 82), (880, 82)])

    d.frame(30, 206, 1180, 352, ("PROXMOX: ONE OR MORE SERVERS, EVERY MACHINE IS A VM", "PROXMOX: ÉÉN OF MEER SERVERS, ELKE MACHINE IS EEN VM"))
    bus = 262
    d.line("work", [(745, 144), (745, bus)], end=False, halo=False)
    d.label(757, 180, ("makes the VMs, sets them up, updates the standby first", "maakt de VM's, richt ze in, werkt eerst de reserve bij"), "work", "start")
    groups = (
        (("Databases", "Databases"), (
            ("conf-1", ("configuration", "configuratie")), ("hist-1", ("history", "historie")),
            ("dwh-1", ("data warehouse", "datawarehouse"), True), (f"{WITNESS}-1", ("only with conf-1b", "alleen met conf-1b"), True))),
        (("Pairs: active and standby", "Paren: actief en reserve"), (
            ("plc-1a", ("reads PLCs", "leest PLC's")), ("plc-1b", ("standby", "reserve"), True),
            ("script-1a / 1b", "scripts", True))),
        (("Screens", "Schermen"), (
            (f"{HMI}-1, …", ("operating", "bedienen"), True), ("ide-1", ("engineering", "ontwikkelen"), True))),
        (("Others", "Overig"), (
            ("mqtt-1", ("MQTT broker", "MQTT-broker"), True), ("plc-sim", ("simulated PLCs", "nagebootste PLC's"), True))),
    )  # fmt: skip
    w, xs = 268, (50, 342, 634, 926)
    d.line("work", [(xs[0] + w / 2, bus), (xs[-1] + w / 2, bus)], end=False, halo=False)
    for x, (name, vms) in zip(xs, groups):
        d.line("work", [(x + w / 2, bus), (x + w / 2, 292)], halo=False)
        h = 48 + 48 * len(vms)
        d.boxes.append(f'<rect x="{x}" y="292" width="{w}" height="{h}" rx="8" class="box"/>')
        d.text(x + 14, 318, name, "name")
        for i, (vm, does, *optional) in enumerate(vms):
            y = 332 + 48 * i
            d.boxes.append(f'<rect x="{x + 10}" y="{y}" width="{w - 20}" height="38" rx="6" class="{'optional' if optional else 'outside'}"/>')
            d.text(x + 22, y + 24, vm)
            d.text(x + w - 22, y + 24, does, "small", "end")

    d.boxes.append('<rect x="342" y="505" width="16" height="16" rx="4" class="outside"/>'
                   '<rect x="342" y="531" width="16" height="16" rx="4" class="optional"/>')  # fmt: skip
    d.text(366, 518, ("needed: the smallest real setup", "nodig: de kleinste echte opstelling"), "small")
    d.text(366, 544, ("optional: add it when you want that function", "optioneel: voeg toe als je die functie wilt"), "small")
    d.box(342, 620, 268, 104, ("System and Logs", "Systeem en Logs"), ("load, faults and logs of every VM,", "belasting, fouten en logs van"),
          (f"on the screens of {HMI}-1;", f"elke VM, op {HMI}-1;"), ("also by e-mail", "ook per mail"), outside=True)  # fmt: skip
    d.line("live", [(184, 532), (184, 672), (342, 672)])
    d.label(196, 607, ("every VM reports to conf-1", "elke VM meldt zich bij conf-1"), "live", "start")
    d.box(634, 620, 268, 104, ("Operator PCs", "Bedien-pc's"), ("the Windows client gets its", "de Windows-client haalt zijn"),
          ("layout and updates from", "indeling en updates bij"), f"{HMI}-1", outside=True)  # fmt: skip
    d.line("work", [(768, 436), (768, 620)])
    d.box(926, 620, 268, 104, ("PLC programs", "PLC-programma's"), ("stay in STEP 7 or TIA Portal;", "blijven in STEP 7 of TIA Portal;"),
          ("Skipper does not change them", "Skipper verandert ze niet"), outside=True)  # fmt: skip
    return d.svg()


if __name__ == "__main__":
    for lang in LANGS:
        for name, draw in (("data", data), ("manage", manage)):
            (OUT / f"machines-{name}.{lang}.svg").write_text(draw(lang), encoding="utf-8")
