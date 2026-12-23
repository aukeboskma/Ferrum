// Symbols in block style, loaded after hmi-symbols.js.
//
// Drawn like the screens operators already know, so they recognise them. A valve is
// a small block with the flow path inside it: the path changes with the state (`showIn` on a
// shape) and the block turns green when the valve is activated. Pipe connections are on a
// 10-pixel grid: block 20x30, side ports at y = 10 and y = 20, top and bottom at x = 10.
// Turn and mirror a symbol for the other connections.
'use strict';
(() => {
  const H = window.SkipperHMI, { add: put, draw, states } = H.symbolLibrary;
  const { line, poly, rect, oval, text, arc } = draw;
  const K = '#000000', GREY = '#b4b4b4', BG = '#e6e6e6', PALE = '#8fe88f';
  const add = (...a) => put('pm', ...a);
  const p = (points, o) => line(points, Object.assign({ stroke: K, sw: 1.2 }, o));
  const area = (points, o) => poly(points, Object.assign({ stroke: K, sw: 1.2 }, o));
  const box = (x, y, w, h, o) => rect(x, y, w, h, Object.assign({ stroke: K, sw: 1.2, fill: 'state' }, o));
  const ring = (x, y, d, o) => oval(x, y, d, d, Object.assign({ stroke: K, sw: 1.2, fill: 'none' }, o));
  const label = (x, y, t, size, o) => text(x, y, t, size, Object.assign({ color: K }, o));

  // Dots of the legend; an object without these attributes shows none.
  const markers = { sup: 'Onderdrukt', man: 'Hand', sim: 'Simulatie', flt: 'Fout' };
  const V = { faceplate: 'Klep', states: states.VALVE, markers }, M = { faceplate: 'Motor', states: states.MOTOR, markers };
  const SW = { states: states.SWITCH };
  // Active = attribute `Actief`; another attribute or value (e.g. a phase state) per element.
  const RUNS = [{ name: 'Actief', type: 'attr', default: 'Actief' }, { name: 'ActiefBij', type: 'text', default: true }];
  const runs = [{ name: 'actief', when: [{ attr: '{Actief}', op: '==', value: '{ActiefBij}' }], fill: H.C.on }, { name: 'rust', when: [], fill: GREY }];
  const color = (name, value) => ({ name, type: 'color', default: value });
  const ACTIVE = [states.FAULT, { name: 'actief', when: [{ attr: 'Actief', op: '==', value: true }], fill: H.C.on }, { name: 'rust', when: [], fill: H.C.off }];
  const open = s => Object.assign({ showIn: ['open'] }, s);
  const rest = s => Object.assign({ showIn: states.VALVE.map(x => x.name).filter(n => n !== 'open') }, s);

  // ---- valve blocks ----
  const block = box(0, 0, 20, 30);
  // The lines of this one are set per object, on the tab Config of its faceplate.
  add('PM klep', 'Valve block, set per object', 'Klep, per object instelbaar', 20, 30, [block], Object.assign({ valve: true, label: { pos: 'object' } }, V));
  add('PM klep haaks', 'Valve block, angle', 'Klep, haaks', 20, 30, [block, open(p([[10, 0], [10, 10], [20, 10]]))], V);
  add('PM klep recht', 'Valve block, straight', 'Klep, recht', 20, 30, [block, open(p([[10, 0], [10, 30]]))], V);
  add('PM omstelklep', 'Change-over valve (rest: corner)', 'Omstelklep (rust: hoek)', 20, 30, [block, rest(p([[0, 20], [10, 20], [10, 30]])), open(p([[20, 10], [10, 10], [10, 20], [0, 20]]))], V);
  add('PM mixproof', 'Mixproof valve, two lines', 'Mixproofklep, twee lijnen', 20, 30, [block, p([[0, 10], [20, 10]]), p([[0, 20], [20, 20]]), open(p([[10, 10], [10, 20]]))], V);
  add('PM mixproof hoek', 'Mixproof valve, line and corner', 'Mixproofklep, lijn en hoek', 20, 30, [block, p([[0, 10], [20, 10]]), p([[20, 20], [10, 20], [10, 30]]), open(p([[10, 10], [10, 20]]))], V);
  add('PM aftakklep', 'Branch valve on a line', 'Aftakklep op een lijn', 20, 30, [block, p([[0, 20], [20, 20]]), open(p([[10, 20], [10, 30]]))], V);
  const disc = y => [ring(5, y + 10, 10), rest(p([[10, y], [10, y + 10]])), rest(p([[10, y + 20], [10, y + 30]])), open(p([[0, y + 15], [5, y + 15]])), open(p([[15, y + 15], [20, y + 15]]))];
  add('PM vlinderklep', 'Butterfly valve', 'Vlinderklep', 20, 30, [block, disc(0)], V);
  add('PM handklep', 'Hand valve (O = open)', 'Handklep (O = open)', 36, 42, [box(0, 12, 20, 30), disc(12), p([[10, 0], [10, 12]]), p([[4, 5], [16, 5]]), open(label(29, 13, 'O', 14))], V);
  const actuator = [rect(9, 0, 12, 7, { fill: '#ffffff', stroke: K, sw: 1.2 }), p([[15, 7], [15, 18]])];
  const tie = o => [area([[6, 11], [15, 18], [6, 25]], o), area([[24, 11], [15, 18], [24, 25]], o)];
  add('PM ventiel', 'Valve, on/off (block)', 'Ventiel, aan/uit (blokje)', 30, 30, [box(0, 0, 30, 30), actuator, tie({ fill: '#ffffff' })], V);

  // ---- control valves: normally open / normally closed is printed beside the actuator ----
  const dome = [box(24, 0, 20, 10, { fill: GREY }), area(arc(34, 10, 9, 7, 180, 360))];
  for (const [kind, en, nl] of [['NO', 'normally open', 'normaal open'], ['NC', 'normally closed', 'normaal dicht']]) {
    const t = label(11, 12, kind, 13);
    add('PM regelklep ' + kind, 'Control valve, ' + en, 'Regelklep, ' + nl, 50, 30,
      [t, dome, p([[34, 10], [34, 23]]), area([[24, 16], [34, 23], [24, 30]], { fill: K }), area([[44, 16], [34, 23], [44, 30]], { fill: K })], { faceplate: 'Meting' });
    add('PM regelklep haaks ' + kind, 'Control valve, angle, ' + en, 'Regelklep haaks, ' + nl, 50, 36,
      [t, dome, p([[34, 10], [34, 16]]), box(27, 16, 14, 20, { fill: BG }), p([[27, 26], [34, 26], [34, 36]])], { faceplate: 'Meting' });
  }

  // ---- pumps ----
  const blade = a => p(Array.from({ length: 7 }, (_, i) => {
    const r = 11 * i / 6, d = (a + 65 * i / 6) * Math.PI / 180;
    return [Math.round((15 + r * Math.cos(d)) * 10) / 10, Math.round((13 + r * Math.sin(d)) * 10) / 10];
  }));
  const pump = y => [area([[4, y + 21], [26, y + 21], [27, y + 28], [3, y + 28]], { fill: BG }), ring(4, y + 2, 22, { fill: 'state' }), ...[0, 90, 180, 270].map(blade).map(b => Object.assign(b, { points: b.points.map(([x, py]) => [x, py + y]) }))];
  add('PM pomp', 'Pump', 'Pomp', 30, 30, [pump(0)], M);
  add('PM pomp richting', 'Pump with flow direction', 'Pomp met stroomrichting', 30, 36, [p([[4, 4], [24, 4]]), area([[18, 1], [26, 4], [18, 4]], { fill: K }), pump(6)], M);

  // ---- instruments and control ----
  add('PM schakelaar', 'Switch / position feedback', 'Schakelaar / standmelding', 14, 14, [box(0, 0, 14, 14), ring(3, 3, 8)], SW);
  add('PM PID', 'PID controller', 'PID-regelaar', 26, 26, [rect(0, 0, 26, 26, { rx: 2, fill: 'state', stroke: '#8a929a', sw: 1 }), p([[5, 4], [5, 12], [21, 12]]), ...[9, 13, 17].map(x => p([[x, 10], [x, 12]], { sw: 1 })), area([[11, 4], [17, 4], [14, 8]], { fill: K }), label(13, 23, 'PID', 10)],
    { faceplate: 'Meting', states: ACTIVE });

  // ---- tanks ----
  const vessel = (w, top, y0, y1, tip) => [[w / 2, top], [w - 8, y0], [w - 8, y1], [w / 2, tip], [8, y1], [8, y0]];
  // Hatching of the insulated wall, as short strokes.
  const hatch = (x, y0, y1) => { const out = []; for (let y = y0 + 6; y <= y1; y += 6) out.push(p([[x, y], [x + 7, y - 6]], { sw: 0.8 })); return out; };
  const LEVEL = { faceplate: 'Tank', level: { attr: 'Niveau', min: 0, max: '{NiveauMax}', inset: 0, fill: '#c3c7cb', shape: 's1' }, states: runs, params: [...RUNS, { name: 'NiveauMax', type: 'number', default: 100 }] };
  const name = (cx, y, w) => [rect(cx - w / 2, y, w, 14, { fill: BG, stroke: K, sw: 1 }), label(cx, y + 11, '{object}', 11, { bold: false })];
  const foot = (x, y) => [rect(x, y, 6, 16, { fill: '#ffffff', stroke: K, sw: 1 }), p([[x - 1, y + 19], [x + 7, y + 19]], { sw: 2 })];
  add('PM tank', 'Tank, insulated', 'Tank, geïsoleerd', 110, 150, [
    area(vessel(110, 0, 14, 122, 138), { fill: BG }), foot(16, 128), foot(88, 128),
    ...[24, 36, 48, 62, 74, 86].map(x => line([[55, 2], [x, 15], [x, 121], [55, 136]], { stroke: 'state', sw: 1.2 })),
    rect(1, 14, 7, 110, { fill: '#ffffff', stroke: K, sw: 1 }), rect(102, 14, 7, 110, { fill: '#ffffff', stroke: K, sw: 1 }), hatch(1, 14, 124), hatch(102, 14, 124),
    p([[1, 124], [55, 143], [109, 124]], { sw: 3 }), p([[8, 14], [102, 14]]), p([[55, 0], [55, 20]]), p([[50, 24], [55, 20], [60, 24]]), name(55, 52, 74),
  ], LEVEL);
  add('PM tank eenvoudig', 'Tank, simple', 'Tank, eenvoudig', 90, 50, [box(0, 0, 90, 50, { fill: BG }), label(45, 20, '{object}', 11, { bold: false })],
    { faceplate: 'Tank', level: { attr: 'Niveau', min: 0, max: 100, inset: 0, fill: '#c3c7cb', shape: 's1' } });
  add('PM vat', 'Vessel / steam pot', 'Vat / dampvat', 10, 44, [rect(0, 0, 10, 44, { rx: 5, fill: GREY, stroke: K, sw: 1.2 })]);

  // ---- heat exchangers ----
  const plates = (x, w) => Array.from({ length: Math.floor(w / 4) + 1 }, (_, i) => line([[x + i * 4, 0], [x + i * 4, 60]], { stroke: 'state', sw: 1.4 }));
  const PLATES = { states: runs, params: [...RUNS, color('Boven', '#ec0000'), color('Onder', '#7f7fff')] };
  add('PM platensectie', 'Plate heat exchanger, one section', 'Platenwisselaar, sectie', 40, 60,
    [plates(0, 40), p([[0, 10], [10, 10], [15, 24], [25, 24], [30, 10], [40, 10]], { stroke: '{Boven}', sw: 1.6 }), p([[0, 50], [10, 50], [15, 36], [25, 36], [30, 50], [40, 50]], { stroke: '{Onder}', sw: 1.6 })], PLATES);
  add('PM platengestel', 'Plate heat exchanger, frame', 'Platenwisselaar, gestel', 330, 90,
    [p([[6, 6], [324, 6]]), p([[6, 14], [324, 14]], { stroke: '#7f7f7f' }), p([[6, 76], [324, 76]]), p([[6, 80], [324, 80]]),
      ...[0, 324].flatMap(x => [rect(x, 0, 6, 82, { fill: GREY, stroke: K, sw: 1.2 }), area([[x, 80], [x + 6, 80], [x + 8, 88], [x - 2, 88]], { fill: GREY })]), rect(54, 14, 5, 62, { fill: BG, stroke: K, sw: 1 })]);
  const zig = (x, d) => p(Array.from({ length: 13 }, (_, i) => [x + (i % 2 ? d : 0), 14 + i * 4]), { sw: 1 });
  add('PM buizenwisselaar', 'Tubular heat exchanger', 'Buizenwisselaar', 28, 76,
    [rect(10, 0, 8, 6, { fill: BG, stroke: K, sw: 1 }), rect(10, 70, 8, 6, { fill: BG, stroke: K, sw: 1 }), p([[10, 6], [4, 14]], { sw: 1 }), p([[18, 6], [24, 14]], { sw: 1 }), p([[10, 70], [4, 62]], { sw: 1 }), p([[18, 70], [24, 62]], { sw: 1 }),
      zig(4, 6), zig(24, -6), p([[14, 6], [14, 70]], { sw: 1 }), p([[24, 14], [18, 24], [10, 52], [4, 62]], { sw: 1 })]);
  add('PM houderbuis', 'Holding tube', 'Houderbuis', 24, 70, [p([[0, 0], [12, 0], [12, 10], [2, 10], ...[16, 26, 36, 46].flatMap(y => [[2, y], [22, y], [22, y + 5], [2, y + 5]]), [2, 60], [12, 60], [12, 70], [0, 70]], { stroke: '#ec0000', sw: 1.6 })]);

  // ---- piping parts and links ----
  add('PM afvoer', 'Drain', 'Afvoer', 16, 26, [p([[8, 0], [8, 26]]), area([[5, 2], [11, 2], [8, 11]], { fill: K }), p([[1, 7], [8, 16], [15, 7]])]);
  add('PM stroompijl', 'Flow arrow', 'Stroompijl', 10, 12, [area([[1, 0], [9, 0], [5, 12]], { fill: K })]);
  const arrow = x => area([[x, 7], [x + 8, 7], [x + 8, 3], [x + 17, 11], [x + 8, 19], [x + 8, 15], [x, 15]], { fill: '#ffffff', stroke: '#7f7f7f', sw: 1 });
  const back = x => Object.assign(arrow(3), { points: arrow(0).points.map(([px, y]) => [x - px, y]) });
  const link = (en, nl, key, mark, dx, text = nl) => add(key, en, nl, 116, 22, [box(0, 0, 116, 22, { fill: BG, stroke: '{Rand}' }), mark],
    { label: { text, pos: 'custom', dx, dy: 15 }, params: [color('Rand', K)] });
  link('Link to another display (out)', 'Naar beeld', 'PM verwijzing uit', arrow(96), 48);
  link('Link from another display (in)', 'Van beeld', 'PM verwijzing in', back(20), 68);
  link('Link from another display (in), arrow on the right', 'Van beeld, pijl rechts', 'PM verwijzing in rechts', back(113), 48, 'Van beeld');

  // Tags on a display: letters -> symbol in this style. `value` = a framed value.
  H.symbolLibrary.PM_LETTERS = {
    PV: 'PM klep', HV: 'PM handklep', CV: 'PM regelklep NC', YV: 'PM ventiel', PU: 'PM pomp', TA: 'PM tank', WW: 'PM platensectie', HE: 'PM platensectie',
  };
})();
