// Navigation of the process display viewer: back/forward/home, tabs per area with alarm
// marks, and displays opened as popup windows. Loaded after the viewer script in
// hmi.html; uses its globals (open, runAction, openFaceplate, docs, ctx, openFps, ...).
//
// A display document may carry `area` (tab on the first row; its displays are tabs on
// the second row), `order` (position within the area) and `home: true`.
// Click actions added here: popup (`target`, optional `title`), back, forward, home and
// close (closes the popup the element is in).
'use strict';
(() => {
  const mk = (name, attrs, ...kids) => {
    const n = document.createElement(name);
    for (const [k, v] of Object.entries(attrs || {})) { if (k === 'class') n.className = v; else if (k.startsWith('on')) n[k] = v; else if (v !== undefined && v !== null && v !== false) n.setAttribute(k, v === true ? '' : v); }
    for (const c of kids.flat()) if (c !== null && c !== undefined) n.append(c.nodeType ? c : document.createTextNode(String(c)));
    return n;
  };
  document.head.append(mk('style', {}, `
  .navbar { display:flex; flex-direction:column; background:#2b3138; color:#e8ecef; flex:none; }
  .navbar .row { display:flex; gap:2px; align-items:stretch; padding:3px 6px 0; overflow-x:auto; }
  .navbar .row2 { background:#3a424b; padding:3px 6px; }
  .navbar button { background:none; border:1px solid transparent; color:inherit; font:inherit; font-size:13px; padding:4px 12px; border-radius:5px 5px 0 0; cursor:pointer; white-space:nowrap; position:relative; }
  .navbar .row2 button { border-radius:4px; font-size:12px; padding:3px 10px; }
  .navbar button:hover { background:rgba(255,255,255,.08); }
  .navbar button.on { background:#3a424b; border-color:#55606b; border-bottom-color:#3a424b; font-weight:600; }
  .navbar .row2 button.on { background:#e8ecef; color:#1d2329; border-color:#e8ecef; }
  .navbar button.nav { padding:4px 9px; border-radius:5px; }
  .navbar button.nav:disabled { opacity:.35; cursor:default; }
  .navbar button.alarm::after { content:''; position:absolute; top:3px; right:3px; width:8px; height:8px; border-radius:50%; background:var(--pc, #d4202a); }
  .navbar button.alarm.unacked::after { animation: hmiblink 1s steps(1) infinite; }
  .navbar .sep { width:1px; background:#55606b; margin:4px 6px; }
  .navbar .grow { flex:1; }
  .fp.hmi-popup { width:auto; max-width:none; }
  .hmi-popup .pop-body { padding:0; background:#bfc4c9; }
  .canvas .hmi-popup svg { display:block; position:static; inset:auto; }
  `));

  // ---------------------------------------------------------------- display index
  // Area, order and the objects on each display (for the alarm marks), from the documents.
  const meta = new Map(); // name -> { title, area, order, home, objects:Set }
  function objectsOf(d) {
    const s = new Set();
    for (const e of d.elements || []) {
      if (e.object) s.add(e.object);
      if (e.tag && e.tag.includes('.')) s.add(e.tag.slice(0, e.tag.lastIndexOf('.')));
    }
    for (const g of Object.values(d.groups || {})) if (g.object) s.add(g.object);
    return s;
  }
  async function loadIndex() {
    const list = docs.filter(d => d.kind === 'display' && d.released);
    await Promise.all(list.map(async d => {
      try {
        const r = await api('/api/hmi/doc?kind=display&name=' + encodeURIComponent(d.name));
        meta.set(d.name, { title: H.L(r.doc, 'title') || d.name, area: String(r.doc.area || '').trim(), order: +r.doc.order || 0, home: !!r.doc.home, objects: objectsOf(r.doc) });
      } catch { /* not readable: no tab */ }
    }));
    renderBar();
  }
  const byOrder = (a, b) => a[1].order - b[1].order || a[1].title.localeCompare(b[1].title, I18n.lang, { numeric: true });
  function areas() {
    const m = new Map();
    for (const [n, d] of [...meta].sort(byOrder)) { if (!d.area) continue; if (!m.has(d.area)) m.set(d.area, []); m.get(d.area).push(n); }
    return m;
  }
  function homeName() {
    const h = [...meta].find(([, d]) => d.home); if (h) return h[0];
    const a = areas(); if (a.size) return [...a.values()][0][0];
    return [...meta].sort(byOrder)[0]?.[0];
  }
  // Highest-priority alarm among the objects (1 = highest), and whether one is unacked.
  function alarmOf(names) {
    let prio = 0, unacked = false;
    for (const n of names) for (const o of meta.get(n)?.objects || []) for (const a of alarmsByObj.get(o) || []) {
      const p = +(a.priority ?? a.prio) || 4; if (!prio || p < prio) prio = p; if (a.unacked || /unacked/.test(a.phase || '')) unacked = true;
    }
    return { prio, unacked };
  }
  const PRIO = { 1: '#d4202a', 2: '#e8780c', 3: '#e6c700', 4: '#2f6fb5' };
  window.FerrumNav = { meta, alarmOf, PRIO };
  const marked = []; // [button, displays]
  function mark(btn, names) {
    marked.push([btn, names]); remark(btn, names);
  }
  function remark(btn, names) {
    const { prio, unacked } = alarmOf(names);
    btn.classList.toggle('alarm', !!prio); btn.classList.toggle('unacked', unacked);
    if (prio) btn.style.setProperty('--pc', PRIO[prio] || PRIO[1]);
  }

  // ---------------------------------------------------------------- history
  const hist = [], fwd = [];
  let moving = false;
  const origOpen = window.open;
  window.open = async function (name, version) {
    if (!moving && docName && name !== docName) { hist.push(docName); fwd.length = 0; }
    moving = false;
    const r = await origOpen.call(this, name, version);
    renderBar(); return r;
  };
  function back() { if (!hist.length) return; fwd.push(docName); moving = true; window.open(hist.pop()); }
  function forward() { if (!fwd.length) return; hist.push(docName); moving = true; const n = fwd.pop(); window.open(n).then(() => { /* open pushed nothing */ }); }
  function home() { const n = homeName(); if (n && n !== docName) window.open(n); }

  // ---------------------------------------------------------------- tab bar
  const bar = mk('div', { class: 'navbar', id: 'navbar' });
  $('.wrap').before(bar);
  let pickedArea = null;
  function renderBar() {
    bar.textContent = ''; marked.length = 0;
    const a = areas();
    const curArea = meta.get(docName)?.area || '';
    const shown = pickedArea && a.has(pickedArea) ? pickedArea : curArea;
    const nav = (txt, key, fn, dis) => mk('button', { class: 'nav', title: T(key), onclick: fn, disabled: dis }, txt);
    const row1 = mk('div', { class: 'row' },
      nav('◀', 'hmi.nav.back', back, !hist.length), nav('▶', 'hmi.nav.forward', forward, !fwd.length), nav('⌂', 'hmi.nav.home', home, !homeName()),
      a.size ? mk('span', { class: 'sep' }) : null);
    for (const [area, names] of a) {
      const b = mk('button', { class: area === shown ? 'on' : '', onclick: () => { pickedArea = area; if (!names.includes(docName)) window.open(names[0]); else renderBar(); } }, area);
      mark(b, names); row1.append(b);
    }
    bar.append(row1);
    if (shown && a.has(shown)) {
      const row2 = mk('div', { class: 'row row2' });
      for (const n of a.get(shown)) { const b = mk('button', { class: n === docName ? 'on' : '', onclick: () => window.open(n) }, meta.get(n).title); mark(b, [n]); row2.append(b); }
      bar.append(row2);
    }
    pickedArea = null;
    FerrumLayout.marks();
  }
  const origSetAlarms = window.setAlarms;
  // Only the marks: rebuilding the tabs on every alarm would swallow clicks.
  window.setAlarms = function (...args) { origSetAlarms.apply(this, args); for (const m of marked) remark(...m); FerrumLayout.marks(); };

  // ---------------------------------------------------------------- popups
  async function openPopup(a, ev) {
    const name = a.target, key = 'popup:' + name + '/' + (a.object || '');
    if (openFps.has(key)) { openFps.get(key).node.style.zIndex = 11 + openFps.size; return; }
    let pdoc;
    try { pdoc = (await api('/api/hmi/doc?kind=display&name=' + encodeURIComponent(name))).doc; pdoc = H.forObject(pdoc, a.object); } catch (e) { toast(T('hmi.load_failed', { msg: e.message })); return; }
    const c = $('#canvas'), cr = c.getBoundingClientRect();
    // Real size, smaller if it does not fit in the canvas.
    const s = Math.min(1, (cr.width - 40) / pdoc.width, (cr.height - 80) / pdoc.height);
    const w = Math.round(pdoc.width * s), hh = Math.round(pdoc.height * s);
    const node = mk('div', { class: 'fp hmi-popup' });
    const x0 = mk('button', { title: T('common.close') }, '✕');
    const head = mk('div', { class: 'fp-head' }, mk('b', {}, a.title ? H.L(a, 'title') : (H.L(pdoc, 'title') || name) + (a.object ? ' · ' + a.object : '')), x0);
    const svg = document.createElementNS(H.NS, 'svg'); svg.style.width = w + 'px'; svg.style.height = hh + 'px';
    const body = mk('div', { class: 'pop-body' }, svg);
    node.append(head, body); c.appendChild(node);
    const pview = H.renderDisplay(svg, pdoc, ctx);
    svg.setAttribute('viewBox', `0 0 ${pdoc.width} ${pdoc.height}`);
    const px = a.x !== undefined ? a.x : (cr.width - w) / 2, py = a.y !== undefined ? a.y : Math.max(10, (cr.height - hh) / 2 - 20);
    node.style.left = Math.max(10, Math.min(cr.width - w - 10, px)) + 'px'; node.style.top = Math.max(10, py) + 'px';
    node.style.zIndex = 11 + openFps.size;
    const close = () => { pview.release?.(); node.remove(); openFps.delete(key); };
    openFps.set(key, { node, view: { update: () => pview.redrawAll() } });
    x0.onclick = close;
    svg.addEventListener('click', ev2 => {
      ev2.stopPropagation();
      const g = ev2.target.closest('.hmi-el'); if (!g || g.classList.contains('hmi-disabled')) return;
      const e = pdoc.elements.find(x => x.id === g.dataset.id); if (!e) return;
      if (e.action?.type === 'close') close();
      else if (e.type === 'button' || e.action?.type) runAction(e, ev2);
      else if ((e.type === 'symbol' || e.type === 'card') && e.object) openFaceplate(e.object, e.faceplate, ev2);
    });
    let drag = null;
    head.addEventListener('pointerdown', ev2 => { if (ev2.target === x0) return; drag = { x: ev2.clientX - node.offsetLeft, y: ev2.clientY - node.offsetTop }; head.setPointerCapture(ev2.pointerId); node.style.zIndex = 11 + openFps.size; });
    head.addEventListener('pointermove', ev2 => { if (drag) { node.style.left = (ev2.clientX - drag.x) + 'px'; node.style.top = (ev2.clientY - drag.y) + 'px'; } });
    head.addEventListener('pointerup', () => { drag = null; });
    void ev;
  }

  // ---------------------------------------------------------------- actions
  const origRun = window.runAction;
  window.runAction = function (e, ev) {
    const a = e.action || {};
    if (FerrumLayout.run(a)) return;
    if (a.type === 'popup' && a.target) return openPopup(a, ev);
    if (a.type === 'back') return back();
    if (a.type === 'forward') return forward();
    if (a.type === 'home') return home();
    if (a.type === 'close') return;
    return origRun.call(this, e, ev);
  };

  // The viewer loads its list in start(); build the index once it is there.
  const t0 = setInterval(() => { if (docs.length) { clearInterval(t0); loadIndex(); } }, 300);
  renderBar();
})();
