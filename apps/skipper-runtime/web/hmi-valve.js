// Configurable valve in block style: which lines are drawn inside the block,
// with one value for "activated" and one for "deactivated", and where the tag name stands.
//
// The settings belong to the object, not to a display, and use the bit values of the
// valve faceplate (tab Config) of the existing system, so existing settings can be taken over as they are:
//
//   ports 1..512:  1 top, 2/4/8 right (high, middle, low), 16 bottom, 32/64/128 left (low,
//                  middle, high), 256 centre line, 512 circle. Lying valve = turned 90 degrees.
//   utility type:  1/2/4/8 triangle at top/right/bottom/left, 16/32/64/128 actuator there.
//   h, v:          place of the tag name; the block itself is at h 57..71, v 14..34.
'use strict';
(() => {
  const H = window.SkipperHMI, el = H.el, K = '#000000';
  const T = (k, p) => window.I18n ? I18n.t(k, p) : k;
  const PORTS = { 1: [[10, 0], [10, 10]], 2: [[10, 10], [20, 10]], 4: [[10, 15], [20, 15]], 8: [[10, 20], [20, 20]], 16: [[10, 20], [10, 30]], 32: [[0, 20], [10, 20]], 64: [[0, 15], [10, 15]], 128: [[0, 10], [10, 10]], 256: [[10, 10], [10, 20]] };
  const TRIANGLES = { 1: [[5, 9], [15, 9], [10, 15]], 2: [[16, 10], [16, 20], [10, 15]], 4: [[5, 21], [15, 21], [10, 15]], 8: [[4, 10], [4, 20], [10, 15]] };
  const ACTUATORS = { 16: [[6, 5, 8, 3], [[10, 8], [10, 15]]], 32: [[17, 11, 3, 8], [[17, 15], [10, 15]]], 64: [[6, 22, 8, 3], [[10, 22], [10, 15]]], 128: [[0, 11, 3, 8], [[3, 15], [10, 15]]] };
  const DEFAULT = { open: 3, closed: 0, utility: 0 };
  // [name, activated, deactivated, utility type]
  const PRESETS = [['angle', 3, 0, 0], ['straight', 273, 0, 0], ['changeover', 290, 48, 0], ['mixproof', 426, 170, 0], ['mixproof_corner', 410, 154, 0], ['branch', 56, 40, 0], ['butterfly', 580, 785, 0], ['utility', 0, 0, 26]];

  const line = (points, o) => Object.assign({ type: 'line', points, stroke: K, sw: 1.2 }, o);
  const settings = c => Object.assign({}, DEFAULT, c || {});
  // Shapes of the 20x30 symbol for these settings.
  function shapes(cfg, active) {
    const c = settings(cfg), out = [];
    if (c.utility) {
      out.push({ type: 'rect', x: 0, y: 5, w: 20, h: 20, fill: 'state', stroke: K, sw: 1.2 });
      for (const [b, [r, l]] of Object.entries(ACTUATORS)) if (c.utility & b) out.push(line(l), { type: 'rect', x: r[0], y: r[1], w: r[2], h: r[3], fill: H.C.field, stroke: K, sw: 1 });
      for (const [b, p] of Object.entries(TRIANGLES)) if (c.utility & b) out.push(line(p, { closed: true, fill: H.C.field, sw: 1 }));
      return out;
    }
    const bits = active ? c.open : c.closed;
    out.push({ type: 'rect', x: 0, y: 0, w: 20, h: 30, fill: 'state', stroke: K, sw: 1.2 });
    for (const [b, p] of Object.entries(PORTS)) if (bits & b) out.push(line(p));
    if (bits & 512) out.push({ type: 'ellipse', x: 6, y: 11, w: 8, h: 8, fill: 'state', stroke: K, sw: 1.2 });
    return out;
  }
  // Tag name place relative to the centre of the block; null when it is not set.
  function labelPos(cfg, w, h, size) {
    if (cfg?.h === undefined || cfg?.v === undefined) return null;
    const s = Math.min(w, h) / 14;
    return { x: w / 2 + (cfg.h - 64) * s, y: h / 2 + (cfg.v - 24) * s + size * 0.85, anchor: 'start' };
  }

  async function load() { const r = await fetch('/api/hmi/objects'); if (!r.ok) throw new Error(await r.text()); return (await r.json()).objects; }
  async function save(obj, cfg) {
    const r = await fetch('/api/hmi/objects', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ objects: { [obj]: cfg } }) });
    if (!r.ok) { let t = await r.text(); try { t = JSON.parse(t).errors.join('; '); } catch { /* plain text */ } throw new Error(t); }
  }

  // Panel to set one valve by clicking the lines. o: { rot, get(), saved(cfg) }.
  function editor(root, obj, o) {
    let cfg = settings(o.get());
    const h = (name, attrs, ...kids) => { const n = document.createElement(name); for (const [k, v] of Object.entries(attrs || {})) k.startsWith('on') ? n[k] = v : n.setAttribute(k, v); n.append(...kids); return n; };
    const field = (key, text) => { const i = h('input', { type: 'number', min: 0, style: 'width:64px' }); i.value = cfg[key] ?? ''; i.onchange = () => { const v = Math.trunc(Number(i.value)); if (i.value === '' && (key === 'h' || key === 'v')) delete cfg[key]; else if (Number.isFinite(v) && (v >= 0 || key === 'h' || key === 'v')) cfg[key] = v; render(); }; return h('label', { style: 'display:flex;gap:6px;align-items:center;justify-content:space-between;font-size:12px' }, text, i); };
    const turned = o.rot == 90 || o.rot == 270;
    // One picture with clickable parts: [bit, draw(parent, attrs)].
    function picture(key, parts) {
      const svg = el('svg', { viewBox: turned ? '-6 3 32 24' : '-2 -2 24 34', style: `position:static;width:${turned ? 150 : 110}px;height:${turned ? 112 : 156}px;touch-action:none` });
      const g = el('g', turned ? { transform: 'rotate(90 10 15)' } : {}, svg);
      el('rect', key === 'utility' ? { x: 0, y: 5, width: 20, height: 20, fill: H.C.off, stroke: K } : { x: 0, y: 0, width: 20, height: 30, fill: key === 'open' ? H.C.on : H.C.off, stroke: K }, g);
      for (const [bit, draw] of parts) {
        const on = !!(cfg[key] & bit), p = el('g', { style: 'cursor:pointer', 'data-bit': bit }, g);
        draw(p, on ? { stroke: K, 'stroke-width': 1.3 } : { stroke: H.C.border, 'stroke-width': 0.6, 'stroke-dasharray': '1.4 1' }, on);
        el('title', {}, p).textContent = String(bit);
        p.onclick = () => { cfg[key] ^= bit; render(); };
      }
      return svg;
    }
    const shorter = ([a, b]) => { const f = t => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]; return [f(0.12), f(0.88)]; };
    const portParts = [...Object.entries(PORTS).map(([b, p]) => [Number(b), (g, a, on) => { const [m, n] = on ? p : shorter(p); el('line', Object.assign({ x1: m[0], y1: m[1], x2: n[0], y2: n[1] }, a), g); const [q, r] = shorter(p); el('line', { x1: q[0], y1: q[1], x2: r[0], y2: r[1], stroke: 'transparent', 'stroke-width': 3.6 }, g); }]),
      [512, (g, a) => { el('circle', Object.assign({ cx: 10, cy: 15, r: 4, fill: 'none' }, a), g); el('circle', { cx: 10, cy: 15, r: 4, fill: 'none', stroke: 'transparent', 'stroke-width': 1.8, 'pointer-events': 'stroke' }, g); }]];
    const utilParts = [...Object.entries(TRIANGLES).map(([b, p]) => [Number(b), (g, a, on) => el('polygon', Object.assign({ points: p.join(' '), fill: on ? H.C.field : 'transparent' }, a), g)]),
      ...Object.entries(ACTUATORS).map(([b, [r]]) => [Number(b), (g, a, on) => el('rect', Object.assign({ x: r[0], y: r[1], width: r[2], height: r[3], fill: on ? H.C.field : 'transparent' }, a), g)])];

    function namePicture() {
      const svg = el('svg', { viewBox: '-110 -50 220 100', style: 'position:static;width:260px;height:118px;background:var(--hmi-equipment);touch-action:none' });
      const g = el('g', { transform: `translate(-10 -15)${turned ? ' rotate(90 10 15)' : ''}` }, svg);
      // 20x30 symbol plus the 8 px margin of the preview.
      const block = el('svg', { x: -8, y: -8, width: 36, height: 46, style: 'position:static;width:36px;height:46px' }, g);
      H.renderSymbolPreview(block, { w: 20, h: 30, shapes: shapes(cfg, false).map(s => s.fill === 'state' ? Object.assign({}, s, { fill: H.C.off }) : s) });
      const p = labelPos(cfg, 20, 30, 12) || { x: 10, y: 44, anchor: 'middle' };
      const t = el('text', { x: p.x - 10, y: p.y - 15, 'font-size': 12, 'text-anchor': p.anchor, 'font-family': 'system-ui, sans-serif', style: 'cursor:move' }, svg); t.textContent = obj;
      let from = null;
      const at = ev => { const m = svg.getScreenCTM(); return [(ev.clientX - m.e) / m.a, (ev.clientY - m.f) / m.d]; };
      t.onpointerdown = ev => { const b = t.getBBox(), q = at(ev); from = [q[0] - b.x, q[1] - (b.y + b.height * 0.8)]; svg.setPointerCapture(ev.pointerId); ev.preventDefault(); ev.stopPropagation(); };
      svg.onpointermove = ev => { if (!from) return; const q = at(ev); t.setAttribute('text-anchor', 'start'); t.setAttribute('x', q[0] - from[0]); t.setAttribute('y', q[1] - from[1]); };
      svg.onpointerup = () => { if (!from) return; from = null; const s = 20 / 14; cfg.h = Math.round(Number(t.getAttribute('x')) / s + 64); cfg.v = Math.round((Number(t.getAttribute('y')) - 12 * 0.85) / s + 24); render(); };
      return svg;
    }
    function render() {
      root.textContent = '';
      const col = (title, ...k) => h('div', { style: 'display:flex;flex-direction:column;gap:6px;align-items:center' }, h('b', { style: 'font-size:12px' }, title), ...k);
      const pre = h('select', {}, h('option', { value: '' }, T('hmis.v.preset')), ...PRESETS.map(([n], i) => h('option', { value: String(i) }, T('hmis.v.p.' + n))));
      pre.onchange = () => { const x = PRESETS[Number(pre.value)]; if (pre.value !== '') { Object.assign(cfg, { open: x[1], closed: x[2], utility: x[3] }); render(); } };
      const stored = settings(o.get()), changed = JSON.stringify(Object.entries(stored).sort()) !== JSON.stringify(Object.entries(cfg).sort());
      const msg = h('span', { style: 'font-size:12px;color:var(--muted)' }, changed ? T('hmis.v.changed') : '');
      const store = h('button', { class: 'fp-btn' }, T('hmis.v.save')); store.disabled = !changed;
      store.onclick = async () => { store.disabled = true; try { await save(obj, cfg); o.saved(JSON.parse(JSON.stringify(cfg))); render(); } catch (e) { msg.textContent = e.message; store.disabled = false; } };
      const reset = h('button', { class: 'fp-btn' }, T('hmis.v.reset')); reset.disabled = !changed; reset.onclick = () => { cfg = settings(o.get()); render(); };
      root.append(h('div', { class: 'valve-cfg', style: 'display:flex;flex-direction:column;gap:10px' },
        h('div', { style: 'display:flex;gap:8px;align-items:center;flex-wrap:wrap' }, pre, h('span', { style: 'font-size:12px;color:var(--muted)' }, T('hmis.v.hint'))),
        h('div', { style: 'display:flex;gap:14px;flex-wrap:wrap' },
          col(T('hmis.v.open'), picture('open', portParts), field('open', '')),
          col(T('hmis.v.closed'), picture('closed', portParts), field('closed', '')),
          col(T('hmis.v.utility'), picture('utility', utilParts), field('utility', ''))),
        ...(cfg.utility ? [h('div', { style: 'font-size:12px;color:var(--muted)' }, T('hmis.v.utility_help'))] : []),
        col(T('hmis.v.name'), namePicture(), h('div', { style: 'display:flex;gap:14px' }, field('h', 'H'), field('v', 'V'))),
        h('div', { style: 'display:flex;gap:8px;align-items:center' }, store, reset, msg)));
    }
    render();
  }

  // Adds the tab Config to an open faceplate.
  function addTab(content, obj, o) {
    const own = document.createElement('div'); own.append(...content.childNodes);
    const cfg = document.createElement('div'); cfg.hidden = true; cfg.style.padding = '10px';
    const bar = document.createElement('div'); bar.className = 'fp-tabs';
    const width = content.parentElement.style.width;
    [[T('hmie.sec_control'), own], [T('hmis.v.tab'), cfg]].forEach(([text, pane], i) => {
      const b = document.createElement('button'); b.className = 'fp-tab' + (i ? '' : ' on'); b.textContent = text;
      b.onclick = () => { own.hidden = pane !== own; cfg.hidden = pane !== cfg; bar.querySelectorAll('button').forEach(x => x.classList.toggle('on', x === b)); const fp = content.parentElement, room = fp.parentElement; fp.style.width = i ? '440px' : width;
        // Keep the larger panel inside the canvas.
        fp.style.top = Math.max(10, Math.min(fp.offsetTop, room.clientHeight - fp.offsetHeight - 10)) + 'px'; fp.style.left = Math.max(10, Math.min(fp.offsetLeft, room.clientWidth - fp.offsetWidth - 10)) + 'px'; };
      bar.append(b);
    });
    content.append(bar, own, cfg);
    editor(cfg, obj, o);
  }
  H.valve = { shapes, labelPos, load, editor, addTab };
})();
