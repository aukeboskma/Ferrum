// The parts that every alarm screen is made of: window.SkipperAlarmVisuals. Load after
// /alarms.js. They are used by the banner (/alarm-line.js) and the alarm page (/alarms), and
// can be put on any process display as the elements `alarm_line`, `alarm_list` and
// `alarm_areas` (see docs/alarms.md).
//
//   line(el, o)   one row with the newest alarm, stepping, acknowledging and the pop-up
//   list(el, o)   the alarms as a table in the colours of their priority
//   tree(el, o)   the areas of the plant model, with a mark where alarms are active
//   popup(o)      window "Active alarms" over the screen
//
// `o.object` limits a part to one area or object and everything below it. The parts keep
// themselves up to date and return { update(), destroy() }.
(() => {
  'use strict';
  const A = window.SkipperAlarms; // not in the display editor: that draws examples
  const NS = 'http://www.w3.org/2000/svg';
  const TYPES = ['alarm_areas', 'alarm_line', 'alarm_list'];
  const mk = A?.mk;
  if (A) document.head.append(mk('style', {}, `
  .av { box-sizing:border-box; font:13px/1.4 system-ui, -apple-system, "Segoe UI", sans-serif; color:var(--text, #1d2329); }
  .av [hidden] { display:none !important; }
  /* On a display: the light colours of the displays, whatever the browser prefers. */
  .av-el { --panel:#fff; --line:#c4c9ce; --text:#1d2329; --muted:#5c6670; --bg:#f4f5f7; --accent:#2457c5; color-scheme:light; background:var(--panel); border:1px solid var(--line); overflow:hidden; display:flex; flex-direction:column; }
  @keyframes av-blink { 50% { opacity:.25; } }
  .av-blink { animation:av-blink 1s steps(1) infinite; }

  .av-line { display:flex; align-items:center; gap:8px; padding:4px 10px; background:var(--panel, #fff); height:100%; }
  .av-counts { display:flex; gap:4px; flex:none; }
  .av-counts a { text-decoration:none; }
  .av-counts .zero { opacity:.3; }
  .av-cur { flex:1; min-width:0; display:flex; align-items:center; gap:12px; min-height:28px; padding:0 10px; border-radius:4px; background:color-mix(in srgb, var(--pc, #8a949e) 22%, var(--panel, #fff)); border-left:8px solid var(--pc, transparent); }
  .av-cur > * { white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
  .av-cur.unacked { background:var(--pc); color:var(--pi); font-weight:600; }
  .av-cur.unacked::before { content:''; flex:none; width:10px; height:10px; border-radius:50%; background:var(--pi); animation:av-blink 1s steps(1) infinite; }
  .av-cur.none { color:var(--muted, #66707a); }
  .av-cur.lost { --pc:#c040c0; font-weight:600; }
  .av-cur .msg { flex:1; }
  .av-cur .sec { font-weight:400; }
  .av-cur a { color:inherit; }
  .av-step { display:flex; align-items:center; gap:2px; flex:none; font-variant-numeric:tabular-nums; }
  .av-step .fa-btn { padding:3px 7px; }
  .av-line > .fa-btn { padding:4px 10px; flex:none; }
  @media (max-width: 800px) { .al .av-line { flex-wrap:wrap; } .al .av-cur { order:-1; flex-basis:100%; } .al .av-cur .sec { display:none; } }

  .av-list { flex:1; min-height:0; }
  .av-foot { flex:none; display:flex; gap:12px; align-items:center; padding:5px 10px; border-top:1px solid var(--line, #dde1e6); color:var(--muted, #66707a); font-size:12px; }
  .av-foot .grow { flex:1; }

  .av-tree { overflow:auto; padding:8px; }
  .av-kids { margin-left:13px; padding-left:11px; border-left:2px solid var(--line, #dde1e6); }
  .av-node { display:flex; align-items:center; margin:3px 0; }
  .av-node > button { font:inherit; color:inherit; background:none; border:0; cursor:pointer; }
  .av-node .tw { width:18px; padding:0; color:var(--muted, #66707a); flex:none; }
  .av-node .nm { flex:1; min-width:0; display:flex; align-items:center; gap:8px; text-align:left; padding:5px 9px; border:1px solid var(--line, #dde1e6); border-radius:4px; background:var(--bg, #f4f5f7); }
  .av-node .nm > span:first-child { flex:1; min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .av-node .nm:hover { border-color:currentColor; }
  .av-node.sel > .nm { border-color:var(--accent, #2457c5); box-shadow:inset 4px 0 var(--accent, #2457c5); font-weight:600; }

  .av-pop { position:fixed; z-index:40; display:flex; flex-direction:column; width:min(1100px, 94vw); height:min(440px, 70vh); min-width:360px; min-height:200px; resize:both; overflow:hidden; background:var(--panel, #fff); border:1px solid var(--line, #dde1e6); border-radius:8px; box-shadow:0 12px 32px rgba(0,0,0,.35); }
  .av-title { flex:none; display:flex; align-items:center; gap:10px; padding:7px 10px; cursor:move; user-select:none; border-bottom:1px solid var(--line, #dde1e6); }
  .av-title b { flex:1; }
  .av-title a { color:inherit; text-decoration:none; padding:3px 10px; }
  `));

  const scope = o => o.object ? A.below([o.object]) : () => true;
  const page = (o, q) => { const p = new URLSearchParams(q || {}); if (o.object) p.set('object', o.object); return '/alarms' + (p.size ? '?' + p : ''); };
  // In a screen with a fixed menu the alarm page opens in the middle.
  const go = ev => { if (ev.ctrlKey || ev.metaKey || ev.shiftKey) return; if (window.SkipperLayout?.show(ev.currentTarget.getAttribute('href'))) ev.preventDefault(); };
  const openObject = () => window.onAlarmObject && ((object, row) => window.onAlarmObject(object, row));

  // ---------------------------------------------------------------- line
  // o.ack, o.counts: false leaves that part out.
  function line(el, o = {}) {
    const within = scope(o), id = a => a.tag + '\n' + a.alarm;
    const counts = mk('span', { class: 'av-counts' }), cur = mk('div', { class: 'av-cur', role: 'status', 'aria-live': 'polite' }), pos = mk('span');
    let index = 0, pinned = null, pinTimer = 0, shown = '', l = [];
    const step = mk('span', { class: 'av-step' }, mk('button', { class: 'fa-btn', title: T('alarm.previous'), onclick: () => move(-1) }, '▲'), pos, mk('button', { class: 'fa-btn', title: T('alarm.next'), onclick: () => move(1) }, '▼'));
    // The alarm that the button was drawn for, not one that came in just before the click.
    const ackBtn = mk('button', { class: 'fa-btn', onclick: () => { if (ackBtn.alarm) A.ack([ackBtn.alarm]); } }, T('alarm.ack'));
    const root = mk('div', { class: 'av av-line' }, o.counts === false ? null : counts, cur, ackBtn, step, mk('button', { class: 'fa-btn', onclick: () => popup({ ...o, under: root }) }, T('alarm.list') + ' ▾'));
    el.append(root);

    function move(d) {
      if (!l.length) return;
      index = (index + d + l.length) % l.length; pinned = id(l[index]);
      // Back to the newest alarm when nobody steps any more.
      clearTimeout(pinTimer); pinTimer = setTimeout(() => { pinned = null; draw(); }, 30000);
      draw();
    }
    function draw() {
      l = A.latest().filter(within);
      index = pinned ? l.findIndex(a => id(a) === pinned) : 0;
      if (index < 0) { index = 0; pinned = null; }
      const a = l[index], open = openObject();
      pos.textContent = l.length ? `${index + 1}/${l.length}` : '0';
      step.hidden = l.length < 2;
      ackBtn.hidden = o.ack === false || !A.can.ack || !a || !A.unacked(a) || !A.mine(a) || !A.connected; ackBtn.alarm = a;
      // Redraw the text only when it differs, so a click or a selection survives.
      const now = JSON.stringify([A.connected, A.ready, a, a && A.color(a.priority)]);
      if (now !== shown) {
        shown = now;
        cur.className = 'av-cur' + (!A.connected ? (A.ready ? ' lost' : ' none') : !a ? ' none' : A.unacked(a) ? ' unacked' : '');
        for (const [k, v] of [['--pc', c => c], ['--pi', A.ink]]) if (a && A.connected) cur.style.setProperty(k, v(A.color(a.priority))); else cur.style.removeProperty(k);
        if (!A.connected) cur.replaceChildren(T(A.ready ? 'alarm.no_connection' : 'common.loading'));
        else if (!a) cur.replaceChildren(T('alarm.none'));
        else cur.replaceChildren(
          mk('span', { title: I18n.dateTime(a.raised_at) }, A.when(a.raised_at)),
          open ? mk('a', { href: '#', onclick: ev => { ev.preventDefault(); open(a.object, a); } }, a.object) : mk('span', {}, a.object),
          mk('span', { class: 'msg', title: a.tag }, a.count > 1 ? `${a.count}× ` : '', I18n.text(a, 'message') || a.alarm),
          mk('span', { class: 'sec' }, A.phase(a)), mk('span', { class: 'sec', title: (a.path || []).join(' / ') }, a.area || ''));
      }
      const n = A.classes.map(() => 0), u = A.classes.map(() => 0);
      for (const x of l) { const c = A.classOf(x.priority) - 1; n[c]++; if (A.unacked(x)) u[c]++; }
      const sig = JSON.stringify([n, u, A.classes]);
      if (counts.dataset.sig !== sig) {
        counts.dataset.sig = sig;
        counts.replaceChildren(...n.map((c, i) => mk('a', { class: `fa-prio fa-p${i + 1}${c ? '' : ' zero'}`, href: page(o, { class: i + 1 }), onclick: go, title: T('alarm.prio_count', { prio: A.className(i + 1), count: c, unacked: u[i] }) }, String(c))));
      }
    }
    const stop = A.onChange(draw); draw();
    return { update: draw, destroy: () => { stop(); clearTimeout(pinTimer); root.remove(); } };
  }

  // ---------------------------------------------------------------- list
  // o.show: 'unacked' for only those; o.columns: 'short'; o.ack: false without buttons;
  // o.shelve: false without the button to shelve;
  // o.colored: false; o.foot: false without the row with the counts.
  const COLUMNS = { full: ['time', 'state', 'prio', 'area', 'object', 'message', 'operator', 'waited'], short: ['time', 'prio', 'object', 'message'], normal: ['time', 'state', 'prio', 'area', 'object', 'message'] };
  function list(el, o = {}) {
    const box = mk('div', { class: 'av-list' }), text = mk('span', { class: 'grow' });
    const all = mk('button', { class: 'fa-btn', onclick: () => A.ack(table.rows()) });
    const foot = mk('div', { class: 'av av-foot' }, text, all);
    el.append(box, ...(o.foot === false ? [] : [foot]));
    const own = scope(o), base = a => own(a) && (o.show !== 'unacked' || A.unacked(a));
    let place = () => true, table = null;
    const update = t => {
      const rows = t.rows(), u = rows.filter(A.unacked).length;
      text.textContent = T('alarm.count_text', { count: rows.length, unacked: u });
      all.hidden = o.ack === false || !A.can.ack || !A.connected; const may = rows.filter(a => A.unacked(a) && A.mine(a)).length; all.disabled = !may; all.textContent = T('alarm.ack_shown', { count: may });
    };
    table = A.list(box, { columns: COLUMNS[o.columns] || COLUMNS.normal, colored: o.colored !== false, actions: o.ack !== false, shelve: o.shelve, filter: a => base(a) && place(a), onObject: openObject(), onUpdate: update });
    update(table);
    return {
      update: table.update,
      destroy: () => { table.destroy(); box.remove(); foot.remove(); },
      /** Only this area; '' for all. Used by the area tree on the same display. */
      place: name => { place = name ? A.below([name]) : () => true; table.setFilter(a => base(a) && place(a)); },
    };
  }

  // ---------------------------------------------------------------- pop-up
  let open = null;
  function popup(o = {}) {
    open?.close();
    const link = mk('a', { class: 'fa-btn', href: page(o), onclick: ev => { go(ev); if (ev.defaultPrevented) close(); } }, T('alarm.full_list'));
    const title = mk('div', { class: 'av-title' }, mk('b', {}, T('alarm.active_title') + (o.object ? ` · ${o.object}` : '')), link, mk('button', { class: 'fa-btn', title: T('common.close'), onclick: () => close() }, '✕'));
    const body = mk('div', { style: 'flex:1;min-height:0;display:flex;flex-direction:column' });
    const box = mk('div', { class: 'av av-pop', role: 'dialog', 'aria-label': T('alarm.active_title') }, title, body);
    document.body.append(box);
    box.style.left = Math.max(8, (innerWidth - box.offsetWidth) / 2) + 'px'; 
    // Below the alarm line, so that one stays in view; above it when the line is at the bottom.
    const at = o.under?.getBoundingClientRect(), below = at ? at.bottom + 6 : 110;
    box.style.top = Math.max(8, below + box.offsetHeight < innerHeight ? below : at ? at.top - box.offsetHeight - 6 : 8) + 'px';
    const view = list(body, { object: o.object, ack: o.ack });
    const esc = ev => { if (ev.key === 'Escape' && !document.querySelector('dialog[open]')) close(); };
    function close() { view.destroy(); box.remove(); document.removeEventListener('keydown', esc); open = null; }
    document.addEventListener('keydown', esc);
    let drag = null;
    title.addEventListener('pointerdown', ev => { if (ev.target.closest('a, button')) return; drag = [ev.clientX - box.offsetLeft, ev.clientY - box.offsetTop]; title.setPointerCapture(ev.pointerId); });
    title.addEventListener('pointermove', ev => { if (!drag) return; box.style.left = Math.min(innerWidth - 60, Math.max(60 - box.offsetWidth, ev.clientX - drag[0])) + 'px'; box.style.top = Math.min(innerHeight - 40, Math.max(0, ev.clientY - drag[1])) + 'px'; });
    title.addEventListener('pointerup', () => { drag = null; });
    open = { close };
    return open;
  }

  // ---------------------------------------------------------------- area tree
  // The levels that say where something is; units and what is below them are not places.
  const PLACES = ['enterprise', 'site', 'area', 'process_cell'];
  let loading = null;
  const load = () => loading ||= fetch('/api/objects').then(r => { if (!r.ok) throw new Error(r.status); return r.json(); }).then(l => new Map(l.map(x => [x.name, x]))).catch(e => { loading = null; throw e; });

  // o.objects: Map of the objects when the screen has it; o.selected; o.onSelect(name);
  // o.items(): the alarms to count.
  function tree(el, o = {}) {
    const root = mk('div', { class: 'av av-tree' }), nodes = new Map(), closed = new Set();
    const items = o.items || (() => A.active());
    let selected = o.selected || o.object || '', objects = o.objects, kids = new Map(), frame = 0;
    el.append(root);
    function build() {
      kids = new Map(); let n = 0;
      for (const x of objects.values()) {
        if (!PLACES.includes(x.level)) continue;
        // Nearest place above it: a level in between that is no place does not hide it.
        let p = objects.get(x.parent); for (let i = 0; p && !PLACES.includes(p.level) && i < 32; i++) p = objects.get(p.parent);
        const k = p?.name || ''; if (!kids.has(k)) kids.set(k, []); kids.get(k).push(x.name); n++;
      }
      for (const l of kids.values()) l.sort(I18n.compare);
      if (n > 40) for (const k of kids.keys()) if (k && !kids.get('')?.includes(k)) closed.add(k);
      let s = objects.get(selected); for (let i = 0; s && i < 32; i++) { s = objects.get(s.parent); if (s) closed.delete(s.name); }
    }
    const node = (name, label, more) => {
      const mark = mk('span', { hidden: true });
      const tw = more ? mk('button', { class: 'tw', 'aria-label': label, onclick: () => { closed.has(name) ? closed.delete(name) : closed.add(name); draw(); } }, closed.has(name) ? '▸' : '▾') : null;
      const n = mk('div', { class: 'av-node' }, tw, mk('button', { class: 'nm', title: label, onclick: () => choose(name) }, mk('span', {}, label), mark));
      nodes.set(name, { n, mark });
      return n;
    };
    function draw() {
      nodes.clear();
      const branch = (p, depth) => (kids.get(p) || []).map(k => {
        const d = I18n.text(objects.get(k), 'description'), more = kids.has(k) && depth < 32;
        return mk('div', {}, node(k, d && d !== k ? `${k} · ${d}` : k, more), more && !closed.has(k) ? mk('div', { class: 'av-kids' }, branch(k, depth + 1)) : null);
      });
      const top = root.scrollTop;
      root.replaceChildren(node(o.object || '', o.object || T('alarm.everything'), false), mk('div', { class: 'av-kids' }, branch(o.object || '', 0)));
      root.scrollTop = top; marks();
    }
    // Only the marks change with the alarms, so a click is never lost.
    function marks() {
      frame = 0;
      const count = new Map(), add = (k, a) => { const c = count.get(k) || { n: 0, prio: 999, unacked: false }; c.n++; c.prio = Math.min(c.prio, a.priority); c.unacked ||= A.unacked(a); count.set(k, c); };
      for (const a of items()) { add('', a); for (const k of new Set([a.object, ...(a.path || [])])) if (nodes.has(k)) add(k, a); }
      for (const [name, x] of nodes) {
        const c = count.get(name);
        x.mark.hidden = !c;
        if (c) { x.mark.className = 'fa-prio fa-p' + A.classOf(c.prio) + (c.unacked ? ' av-blink' : ''); x.mark.textContent = c.n; }
        x.n.classList.toggle('sel', name === selected);
      }
    }
    function choose(name) { selected = name; marks(); o.onSelect?.(name); }
    const later = () => { if (nodes.size) frame ||= requestAnimationFrame(marks); };
    const stop = A.onChange(later);
    const begin = () => { build(); draw(); };
    if (objects) begin(); else load().then(m => { objects = m; begin(); }).catch(e => { root.textContent = T('common.error', { msg: e.message }); });
    return { update: later, select: name => { selected = name; marks(); }, destroy: () => { stop(); cancelAnimationFrame(frame); root.remove(); } };
  }

  // ---------------------------------------------------------------- elements of a display
  const MAKE = { alarm_line: line, alarm_list: list, alarm_areas: tree };
  const drawn = new WeakMap(); // drawing context -> element id -> { key, e, svgBox, div, view }
  const lines = new Set();     // alarm lines without a limit, for the banner
  const watchers = new Set();
  const told = () => watchers.forEach(f => f());

  function svgElement(e, g, ctx) {
    const w = e.w || 600, h = e.h || 200;
    if (ctx.editor || !A) return example(e, g, w, h);
    if (!drawn.has(ctx)) drawn.set(ctx, new Map());
    const own = drawn.get(ctx), key = JSON.stringify(e);
    let it = own.get(e.id);
    if (!it || it.key !== key || !it.div.isConnected) {
      for (const [id, x] of own) if (x === it || !x.div.isConnected) { x.view.destroy(); x.gone?.(); own.delete(id); }
      const zoom = Math.max(6, e.size || 13) / 13;
      const inner = mk('div', { class: 'av av-el', style: `zoom:${zoom};width:${w / zoom}px;height:${h / zoom}px` });
      const div = mk('div', { style: `width:${w}px;height:${h}px` }, inner);
      // Not for the display: that would move or zoom it instead.
      for (const t of ['pointerdown', 'wheel']) div.addEventListener(t, ev => ev.stopPropagation(), { passive: true });
      it = { key, e, div }; own.set(e.id, it);
      const o = { object: e.object, ack: e.ack, counts: e.counts, show: e.show, columns: e.columns, colored: e.colored, shelve: e.shelve === true };
      if (e.type === 'alarm_areas') { o.objects = ctx.objects; o.onSelect = name => { const svg = div.closest('svg'); for (const x of own.values()) if (x.e.type === 'alarm_list' && x.e.follow !== false && x.div.closest('svg') === svg) x.view.place(name); }; }
      it.view = MAKE[e.type](inner, o);
      if (e.type === 'alarm_line' && !e.object) {
        lines.add(div);
        // Also tells when the display is closed or its layer is switched off.
        const seen = new ResizeObserver(told); seen.observe(div);
        it.gone = () => { seen.disconnect(); lines.delete(div); told(); };
      }
    }
    const fo = document.createElementNS(NS, 'foreignObject');
    fo.setAttribute('width', w); fo.setAttribute('height', h);
    fo.append(it.div); g.append(fo);
  }
  // Drawn once, it keeps itself up to date: drawing again would lose the scroll position.
  function keeps(e, ctx) {
    return TYPES.includes(e.type) && !ctx.editor && !e.anim?.length && !e.visibleWhen?.length && !ctx.groups?.[e.group]?.visibleWhen?.length;
  }

  // In the editor: what it will look like, without alarms.
  function example(e, g, w, h) {
    const s = e.size || 13, row = s * 2.3;
    const add = (name, attrs, text) => { const n = document.createElementNS(NS, name); for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v); if (text) n.textContent = text; g.append(n); };
    const rect = (x, y, ww, hh, fill, more) => { if (ww > 0 && hh > 0) add('rect', { x, y, width: ww, height: hh, fill, ...more }); };
    const text = (x, y, t, fill = '#1d2329') => add('text', { x, y: y + s * .36, 'font-size': s, fill, 'font-family': 'system-ui, sans-serif' }, t);
    rect(0, 0, w, h, '#fff', { stroke: '#9aa3ad' });
    const what = T('hmie.alarm.' + e.type) + (e.object ? ` · ${e.object}` : '');
    if (e.type === 'alarm_line') { rect(4, 4, w - 8, h - 8, '#d4202a', { rx: 4 }); text(14, h / 2, what, '#fff'); return; }
    text(10, row / 2, what, '#5c6670');
    if (e.type === 'alarm_areas') { for (let i = 0, y = row; y + row < h && i < 5; i++, y += row * 1.15) rect(10 + (i ? 18 : 0) + (i > 2 ? 18 : 0), y, w - 20 - (i ? 18 : 0) - (i > 2 ? 18 : 0), row, '#f4f5f7', { stroke: '#c4c9ce', rx: 4 }); return; }
    const colors = e.colored === false ? ['#fff'] : ['#d4202a', '#e8780c', '#f8dcc0'];
    for (let i = 0, y = row; y + row < h && i < 3; i++, y += row) rect(1, y, w - 2, row - 1, colors[i % colors.length], { stroke: '#e3e6e9' });
  }

  window.SkipperAlarmVisuals = {
    line, list, tree, popup, svgElement, keeps,
    /** Is there an alarm line of the whole plant on the screen? `fn` is called after a change. */
    hasLine: () => [...lines].some(d => d.getClientRects().length > 0),
    onLine: fn => { watchers.add(fn); },
  };
})();
