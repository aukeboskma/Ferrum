// Screen layout: fixed areas (menu, submenu) around the process displays. The areas are
// ordinary displays that stay where they are; only the middle changes, also for the alarm
// and trend screens. Set up on /hmi/layout, see docs/screen-layout.md.
//
// Loaded by the viewer (/hmi), before its own script, and by the editor for `middle()`.
// Uses the globals of the viewer (api, ctx, docName, doc, open, runAction, ...) only once
// it runs. Without a released default layout nothing changes in the viewer.
'use strict';
window.SkipperLayout = (() => {
  const SIDES = ['top', 'bottom', 'left', 'right'];
  const PAGE = /^\/(alarms|trend)?(\?|$)/; // screens that fit in the middle
  const DESIGN = { width: 1920, height: 1000 };
  const across = side => side === 'left' || side === 'right';

  const get = async path => { const r = await fetch(path); if (!r.ok) throw new Error(await r.text() || r.status); return r.json(); };
  const load1 = (kind, name, latest) => get(`/api/hmi/doc?kind=${kind}&name=${encodeURIComponent(name)}${latest ? '&version=latest' : ''}`).then(r => r.doc);

  // The layout that operators get: the released one marked as default.
  async function standard(docs) {
    for (const d of docs.filter(d => d.kind === 'layout' && d.released)) {
      const l = await load1('layout', d.name).catch(() => null);
      if (l?.default) return l;
    }
    return null;
  }
  // Room for the displays, and the size of one area, in pixels of the layout.
  const taken = (l, sides) => (l.areas || []).filter(a => sides.includes(a.id)).reduce((n, a) => n + (+a.size || 0), 0);
  const middle = l => l ? { width: l.width - taken(l, ['left', 'right']), height: l.height - taken(l, ['top', 'bottom']) } : { width: 1920, height: 1080 };
  const areaSize = (l, a) => across(a.id) ? { width: a.size, height: middle(l).height } : { width: l.width, height: a.size };

  // ---------------------------------------------------------------- viewer
  let layout = null, box = null, frame = null;
  const regions = [];        // { area, svg, name, doc, view, marks, ctx }
  const menus = new Map();   // name -> document, null if it cannot be read

  const svgEl = (name, attrs, parent) => { const n = document.createElementNS(window.SkipperHMI.NS, name); for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v); parent?.append(n); return n; };

  // Reads the layout and its menus. Returns the documents without those menus, so that a
  // menu is not offered as a process display.
  async function load(docs) {
    const q = new URLSearchParams(location.search), want = q.get('layout');
    // A pane of a workstation has its own choice: `menu` is a layout, empty for none. A pane
    // that keeps its display has no menu either.
    const pane = JSON.parse(window.frameElement?.dataset.pane || '{}');
    if (!want && (pane.tabs === false || pane.menu === '')) return docs;
    const draft = !!want && info.can_engineer;
    try {
      layout = want ? await load1('layout', want, draft) : null;
      // A chosen layout that is gone: the standard one.
      if (!layout && pane.menu) layout = await load1('layout', pane.menu).catch(() => null);
      layout ||= await standard(docs);
      if (!layout) return docs;
      const names = new Set(layout.areas.flatMap(a => [a.display, ...(a.by_area || []).map(r => r.display)]).filter(Boolean));
      // Also the submenus that a button of a menu puts in an area.
      for (const n of names) {
        const d = await load1('display', n, draft).catch(() => null);
        menus.set(n, d);
        for (const e of d?.elements || []) if (e.action?.type === 'area' && e.action.target) names.add(e.action.target);
      }
      build();
      return docs.filter(d => d.kind !== 'display' || !menus.has(d.name));
    } catch (e) { console.warn('layout:', e); layout = null; return docs; }
  }

  function build() {
    document.head.append(Object.assign(document.createElement('style'), { textContent: `
      .lay { flex:1; min-width:0; min-height:0; display:grid; }
      .lay > .canvas { grid-area:mid; min-width:0; min-height:0; }
      .lay-area { background:#2b3138; overflow:hidden; min-width:0; min-height:0; }
      .lay-area svg { display:block; width:100%; height:100%; user-select:none; }
      .lay-page { position:absolute; inset:0; width:100%; height:100%; border:0; z-index:5; background:var(--bg); }
      ${layout.sidebar ? '' : '.wrap > aside { display:none; }'}` }));
    const canvas = document.getElementById('canvas');
    box = Object.assign(document.createElement('div'), { className: 'lay' });
    canvas.replaceWith(box); box.append(canvas);
    box.style.gridTemplateAreas = '"top top top" "left mid right" "bottom bottom bottom"';
    for (const area of layout.areas) {
      const div = Object.assign(document.createElement('div'), { className: 'lay-area' });
      div.style.gridArea = area.id; div.dataset.area = area.id;
      const r = { area, div, svg: svgEl('svg', {}, div), name: null };
      r.svg.addEventListener('click', ev => click(r, ev));
      regions.push(r); box.append(div);
      put(r, area.display || null);
    }
    // The tabs of Skipper stay as long as a menu is missing.
    const complete = regions.every(r => !r.area.display || r.doc), hide = [];
    if (regions.length && complete) hide.push('#navbar');
    // Without the fixed alarm line; it also comes back when a menu is missing, as that may hold the other one.
    if (layout.alarm_line === false && complete) hide.push('#alarm-line');
    if (hide.length) document.head.append(Object.assign(document.createElement('style'), { textContent: `${hide} { display:none !important; }` }));
    new ResizeObserver(size).observe(box); size();
    setInterval(clock, 1000);
    document.addEventListener('click', links);
  }

  // The areas keep their share of the screen, so what is drawn in them fits at any resolution.
  function size() {
    const s = Math.min(box.clientWidth / layout.width, box.clientHeight / layout.height);
    const px = side => { const a = layout.areas.find(x => x.id === side); return a ? Math.round(a.size * s) + 'px' : '0'; };
    box.style.gridTemplateRows = `${px('top')} minmax(0,1fr) ${px('bottom')}`;
    box.style.gridTemplateColumns = `${px('left')} minmax(0,1fr) ${px('right')}`;
  }

  function put(r, name) {
    if (name === r.name) return;
    const d = name ? menus.get(name) : null;
    r.view?.release?.();
    r.name = name; r.doc = d ? JSON.parse(JSON.stringify(d)) : null; r.view = null; r.svg.textContent = '';
    r.div.style.background = window.SkipperTheme.css(d?.background || '');
    if (!d) return;
    r.live = r.doc.elements.filter(e => e.type === 'text' && /\{(time|date|display)\}/.test(H.L(e, 'text')));
    for (const e of r.live) { e.template = H.L(e, 'text'); delete e.text_i18n; }
    // An own context: drawing keeps settings of the display in it.
    r.ctx = Object.create(ctx, { layerVisible: { value: l => l.visible !== false } });
    fill(r);
    r.view = H.renderDisplay(r.svg, r.doc, r.ctx);
    r.marks = svgEl('g', { 'pointer-events': 'none' }, r.svg);
    marks();
  }

  // {time}, {date} and {display} in the texts of an area. Returns the elements that changed.
  function fill(r) {
    const now = new Date(), out = [];
    const v = { time: I18n.time(now), date: now.toLocaleDateString(I18n.locale, { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' }), display: doc && docName ? H.L(doc, 'title') || docName : '' };
    for (const e of r.live) { const t = e.template.replace(/\{(time|date|display)\}/g, (_, k) => v[k]); if (t !== e.text) { e.text = t; out.push(e.id); } }
    return out;
  }
  function clock() { for (const r of regions) if (r.view && r.live.length) r.view.redrawIds(fill(r)); }

  // ---------------------------------------------------------------- what is open
  // Called by the viewer after a display was opened: the submenu follows its process area.
  function shown() {
    if (!layout) return;
    closePage();
    const here = String(doc?.area || '').trim();
    for (const r of regions) {
      const rules = r.area.by_area || [];
      if (rules.length && here) put(r, (rules.find(x => x.area === here) || r.area).display || null);
    }
    clock(); marks();
  }
  function click(r, ev) {
    const g = ev.target.closest('.hmi-el'); if (!g || g.classList.contains('hmi-disabled')) return;
    const e = r.doc.elements.find(x => x.id === g.dataset.id); if (!e) return;
    if (e.type === 'button' || e.action?.type) runAction(e, ev);
    else if ((e.type === 'symbol' || e.type === 'card') && e.object) openFaceplate(e.object, e.faceplate, ev);
  }
  // Click actions of the layout. True if nothing is left to do.
  function run(a) {
    if (!layout) return false;
    if (a.type === 'area') {
      const r = regions.find(x => x.area.id === (a.area || 'bottom'));
      if (r && a.target) { if (menus.has(a.target)) { put(r, a.target); marks(); } else load1('display', a.target).then(d => { menus.set(a.target, d); put(r, a.target); marks(); }).catch(e => toast(T('hmi.load_failed', { msg: e.message }))); }
      return true;
    }
    if (a.type === 'url') return show(a.target || '');
    if (a.type === 'back' && frame) { closePage(); marks(); return true; }
    if (a.type === 'home') { closePage(); marks(); }
    return false;
  }

  // ---------------------------------------------------------------- alarms and trend
  // Opens another screen of Skipper in the middle. False: the caller opens it itself.
  // `any`: also the screens that have no place in the header of Skipper (menu element).
  function show(url, any) {
    if (!layout || !(any ? /^\/(?!\/)/ : PAGE).test(url)) return false;
    closePage();
    frame = Object.assign(document.createElement('iframe'), { className: 'lay-page' });
    // Like a pane of a workstation: without its own header (/station-pane.js).
    frame.dataset.skipperPane = 'layout'; frame.dataset.pane = '{}'; frame.dataset.path = url.split('?')[0]; frame.dataset.url = url;
    const f = frame;
    f.onload = () => { // a link to a display in that screen
      const at = f.contentWindow?.location; if (f !== frame || at?.pathname !== '/hmi') return;
      const d = new URLSearchParams(at.search).get('d'); closePage(); if (d) window.open(d); else marks();
    };
    f.src = url; document.getElementById('canvas').append(f); marks();
    return true;
  }
  function closePage() { frame?.remove(); frame = null; }
  // The links in the header and the alarm line of Skipper.
  function links(ev) {
    const a = ev.target.closest?.('header nav a[href^="/"], #alarm-line a[href^="/"]');
    if (!a || a.target || ev.ctrlKey || ev.metaKey || ev.shiftKey || ev.defaultPrevented) return;
    const to = a.getAttribute('href');
    if (to === '/hmi' ? frame : show(to)) ev.preventDefault();
    if (to === '/hmi') { closePage(); marks(); }
  }

  // ---------------------------------------------------------------- marks on the buttons
  // The displays a button stands for. A button that is the only one of its area to a process
  // area stands for that whole process area (main menu), otherwise for its own display.
  function reach(r) {
    const nav = window.SkipperNav, out = [];
    const areaOf = n => nav?.meta.get(n)?.area || '';
    const under = a => [...nav?.meta || []].filter(([, d]) => d.area === a).map(([n]) => n);
    // A submenu stands for the process areas it belongs to.
    const areasOf = n => regions.flatMap(x => x.area.by_area || []).filter(x => x.display === n).map(x => x.area);
    const btns = r.doc.elements.filter(e => ['display', 'area', 'url'].includes(e.action?.type) && e.action.target);
    const count = new Map();
    for (const e of btns) if (e.action.type === 'display') { const a = areaOf(e.action.target); if (a) count.set(a, (count.get(a) || 0) + 1); }
    for (const e of btns) {
      const { type, target } = e.action;
      const names = type === 'url' ? [] : type === 'area' ? areasOf(target).flatMap(under) : count.get(areaOf(target)) === 1 ? [target, ...under(areaOf(target))] : [target];
      out.push([e, names]);
    }
    return out;
  }
  // What is open in the middle, for the menu element (hmi-menu.js).
  const now = () => frame ? { page: frame.dataset.url } : { display: typeof docName === 'undefined' ? null : docName };
  function marks() {
    window.SkipperMenu?.refresh();
    const nav = window.SkipperNav, H = window.SkipperHMI;
    for (const r of regions) {
      if (!r.view) continue;
      r.marks.textContent = '';
      const all = reach(r);
      const exact = e => e.action.type === 'display' ? !frame && e.action.target === docName : e.action.type === 'url' ? !!frame && e.action.target.split('?')[0] === frame.dataset.path : regions.some(x => x.area.id === (e.action.area || 'bottom') && x.name === e.action.target);
      const some = all.some(([e]) => e.action.type === 'display' && exact(e));
      for (const [e, names] of all) {
        if (r.view.nodes.get(e.id)?.getAttribute('display') === 'none') continue;
        const b = H.bbox(e), t = Math.max(3, Math.min(6, b.h * .1));
        if (exact(e) || !frame && !some && names.includes(docName)) {
          svgEl('rect', { x: b.x, y: b.y, width: b.w, height: b.h, rx: 4, fill: '#2457c5', 'fill-opacity': .14, stroke: '#2457c5', 'stroke-width': 1.5 }, r.marks);
          svgEl('rect', { x: b.x, y: b.y + b.h - t, width: b.w, height: t, fill: '#2457c5' }, r.marks).setAttribute('class', 'lay-on');
        }
        const al = nav?.alarmOf(names); if (!al?.prio) continue;
        const c = Math.max(4, Math.min(8, b.h * .14));
        svgEl('circle', { cx: b.x + b.w - c - 3, cy: b.y + c + 3, r: c, fill: SkipperAlarms.color(al.prio), stroke: '#fff', 'stroke-width': 1 }, r.marks).setAttribute('class', 'lay-alarm' + (al.unacked ? ' hmi-blink' : ''));
      }
    }
  }

  // New values for `tags`; without them everything is drawn again (also after alarms).
  function redraw(tags) { window.SkipperMenu?.values(tags); for (const r of regions) if (r.view) tags ? r.view.redraw(tags) : r.view.redrawAll(); }

  return { SIDES, DESIGN, standard, middle, areaSize, load, shown, run, show, now, marks, redraw };
})();
