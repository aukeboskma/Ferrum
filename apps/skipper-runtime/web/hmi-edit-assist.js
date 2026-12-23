// Display editor helpers: smart guides while dragging, and an automatic draft in the
// browser so an unsaved change survives a closed tab or a crash. Loaded after the editor
// script; uses its globals (doc, sel, drag, items, redrawSel, ...).
'use strict';
(() => {
  document.head.append(h('style', {}, `
  .draft-bar { display:flex; gap:8px; align-items:center; padding:5px 12px; background:#fff4d6; color:#5a4300; border-bottom:1px solid #e6d39a; font-size:13px; flex-wrap:wrap; }
  .draft-bar b { font-weight:600; }
  `));

  // ---------------------------------------------------------------- smart guides
  // While moving a selection, its left/centre/right and top/middle/bottom snap to those of
  // other elements within a few screen pixels, and a red line shows the match.
  // Hold Ctrl to move freely.
  const NS = H.NS, svg = $('#svg');
  let cache = null; // { drag, xs:[...], ys:[...] } edges of the elements that stay put
  const edges = b => ({ x: [b.x, b.x + b.w / 2, b.x + b.w], y: [b.y, b.y + b.h / 2, b.y + b.h] });
  function targets() {
    if (cache?.drag === drag) return cache;
    const xs = [], ys = [];
    for (const e of items()) {
      if (sel.has(e.id) || !editable(e) || layerOf(e)?.visible === false) continue;
      const b = H.bbox(e), ed = edges(b);
      ed.x.forEach(v => xs.push({ v, b })); ed.y.forEach(v => ys.push({ v, b }));
    }
    if (kind === 'display' && doc) { const W = doc.width, Hh = doc.height; [0, W / 2, W].forEach(v => xs.push({ v, b: { x: 0, y: 0, w: W, h: Hh } })); [0, Hh / 2, Hh].forEach(v => ys.push({ v, b: { x: 0, y: 0, w: W, h: Hh } })); }
    cache = { drag, xs, ys }; return cache;
  }
  function selBox() {
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const e of items()) if (sel.has(e.id)) { const b = H.bbox(e); x0 = Math.min(x0, b.x); y0 = Math.min(y0, b.y); x1 = Math.max(x1, b.x + b.w); y1 = Math.max(y1, b.y + b.h); }
    return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
  }
  // Best match on one axis: the smallest distance under the threshold.
  function best(mine, list, tol) {
    let m = null;
    for (const [i, v] of mine.entries()) for (const t of list) { const d = t.v - v; if (Math.abs(d) <= tol && (!m || Math.abs(d) < Math.abs(m.d))) m = { d, at: t.v, i, b: t.b }; }
    return m;
  }
  function clearGuides() { $('#overlay')?.querySelectorAll('.guide').forEach(n => n.remove()); }
  function line(x1, y1, x2, y2, k) {
    const l = document.createElementNS(NS, 'line');
    Object.entries({ x1, y1, x2, y2, stroke: '#e0302a', 'stroke-width': k, 'stroke-dasharray': `${4 * k} ${2 * k}`, 'pointer-events': 'none', class: 'guide' }).forEach(([a, v]) => l.setAttribute(a, v));
    $('#overlay')?.append(l);
  }
  svg.addEventListener('pointermove', ev => {
    if (!drag || drag.mode !== 'move' || !drag.moved || !doc) { return; }
    clearGuides();
    if (ev.ctrlKey || ev.metaKey) return;
    const k = vb ? vb[2] / svg.getBoundingClientRect().width : 1, tol = 6 * k;
    const t = targets(), b = selBox(), ed = edges(b);
    const mx = best(ed.x, t.xs, tol), my = best(ed.y, t.ys, tol);
    const dx = mx ? Math.round(mx.d) : 0, dy = my ? Math.round(my.d) : 0;
    if (dx || dy) {
      for (const e of items()) if (sel.has(e.id)) { if (e.type === 'line') e.points = e.points.map(p => [p[0] + dx, p[1] + dy]); else { e.x += dx; e.y += dy; } }
      redrawSel(); clearGuides();
    }
    if (mx) { const o = mx.b, y0 = Math.min(o.y, b.y + dy), y1 = Math.max(o.y + o.h, b.y + dy + b.h); line(mx.at, y0 - 8 * k, mx.at, y1 + 8 * k, k); }
    if (my) { const o = my.b, x0 = Math.min(o.x, b.x + dx), x1 = Math.max(o.x + o.w, b.x + dx + b.w); line(x0 - 8 * k, my.at, x1 + 8 * k, my.at, k); }
  });
  addEventListener('pointerup', () => { cache = null; clearGuides(); });

  // ---------------------------------------------------------------- automatic draft
  // Every few seconds an unsaved document goes to local storage; opening it again offers
  // to restore it. Saving (or discarding) removes the draft.
  const PREFIX = 'skipper.hmi.draft.';
  const key = () => PREFIX + kind + '.' + name;
  function store() {
    if (!doc || !name || kind === undefined) return;
    try {
      if (dirty()) localStorage.setItem(key(), JSON.stringify({ kind, name, base: version, at: Date.now(), json: JSON.stringify(doc) }));
      else localStorage.removeItem(key());
    } catch { /* storage full (large images): no draft */ }
  }
  setInterval(store, 5000);
  addEventListener('pagehide', store);
  const bar = h('div', { class: 'draft-bar', hidden: true });
  $('#wrap-canvas').before(bar);
  function offer(d) {
    const when = new Date(d.at).toLocaleString(I18n.locale, { dateStyle: 'short', timeStyle: 'short' });
    bar.replaceChildren(
      h('span', {}, T('hmie.draft_auto.found', { name: d.name, when }), d.base && d.base !== version ? ' ' + T('hmie.draft_auto.older', { version: d.base }) : ''),
      h('button', { class: 'pri', onclick: () => { checkpoint(); doc = JSON.parse(d.json); bar.hidden = true; showKind(); updateState(); toast(T('hmie.draft_auto.restored')); } }, T('hmie.draft_auto.restore')),
      h('button', { onclick: () => { localStorage.removeItem(PREFIX + d.kind + '.' + d.name); bar.hidden = true; } }, T('hmie.draft_auto.discard')));
    bar.hidden = false;
  }
  function check() {
    bar.hidden = true;
    if (!doc || !name) return;
    let d = null; try { d = JSON.parse(localStorage.getItem(key()) || 'null'); } catch { d = null; }
    if (d && d.json !== JSON.stringify(doc)) offer(d);
  }
  const orig = window.openDoc;
  window.openDoc = async function (...a) { const r = await orig.apply(this, a); check(); return r; };
})();
