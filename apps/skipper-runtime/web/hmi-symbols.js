// Skipper symbol library: ready-made symbols for process displays, loaded after hmi-render.js.
//
// Looks follow ISA-101 (grey when normal, colour only for a fault) with ISA-5.1 style
// outlines. Every symbol is an ordinary symbol document (see docs/procesbeelden.md), made
// only of rect/ellipse/line/text, so an engineer can open one in the editor, change it and
// save it under the same name to replace it. The keys are stored in displays: never rename.
//
// Attribute names are the ones the built-in faceplates use (IsOpen, IsDicht, Open, Draait,
// Storing, Niveau, PV, Signaal); other names go through `attrMap` on the element.
'use strict';
(() => {
  const H = window.SkipperHMI, C = H.C;
  const CATEGORIES = ['pm', 'valve', 'pump', 'tank', 'agitator', 'heat', 'separation', 'instrument', 'piping', 'machine', 'general', 'transfer'];

  // ---- shapes ----
  const line = (points, o) => Object.assign({ type: 'line', points, stroke: C.line, sw: 1.5 }, o);
  const poly = (points, o) => line(points, Object.assign({ closed: true, fill: C.fill }, o));
  const rect = (x, y, w, h, o) => Object.assign({ type: 'rect', x, y, w, h, fill: C.fill, stroke: C.line, sw: 1.5 }, o);
  const oval = (x, y, w, h, o) => Object.assign({ type: 'ellipse', x, y, w, h, fill: C.fill, stroke: C.line, sw: 1.5 }, o);
  const text = (x, y, t, size, o) => Object.assign({ type: 'text', x, y, text: t, size, color: C.line, anchor: 'middle', bold: true }, o);
  const ST = { fill: 'state' }, INV = { stroke: 'state-inv' }, THICK = { sw: 2 };
  // Points on an ellipse arc; degrees, 0 = right, 90 = down.
  const arc = (cx, cy, rx, ry, from, to, n = 12) => Array.from({ length: n + 1 }, (_, i) => {
    const a = (from + (to - from) * i / n) * Math.PI / 180;
    return [Math.round((cx + rx * Math.cos(a)) * 10) / 10, Math.round((cy + ry * Math.sin(a)) * 10) / 10];
  });
  const wave = (x, y, w, amp, n) => Array.from({ length: n * 8 + 1 }, (_, i) => [Math.round(x + w * i / (n * 8)), Math.round((y - amp * Math.sin(i * Math.PI / 4)) * 10) / 10]);
  const bow = (y, h = 26) => [poly([[0, y], [20, y + h / 2], [0, y + h]], ST), poly([[40, y], [20, y + h / 2], [40, y + h]], ST)];

  // ---- states (first match wins, the last is the resting state) ----
  const is = (attr, value = true) => ({ attr, op: '==', value });
  const FAULT = { name: 'storing', when: [is('Storing')], fill: C.alarm1, blink: true };
  const VALVE = [
    { name: 'storing', when: [is('Storing')], fill: C.alarm2, blink: true },
    { name: 'beide eindstanden', when: [is('IsOpen'), is('IsDicht')], fill: C.alarm2, blink: true },
    { name: 'open', when: [is('IsOpen')], fill: C.on },
    { name: 'loopt', when: [is('Open'), { attr: 'IsOpen', op: '!=', value: true }], fill: C.fill, blink: true },
    { name: 'dicht', when: [], fill: C.off },
  ];
  const MOTOR = [FAULT, { name: 'draait', when: [is('Draait')], fill: C.on }, { name: 'stil', when: [], fill: C.off }];
  const SWITCH = [{ name: 'storing', when: [is('Storing')], fill: C.alarm2 }, { name: 'aan', when: [is('Signaal')], fill: C.on }, { name: 'uit', when: [], fill: C.off }];
  const SENSOR = [{ name: 'storing', when: [is('Storing')], fill: C.alarm2 }, { name: 'normaal', when: [], fill: C.off }];
  const STATIC = [{ name: 'normaal', when: [], fill: C.fill }];

  const lib = {};
  function add(category, key, en, nl, w, h, shapes, o = {}) {
    lib[key] = Object.assign({
      title: en, title_i18n: { nl }, category, w, h, builtin: true,
      shapes: shapes.flat().map((s, i) => Object.assign({ id: 's' + (i + 1) }, s)), states: STATIC,
    }, JSON.parse(JSON.stringify(o)));
  }
  const V = { faceplate: 'Klep', states: VALVE }, M = { faceplate: 'Motor', states: MOTOR };
  const PV = { faceplate: 'Meting', states: SENSOR }, SW = { states: SWITCH };
  const level = inset => ({ faceplate: 'Tank', level: { attr: 'Niveau', min: 0, max: 100, inset, fill: '#9aa3ad', shape: 's1' } });

  // ---- valves; pipe axis is the centre of the body ----
  const stem = (y, top) => line([[20, y], [20, top]]);
  const hand = (y, top = 4) => [stem(y, top), line([[11, top], [29, top]], THICK)];
  const dome = top => poly(arc(20, top + 9, 10, 9, 180, 360), {});
  const flap = y => [
    rect(6, y, 28, 26, ST), line([[6, y - 2], [6, y + 28]], THICK), line([[34, y - 2], [34, y + 28]], THICK),
    line([[10, y + 23], [30, y + 3]], Object.assign({}, INV, THICK)), oval(17.5, y + 10.5, 5, 5, { fill: 'state-inv', stroke: 'state-inv' }),
  ];
  add('valve', 'Klep pneumatisch', 'Valve, pneumatic', 'Klep, pneumatisch', 40, 44, [bow(18), stem(31, 9), dome(0)], V);
  add('valve', 'Klep motor', 'Valve, motorised', 'Klep, motorbediend', 40, 48, [bow(22), stem(35, 16), oval(11, 0, 18, 18), text(20, 13, 'M', 11)], V);
  add('valve', 'Magneetventiel', 'Solenoid valve', 'Magneetventiel', 40, 44, [bow(18), stem(31, 14), rect(12, 0, 16, 14), text(20, 11, 'S', 11)], V);
  add('valve', 'Handklep', 'Hand valve', 'Handklep', 40, 40, [bow(14), hand(27)], V);
  add('valve', 'Vlinderklep', 'Butterfly valve', 'Vlinderklep', 40, 46, [flap(18), stem(18, 9), dome(0)], V);
  add('valve', 'Vlinderklep hand', 'Butterfly valve, manual', 'Vlinderklep, handbediend', 40, 42, [flap(14), hand(14)], V);
  add('valve', 'Kogelkraan', 'Ball valve', 'Kogelkraan', 40, 40, [bow(14), hand(20), oval(13, 20, 14, 14, ST)], V);
  add('valve', 'Naaldventiel', 'Needle valve', 'Naaldventiel', 40, 40, [bow(14), hand(14), poly([[16, 14], [24, 14], [20, 27]], { fill: C.line })], V);
  add('valve', 'Enkelzittingsklep', 'Single-seat valve (angle)', 'Enkelzittingsklep (haaks)', 40, 58,
    [poly([[7, 58], [20, 32], [33, 58]], ST), poly([[40, 19], [20, 32], [40, 45]], ST), stem(32, 9), dome(0)], V);
  add('valve', 'Driewegklep', 'Three-way / change-over valve', 'Driewegklep / omstelklep', 40, 58,
    [bow(19), poly([[7, 58], [20, 32], [33, 58]], ST), stem(32, 9), dome(0)], V);
  add('valve', 'Mixproofklep', 'Double-seat valve (mixproof)', 'Dubbelzittingsklep (mixproof)', 40, 72,
    [poly([[0, 18], [20, 28], [0, 38]], ST), poly([[40, 18], [20, 28], [40, 38]], ST), poly([[0, 48], [20, 58], [0, 68]], ST), poly([[40, 48], [20, 58], [40, 68]], ST),
      line([[20, 58], [20, 9]]), line([[12, 41], [28, 41]], THICK), line([[12, 45], [28, 45]], THICK), dome(0)], V);
  add('valve', 'Bodemklep', 'Tank bottom valve', 'Bodemklep', 40, 52,
    [line([[0, 1], [40, 1]], { sw: 2.5 }), poly([[8, 2], [32, 2], [20, 20]], ST), poly([[40, 8], [20, 20], [40, 32]], ST), stem(20, 43), poly(arc(20, 43, 10, 9, 0, 180))], V);
  add('valve', 'Membraanklep', 'Diaphragm valve', 'Membraanklep', 40, 44, [bow(18), stem(24, 9), line(arc(20, 31, 9, 8, 180, 360)), dome(0)], V);
  add('valve', 'Drukregelaar', 'Pressure reducing valve', 'Drukregelaar / reduceerventiel', 48, 46,
    [bow(20), stem(33, 10), poly(arc(20, 10, 11, 10, 180, 360)), line([[31, 7], [46, 7], [46, 33], [40, 33]], { sw: 1, dash: '3 2' })], { faceplate: 'Meting' });
  add('valve', 'Veiligheidsklep', 'Safety valve', 'Veiligheidsklep', 40, 58,
    [poly([[7, 58], [20, 32], [33, 58]], ST), poly([[40, 19], [20, 32], [40, 45]], ST), line([[20, 32], [20, 25], [13, 22], [27, 17], [13, 12], [27, 7], [20, 4], [20, 0]])],
    { states: [{ name: 'aangesproken', when: [is('Signaal')], fill: C.alarm1, blink: true }, { name: 'normaal', when: [], fill: C.off }] });
  add('valve', 'Terugslagklep', 'Check valve', 'Terugslagklep', 40, 26, [poly([[4, 2], [34, 13], [4, 24]]), line([[36, 0], [36, 26]], { sw: 2.5 })]);
  add('valve', 'Monsterkraan', 'Sampling valve', 'Monsterkraan', 30, 44,
    [line([[0, 1], [30, 1]], THICK), line([[15, 1], [15, 8]]), poly([[5, 8], [25, 8], [15, 18]], ST), poly([[5, 28], [25, 28], [15, 18]], ST), line([[15, 28], [15, 33]]), line([[9, 33], [11, 44], [19, 44], [21, 33]])], V);

  // ---- pumps, compressors, fans ----
  const pump = [oval(2, 8, 36, 36, ST)];
  add('pump', 'Centrifugaalpomp', 'Centrifugal pump', 'Centrifugaalpomp', 48, 50,
    [line([[8, 42], [2, 50], [38, 50], [32, 42]]), poly([[20, 8], [48, 8], [48, 17], [36, 17]], ST), pump, oval(14, 20, 12, 12, { fill: 'none', stroke: 'state-inv' })], M);
  add('pump', 'Verdringerpomp', 'Positive displacement pump (lobe)', 'Verdringerpomp (lobben)', 48, 40,
    [rect(0, 4, 48, 32, { rx: 16, fill: 'state' }), oval(8, 11, 18, 18, { fill: 'none', stroke: 'state-inv' }), oval(22, 11, 18, 18, { fill: 'none', stroke: 'state-inv' })], M);
  add('pump', 'Membraanpomp', 'Diaphragm pump', 'Membraanpomp', 40, 40,
    [oval(0, 0, 40, 40, ST), line([[20, 1], [39, 20], [20, 39]], INV), line(arc(4, 20, 12, 16, -60, 60), INV)], M);
  add('pump', 'Doseerpomp', 'Dosing pump', 'Doseerpomp', 40, 52,
    [oval(0, 12, 40, 40, ST), line([[20, 13], [39, 32], [20, 51]], INV), line([[4, 50], [36, 6]]), poly([[36, 6], [28, 11], [34, 15]], { fill: C.line })], M);
  add('pump', 'Schroefpomp', 'Screw / mono pump', 'Schroefpomp / monopomp', 80, 26,
    [rect(20, 3, 60, 20, ST), rect(0, 0, 20, 26, ST), text(10, 17, 'M', 11, { color: 'state-inv' }), line(wave(24, 13, 52, 6, 3), INV)], M);
  add('pump', 'Vacuumpomp', 'Vacuum pump', 'Vacuümpomp', 40, 40, [oval(0, 0, 40, 40, ST), line([[20, 1], [39, 20], [20, 39]], INV), text(13, 25, 'V', 14, { color: 'state-inv' })], M);
  add('pump', 'Compressor', 'Compressor', 'Compressor', 40, 40, [oval(0, 0, 40, 40, ST), line([[9, 4], [38, 14]], INV), line([[9, 36], [38, 26]], INV)], M);
  add('pump', 'Ventilator', 'Fan / blower', 'Ventilator', 40, 40,
    [oval(0, 0, 40, 40, ST), oval(5, 14, 15, 12, { fill: 'none', stroke: 'state-inv' }), oval(20, 14, 15, 12, { fill: 'none', stroke: 'state-inv' }), oval(18, 18, 4, 4, { fill: 'state-inv', stroke: 'state-inv' })], M);

  // ---- tanks and vessels; the first shape is the outline the level is clipped to ----
  const dished = (w, h, d) => poly([...arc(w / 2, d, w / 2, d, 180, 360), ...arc(w / 2, h - d, w / 2, d, 0, 180)], THICK);
  const cone = (w, h, d, c) => poly([...arc(w / 2, d, w / 2, d, 180, 360), [w, h - c], [w / 2 + 5, h], [w / 2 - 5, h], [0, h - c]], THICK);
  const legs = (w, y, h) => [line([[w * 0.14, y], [w * 0.14, h]], THICK), line([[w * 0.86, y], [w * 0.86, h]], THICK)];
  add('tank', 'Tank bolle bodem', 'Tank, dished ends', 'Tank, bolle bodem en dak', 100, 180, [dished(100, 166, 16), legs(100, 158, 180)], level(0));
  add('tank', 'Tank kegelbodem', 'Tank, conical bottom', 'Tank, kegelbodem', 100, 190, [cone(100, 176, 14, 36), legs(100, 150, 190)], level(0));
  add('tank', 'Tank schuine bodem', 'Tank, sloping bottom', 'Tank, schuine bodem', 100, 160, [poly([[0, 12], [50, 0], [100, 12], [100, 160], [0, 138]], THICK)], level(0));
  add('tank', 'Silotank', 'Silo tank (outdoor)', 'Silotank (buitenopstelling)', 90, 260, [dished(90, 244, 12), rect(14, 236, 62, 24, THICK), rect(33, 208, 24, 20, { rx: 4, fill: 'none' })], level(0));
  add('tank', 'Tank met mantel', 'Tank with jacket', 'Tank met mantel', 116, 180,
    [poly([...arc(58, 16, 50, 16, 180, 360), ...arc(58, 150, 50, 16, 0, 180)], THICK), line([[8, 44], [1, 48], [1, 150], ...arc(58, 150, 57, 23, 180, 0), [115, 48], [108, 44]]), line([[18, 165], [18, 180]], THICK), line([[98, 165], [98, 180]], THICK)], level(0));
  add('tank', 'Procestank', 'Process tank with agitator', 'Procestank met roerwerk', 100, 200,
    [poly([...arc(50, 36, 50, 14, 180, 360), ...arc(50, 172, 50, 14, 0, 180)], THICK), rect(40, 0, 20, 16), text(50, 12, 'M', 11), line([[50, 16], [50, 160]], THICK), line([[24, 160], [76, 160]], { sw: 3.5 }), line([[32, 112], [68, 112]], { sw: 3 }), legs(100, 180, 200)], level(0));
  add('tank', 'Tank liggend', 'Tank, horizontal', 'Tank, liggend', 180, 84,
    [poly([...arc(166, 36, 14, 36, -90, 90), ...arc(14, 36, 14, 36, 90, 270)], THICK), poly([[34, 72], [54, 72], [58, 84], [30, 84]]), poly([[126, 72], [146, 72], [150, 84], [122, 84]])], level(0));
  add('tank', 'Open bak', 'Open tank / balance tank', 'Open bak / voorloopbak', 80, 70, [poly([[0, 0], [0, 60], [40, 70], [80, 60], [80, 0]], THICK), line([[0, 0], [80, 0]], { stroke: C.fill, sw: 3 })], level(0));
  add('tank', 'Trechter', 'Hopper', 'Trechter', 80, 80, [poly([[0, 0], [80, 0], [80, 24], [48, 80], [32, 80], [0, 24]], THICK)], level(0));
  add('tank', 'Zuurseltank', 'Starter culture tank', 'Zuurseltank', 100, 170,
    [cone(100, 150, 12, 26), line([[-4, 40], [-4, 118], [40, 156]]), line([[104, 40], [104, 118], [60, 156]]), text(50, 62, 'ZS', 18), legs(100, 134, 170)], level(0));
  add('tank', 'Wrongelbereider', 'Cheese vat (curd maker)', 'Wrongelbereider', 180, 110,
    [poly([...arc(145, 50, 35, 40, -90, 90), ...arc(35, 50, 35, 40, 90, 270)], THICK), line([[10, 50], [170, 50]], { dash: '6 3' }), ...[40, 75, 105, 140].map(x => line([[x, 24], [x, 76]], THICK)), rect(80, 0, 20, 12), legs(180, 80, 110)],
    { faceplate: 'Tank', level: { attr: 'Niveau', min: 0, max: 100, inset: 0, fill: '#9aa3ad', shape: 's1' } });
  add('tank', 'Expansievat', 'Expansion vessel', 'Expansievat', 50, 60, [oval(0, 0, 50, 50, THICK), line([[1, 25], ...wave(1, 25, 48, 5, 1), [49, 25]]), line([[25, 50], [25, 60]], THICK)]);
  add('tank', 'IBC', 'IBC / container', 'IBC / container', 60, 64, [rect(0, 0, 60, 54, { rx: 3 }), line([[20, 0], [20, 54]], { sw: 0.8 }), line([[40, 0], [40, 54]], { sw: 0.8 }), line([[0, 18], [60, 18]], { sw: 0.8 }), line([[0, 36], [60, 36]], { sw: 0.8 }), rect(0, 56, 60, 8, { fill: C.line })], level(0));
  add('tank', 'Tankwagen', 'Road tanker', 'Tankwagen', 160, 66,
    [rect(0, 4, 112, 42, { rx: 18, sw: 2 }), poly([[118, 16], [142, 16], [156, 34], [156, 50], [118, 50]], THICK), line([[4, 50], [156, 50]], { sw: 3 }), ...[14, 34, 128].map(x => oval(x, 48, 18, 18, { fill: C.line })), poly([[124, 21], [140, 21], [149, 34], [124, 34]], { fill: '#ffffff', sw: 1 })], SW);

  // ---- agitators and mixers ----
  const drive = [rect(12, 0, 16, 14, ST), line([[20, 14], [20, 56]], THICK)];
  add('agitator', 'Propellerroerwerk', 'Agitator, propeller', 'Propellerroerwerk', 40, 62, [drive, oval(2, 51, 18, 9, ST), oval(20, 51, 18, 9, ST)], M);
  add('agitator', 'Ankerroerwerk', 'Agitator, anchor', 'Ankerroerwerk', 60, 90, [rect(22, 0, 16, 14, ST), line([[30, 14], [30, 88]], THICK), line([[4, 40], [4, 74], [14, 88], [46, 88], [56, 74], [56, 40]], { sw: 3 })], M);
  add('agitator', 'Zijroerwerk', 'Agitator, side entry', 'Zijroerwerk', 62, 30, [rect(0, 7, 16, 16, ST), line([[16, 15], [52, 15]], THICK), oval(48, 0, 8, 15, ST), oval(48, 15, 8, 15, ST)], M);
  add('agitator', 'Statische mixer', 'Static mixer', 'Statische mixer', 80, 24, [rect(0, 0, 80, 24), line([[4, 20], [22, 4], [40, 20], [58, 4], [76, 20]]), line([[4, 4], [22, 20], [40, 4], [58, 20], [76, 4]])]);
  add('agitator', 'Poedermenger', 'Powder mixer (inline)', 'Poedermenger (inline)', 60, 70, [poly([[12, 0], [48, 0], [35, 28], [25, 28]]), oval(10, 28, 40, 40, ST), line([[18, 36], [42, 60]], INV), line([[42, 36], [18, 60]], INV)], M);

  // ---- heating and cooling ----
  add('heat', 'Platenwarmtewisselaar', 'Plate heat exchanger', 'Platenwarmtewisselaar', 70, 70,
    [rect(0, 0, 8, 70, { fill: '#b8bec4' }), rect(62, 0, 8, 70, { fill: '#b8bec4' }), rect(8, 6, 54, 58), ...[17, 26, 35, 44, 53].map(x => line([[x, 6], [x, 64]], { sw: 1 }))]);
  add('heat', 'Pasteur', 'Pasteuriser (3 sections)', 'Pasteur (3 secties)', 150, 80,
    [rect(0, 0, 8, 80, { fill: '#b8bec4' }), rect(142, 0, 8, 80, { fill: '#b8bec4' }), ...[8, 53, 98].flatMap(x => [rect(x, 6, 40, 68), ...[8, 16, 24, 32].map(d => line([[x + d, 6], [x + d, 74]], { sw: 0.8 }))]), rect(48, 2, 5, 76, { fill: C.line }), rect(93, 2, 5, 76, { fill: C.line })]);
  add('heat', 'Buizenwarmtewisselaar', 'Tubular heat exchanger', 'Buizenwarmtewisselaar', 110, 36,
    [rect(0, 0, 110, 36, { rx: 12 }), line([[14, 0], [14, 36]]), line([[96, 0], [96, 36]]), ...[10, 18, 26].map(y => line([[14, y], [96, y]], { sw: 1 }))]);
  add('heat', 'Elektrische verwarmer', 'Electric heater', 'Elektrische verwarmer', 70, 34, [rect(0, 0, 70, 34, ST), line([[8, 17], [16, 17], [20, 7], [28, 27], [36, 7], [44, 27], [50, 17], [62, 17]], INV)],
    { faceplate: 'Motor', states: [FAULT, { name: 'aan', when: [is('Draait')], fill: C.on }, { name: 'uit', when: [], fill: C.off }] });
  add('heat', 'Stoominjectie', 'Steam injector', 'Stoominjectie', 60, 40, [poly([[0, 16], [22, 22], [38, 22], [60, 16], [60, 40], [38, 34], [22, 34], [0, 40]]), line([[30, 0], [30, 22]], THICK), poly([[25, 14], [35, 14], [30, 24]], { fill: C.line })]);
  add('heat', 'Houderbuis', 'Holding tube', 'Houderbuis', 110, 50, [line([[0, 6], [96, 6], ...arc(96, 13, 8, 7, -90, 90, 6), [14, 20], ...arc(14, 27, 8, 7, 270, 90, 6), [96, 34], ...arc(96, 41, 8, 7, -90, 90, 6), [0, 48]], { sw: 5, stroke: '#8a929a' })]);
  add('heat', 'Koelmachine', 'Chiller', 'Koelmachine', 60, 50, [rect(0, 0, 60, 50, { rx: 3, fill: 'state' }), ...[0, 60, 120].map(a => { const c = Math.cos(a * Math.PI / 180) * 16, s = Math.sin(a * Math.PI / 180) * 16; return line([[30 - c, 25 - s], [30 + c, 25 + s]], Object.assign({}, INV, THICK)); })], M);
  add('heat', 'Koeltoren', 'Cooling tower', 'Koeltoren', 80, 90, [poly([[14, 0], [66, 0], [58, 34], [72, 90], [8, 90], [22, 34]], THICK), oval(22, 8, 18, 8, ST), oval(40, 8, 18, 8, ST), line(wave(14, 76, 52, 3, 3))], M);
  add('heat', 'Stoomketel', 'Steam boiler', 'Stoomketel', 120, 70, [rect(0, 10, 104, 50, { rx: 20, fill: 'state' }), rect(80, 0, 12, 12), rect(104, 24, 16, 20, { fill: '#b8bec4' }), line(wave(18, 36, 66, 5, 3), INV), rect(16, 60, 12, 10), rect(76, 60, 12, 10)], M);

  // ---- separation and dairy equipment ----
  const bowl = [poly([[8, 34], [28, 12], [52, 12], [72, 34], [66, 56], [14, 56]], Object.assign({}, ST, THICK)), line([[40, 0], [40, 12]], THICK), rect(28, 56, 24, 18), line([[14, 76], [66, 76]], { sw: 3 })];
  add('separation', 'Separator', 'Separator (centrifuge)', 'Separator (centrifuge)', 80, 78, [bowl, ...[0, 6, 12].map(d => line([[24, 44 - d], [40, 30 - d], [56, 44 - d]], INV))], M);
  add('separation', 'Bactofuge', 'Bacteria-removing centrifuge', 'Bactofuge', 80, 78, [bowl, text(40, 43, 'B', 22, { color: 'state-inv' })], M);
  add('separation', 'Homogenisator', 'Homogeniser', 'Homogenisator', 90, 60, [rect(0, 14, 56, 46, { rx: 3, fill: 'state' }), rect(56, 24, 34, 26, ST), ...[64, 73, 82].map(x => line([[x, 24], [x, 50]], INV)), rect(66, 8, 14, 16), text(28, 43, 'H', 18, { color: 'state-inv' })], M);
  add('separation', 'Membraansectie', 'Membrane section (RO/NF/UF/MF)', 'Membraansectie (RO/NF/UF/MF)', 120, 56, [0, 20, 40].flatMap(y => [rect(0, y, 120, 16, { rx: 7 }), line([[8, y + 15], [112, y + 1]], { sw: 1, dash: '5 3' })]));
  add('separation', 'Membraanmodule', 'Membrane module', 'Membraanmodule', 90, 30, [rect(0, 0, 90, 30, THICK), line([[0, 30], [90, 0]], { dash: '6 3' })]);
  add('separation', 'Ontluchter', 'Deaerator', 'Ontluchter', 60, 110, [poly([...arc(30, 14, 30, 12, 180, 360), [60, 70], [36, 110], [24, 110], [0, 70]], THICK), line([[0, 40], [14, 40]], THICK), ...[[26, 56, 5], [36, 46, 6], [28, 32, 7], [38, 22, 5]].map(([x, y, d]) => oval(x, y, d, d, { fill: '#ffffff', sw: 1 }))], level(0));
  add('separation', 'Verdamper', 'Falling-film evaporator', 'Valfilmverdamper', 70, 180, [poly([...arc(35, 14, 26, 14, 180, 360), [61, 140], [42, 180], [28, 180], [9, 140]], THICK), line([[9, 28], [61, 28]]), line([[9, 130], [61, 130]]), ...[19, 27, 35, 43, 51].map(x => line([[x, 28], [x, 130]], { sw: 1 }))]);
  add('separation', 'Sproeidroger', 'Spray dryer', 'Sproeidroger', 110, 180, [poly([[0, 14], [110, 14], [110, 90], [62, 180], [48, 180], [0, 90]], THICK), rect(47, 0, 16, 22, ST), ...[-34, -17, 0, 17, 34].map(d => line([[55, 24], [55 + d, 66]], { sw: 1, dash: '3 3' }))], M);
  add('separation', 'Cycloon', 'Cyclone', 'Cycloon', 60, 110, [poly([[6, 14], [54, 14], [54, 50], [34, 110], [26, 110], [6, 50]], THICK), line([[30, 0], [30, 36]], THICK), line([[0, 22], [14, 22]], { sw: 4 }), line(arc(30, 50, 16, 6, 0, 300))]);
  add('separation', 'Zeef', 'Strainer', 'Zeef / vuilvanger', 40, 40, [line([[0, 10], [40, 10]], { sw: 3 }), poly([[12, 10], [28, 10], [36, 34], [24, 40]]), line([[20, 12], [30, 36]], { sw: 1, dash: '3 2' })]);
  add('separation', 'Kaarsenfilter', 'Filter housing', 'Filterhuis (kaarsen)', 40, 70, [poly([...arc(20, 10, 20, 10, 180, 360), ...arc(20, 60, 20, 10, 0, 180)], THICK), ...[10, 20, 30].map(x => line([[x, 16], [x, 56]], { sw: 1.5, dash: '3 2' }))]);

  // ---- instruments (ISA-5.1): tag letters above, number below ----
  const tag = (cx, cy, color = C.line) => [text(cx, cy - 3, '{letters}', 11, { color }), text(cx, cy + 10, '{number}', 9, { color, bold: false })];
  add('instrument', 'Instrument veld', 'Instrument, in the field', 'Instrument, in het veld', 44, 44, [oval(0, 0, 44, 44, ST), tag(22, 22)], PV);
  add('instrument', 'Instrument regelkamer', 'Instrument, control room', 'Instrument, regelkamer', 44, 44, [oval(0, 0, 44, 44, ST), line([[0, 22], [44, 22]], { sw: 1 }), tag(22, 21)], PV);
  add('instrument', 'Instrument SCADA', 'Shared display / control (SCADA)', 'Weergave of regeling in SCADA', 44, 44, [rect(0, 0, 44, 44, ST), oval(0, 0, 44, 44, { fill: 'none' }), line([[0, 22], [44, 22]], { sw: 1 }), tag(22, 21)], PV);
  add('instrument', 'Instrument PLC', 'PLC function / interlock', 'PLC-functie / vergrendeling', 48, 48, [rect(0, 0, 48, 48, ST), poly([[24, 0], [48, 24], [24, 48], [0, 24]], { fill: 'none' }), tag(24, 23)], PV);
  add('instrument', 'Instrument computer', 'Computer function', 'Computerfunctie', 52, 44, [poly([[13, 0], [39, 0], [52, 22], [39, 44], [13, 44], [0, 22]], ST), line([[0, 22], [52, 22]], { sw: 1 }), tag(26, 21)], PV);
  add('instrument', 'Schakelaar instrument', 'Switch (level, pressure, position)', 'Schakelaar (niveau, druk, stand)', 44, 44, [oval(0, 0, 44, 44, ST), tag(22, 22, 'state-inv')], SW);
  add('instrument', 'Niveauvork', 'Level switch on a tank wall', 'Niveauschakelaar op tankwand', 34, 18, [rect(0, 0, 16, 18, ST), line([[16, 5], [34, 5]], THICK), line([[16, 13], [34, 13]], THICK)], SW);
  add('instrument', 'Flowmeter magnetisch', 'Magnetic flow meter', 'Magnetische flowmeter', 44, 34, [oval(5, 0, 34, 34, ST), line([[0, 17], [44, 17]], { sw: 1 }), text(22, 13, 'M', 11), text(22, 29, 'F', 11)], PV);
  add('instrument', 'Massaflowmeter', 'Mass flow meter (Coriolis)', 'Massaflowmeter (Coriolis)', 56, 44, [rect(0, 30, 56, 14, ST), line([[10, 30], [10, 16], ...arc(28, 16, 18, 14, 180, 360, 10), [46, 30]], { sw: 3 })], PV);
  add('instrument', 'Temperatuurvoeler', 'Temperature probe', 'Temperatuurvoeler', 18, 50, [rect(0, 0, 18, 14, { rx: 3, fill: 'state' }), rect(7, 14, 4, 34, { rx: 2 })], PV);
  add('instrument', 'Manometer', 'Pressure gauge', 'Manometer', 34, 44, [oval(0, 0, 34, 34, ST), line([[17, 34], [17, 44]], THICK), line([[17, 17], [26, 8]], THICK), line(arc(17, 17, 12, 12, 140, 400), { sw: 1 })], PV);
  add('instrument', 'Weegcel', 'Load cell / weighing', 'Weegcel / weging', 40, 26, [rect(4, 0, 32, 6), rect(13, 6, 14, 12, ST), line([[0, 24], [40, 24]], { sw: 3 }), line([[20, 18], [20, 24]], THICK)], PV);

  // ---- piping parts ----
  add('piping', 'Stroomrichting', 'Flow direction', 'Stroomrichting', 20, 16, [poly([[0, 0], [20, 8], [0, 16]], { fill: C.line })]);
  add('piping', 'Verloopstuk', 'Reducer', 'Verloopstuk', 30, 24, [poly([[0, 0], [30, 6], [30, 18], [0, 24]])]);
  add('piping', 'Afsluitkap', 'Blind cap', 'Afsluitkap', 12, 24, [line([[3, 0], [3, 24]], THICK), poly(arc(4, 12, 8, 11, -90, 90))]);
  add('piping', 'Slang', 'Hose', 'Slang', 80, 20, [line(wave(4, 10, 72, 8, 3), { sw: 3 }), line([[1, 2], [1, 18]], THICK), line([[79, 2], [79, 18]], THICK)]);
  add('piping', 'Koppelpaneel', 'Flow plate / swing bend panel', 'Koppelpaneel (omzwaaibocht)', 70, 70, [rect(0, 0, 70, 70, { rx: 4 }), line(arc(35, 35, 20, 22, 180, 360), { sw: 6, stroke: 'state' }), ...[[9, 29], [49, 29], [29, 51]].map(([x, y]) => oval(x, y, 12, 12, { fill: '#ffffff' }))], SW);
  add('piping', 'Sproeibol', 'CIP spray ball', 'CIP-sproeibol', 40, 44, [line([[20, 0], [20, 14]], { sw: 3 }), oval(12, 14, 16, 16, ST), ...[20, 55, 90, 125, 160].map(a => { const r = a * Math.PI / 180; return line([[20 + 11 * Math.cos(r), 22 + 11 * Math.sin(r)], [20 + 19 * Math.cos(r), 22 + 19 * Math.sin(r)]].map(p => p.map(v => Math.round(v * 10) / 10)), { sw: 1.2, dash: '3 2' }); })], SW);
  add('piping', 'Kijkglas', 'Sight glass', 'Kijkglas', 40, 26, [rect(0, 3, 40, 20), oval(10, 3, 20, 20, { fill: '#ffffff' }), line([[14, 17], [23, 8]], { sw: 1 })]);
  add('piping', 'Condenspot', 'Steam trap', 'Condenspot', 34, 34, [oval(0, 0, 34, 34), poly([[29, 5], [29, 29], [5, 29]], { fill: C.line })]);
  add('piping', 'Pulsatiedemper', 'Pulsation damper', 'Pulsatiedemper', 36, 56, [oval(0, 0, 36, 44, THICK), line([[1, 22], [35, 22]], { dash: '4 2' }), line([[18, 44], [18, 56]], THICK)]);
  add('piping', 'Breekplaat', 'Rupture disc', 'Breekplaat', 24, 30, [line([[2, 0], [2, 30]], THICK), line([[22, 0], [22, 30]], THICK), line([[2, 3], ...arc(2, 15, 14, 12, -90, 90, 8), [2, 27]], { stroke: 'state', sw: 2.5 })],
    { states: [{ name: 'gebroken', when: [is('Signaal')], fill: C.alarm1, blink: true }, { name: 'normaal', when: [], fill: C.line }] });
  add('piping', 'Afvoer', 'Drain', 'Afvoer / riool', 30, 28, [line([[15, 0], [15, 12]], THICK), poly([[0, 12], [30, 12], [15, 28]])]);
  add('piping', 'Naar ander beeld', 'Off-page connector, out', 'Verwijzing naar ander blad', 70, 26, [poly([[0, 0], [56, 0], [70, 13], [56, 26], [0, 26]])]);
  add('piping', 'Van ander beeld', 'Off-page connector, in', 'Verwijzing van ander blad', 70, 26, [poly([[0, 0], [70, 0], [70, 26], [0, 26], [14, 13]])]);

  // ---- machines and handling ----
  add('machine', 'Transportband', 'Conveyor', 'Transportband', 140, 24, [rect(0, 0, 140, 24, { rx: 12, fill: 'state' }), ...[4, 62, 120].map(x => oval(x, 4, 16, 16, { fill: C.fill }))], M);
  add('machine', 'Transportschroef', 'Screw conveyor', 'Transportschroef', 140, 26, [rect(20, 3, 120, 20, ST), rect(0, 0, 20, 26, ST), text(10, 17, 'M', 11, { color: 'state-inv' }), line(wave(26, 13, 108, 7, 5), INV)], M);
  add('machine', 'Vulmachine', 'Filling machine', 'Vulmachine', 120, 80, [rect(0, 0, 120, 30, { rx: 3, fill: 'state' }), ...[20, 50, 80].flatMap(x => [poly([[x, 30], [x + 14, 30], [x + 7, 40]], ST), rect(x, 46, 14, 20, { rx: 2 })]), line([[0, 69], [120, 69]], { sw: 4 })], M);
  add('machine', 'Kaaspers', 'Cheese press', 'Kaaspers', 90, 80, [line([[4, 80], [4, 4], [86, 4], [86, 80]], { sw: 4 }), rect(37, 6, 16, 22, ST), rect(18, 28, 54, 8, ST), rect(22, 44, 46, 22, { rx: 7 }), line([[8, 72], [82, 72]], { sw: 4 })], M);
  add('machine', 'Palletiseerder', 'Palletiser', 'Palletiseerder', 90, 70, [...[[10, 40], [34, 40], [58, 40], [22, 20], [46, 20]].map(([x, y]) => rect(x, y, 22, 18)), rect(2, 60, 86, 8, { fill: C.line }), rect(30, 0, 30, 10, ST), line([[45, 10], [45, 20]], THICK)], M);

  // ---- general ----
  add('general', 'Frequentieregelaar', 'Variable speed drive', 'Frequentieregelaar', 36, 36, [rect(0, 0, 36, 36, ST), line([[0, 36], [36, 0]], INV), line(wave(4, 11, 14, 4, 1), INV), line(wave(18, 27, 14, 4, 1), INV)], M);
  add('general', 'Noodstop', 'Emergency stop', 'Noodstop', 36, 36, [oval(0, 0, 36, 36, { fill: '#ffffff' }), oval(6, 6, 24, 24, ST)],
    { states: [{ name: 'bediend', when: [is('Signaal')], fill: C.alarm1, blink: true }, { name: 'normaal', when: [], fill: C.fill }] });
  add('general', 'Mangat', 'Manhole / door contact', 'Mangat / deurcontact', 34, 34, [oval(0, 0, 34, 34, ST), oval(5, 5, 24, 24, { fill: 'none', stroke: 'state-inv', sw: 1 }), line([[17, 10], [17, 24]], INV), line([[10, 17], [24, 17]], INV)],
    { states: [{ name: 'open', when: [is('Signaal')], fill: C.on }, { name: 'dicht', when: [], fill: C.off }] });
  add('general', 'Signaallamp', 'Status lamp', 'Signaallamp', 24, 24, [oval(0, 0, 24, 24, ST), line([[4, 4], [20, 20]], Object.assign({}, INV, { sw: 1 })), line([[20, 4], [4, 20]], Object.assign({}, INV, { sw: 1 }))], SW);

  // Categories of the symbols that were already there.
  const OLD = { valve: ['Klep', 'Regelklep'], pump: ['Pomp', 'Motor'], tank: ['Tank', 'Silo'], agitator: ['Roerwerk'], heat: ['Warmtewisselaar'], separation: ['Filter'], instrument: ['Instrument'], general: ['Schakelaar'], transfer: ['Xfer in', 'Xfer uit'] };
  for (const [c, keys] of Object.entries(OLD)) for (const k of keys) if (H.BUILTIN_SYMBOLS[k]) H.BUILTIN_SYMBOLS[k].category = c;
  // The level of the original cone tank ran outside its outline.
  H.BUILTIN_SYMBOLS.Silo.level.shape = 's1';
  for (const [k, s] of Object.entries(lib)) if (!H.BUILTIN_SYMBOLS[k]) H.BUILTIN_SYMBOLS[k] = s;

  // ---- which symbol fits a tag: letters as on the P&IDs (PV110311, TA123401, ...) ----
  const BY_LETTERS = {
    PV: 'Klep pneumatisch', HV: 'Handklep', CV: 'Regelklep', YV: 'Magneetventiel', RX: 'Terugslagklep', CO: 'Condenspot', CS: 'Slang',
    PU: 'Centrifugaalpomp', RW: 'Propellerroerwerk', TA: 'Tank bolle bodem', WB: 'Wrongelbereider', LP: 'Tankwagen',
    WW: 'Platenwarmtewisselaar', HE: 'Platenwarmtewisselaar', EH: 'Elektrische verwarmer', CF: 'Separator', PD: 'Pulsatiedemper',
    FT: 'Flowmeter magnetisch', MFT: 'Massaflowmeter',
  };
  function forTag(name, style) {
    const m = String(name || '').match(/^([A-Z]{2,4})-?\d{4,}/);
    if (!m) return null;
    const pm = style !== 'isa101', own = pm && H.symbolLibrary.PM_LETTERS?.[m[1]];
    if (own) return own;
    if (BY_LETTERS[m[1]]) return BY_LETTERS[m[1]];
    if (/^(LS|PS|FS|TS|DPS|BS|BZ|ZS)/.test(m[1])) return pm ? 'PM schakelaar' : 'Schakelaar instrument';
    if (/^[A-Z]{1,2}[TEI]$/.test(m[1])) return 'Instrument veld';
    return null;
  }

  // Attributes this object has under another name, as { Niveau: 'Level' }.
  const ALIASES = { Niveau: ['Level'], PV: ['Value', 'Waarde'] };
  function attrMapFor(sym, has) {
    const used = new Set((sym.states || []).flatMap(s => (s.when || []).map(c => c.attr)));
    if (sym.level) used.add(sym.level.attr);
    const map = {};
    for (const a of used) { const alt = !has(a) && (ALIASES[a] || []).find(has); if (alt) map[a] = alt; }
    return Object.keys(map).length ? map : null;
  }

  // Symbols per category for pickers: [[category, [[key, symbol], ...]], ...], own symbols first.
  function groups(all, filter) {
    const f = String(filter || '').trim().toLowerCase(), out = new Map([['own', []], ...CATEGORIES.map(c => [c, []])]);
    for (const [k, s] of Object.entries(all)) {
      const words = [k, s.title, ...Object.values(s.title_i18n || {})].join(' ').toLowerCase();
      if (f && !f.split(/\s+/).every(w => words.includes(w))) continue;
      out.get(H.BUILTIN_SYMBOLS[k] && out.has(s.category) ? s.category : 'own').push([k, s]);
    }
    return [...out].filter(([, l]) => l.length);
  }
  // State shown in the palette: the block-style valves only show their flow path when open.
  function previewState(sym) {
    const i = sym.category === 'pm' ? (sym.states || []).findIndex(s => /^(open|draait|aan|actief)$/.test(s.name)) : -1;
    return i < 0 ? undefined : i;
  }
  H.symbolLibrary = {
    add: (c, key, ...rest) => { add(c, key, ...rest); if (!H.BUILTIN_SYMBOLS[key]) H.BUILTIN_SYMBOLS[key] = lib[key]; },
    draw: { line, poly, rect, oval, text, arc }, states: { VALVE, MOTOR, SWITCH, FAULT }, previewState,
    CATEGORIES, forTag, attrMapFor, groups,
  };
})();
