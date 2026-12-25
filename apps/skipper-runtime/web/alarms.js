// Live alarm list for every operator screen: window.SkipperAlarms.
//
//   <script src="/i18n.js"></script><script src="/session.js"></script>
//   <script src="/alarms.js"></script>
//
//   SkipperAlarms.active()             alarms in the list, most urgent first (without shelved)
//   SkipperAlarms.shelved()            shelved alarms, first to end first
//   SkipperAlarms.onChange(fn)         fn({ objects }) after every change; returns "stop"
//   SkipperAlarms.ack(items)           acknowledge; asks first for more than one
//   SkipperAlarms.shelve(items)        dialog for reason and end time
//   SkipperAlarms.unshelve(items)
//   SkipperAlarms.shelving             is shelving switched on? can.shelve is false when not
//   SkipperAlarms.classOf(priority)    number of the priority class, 1 = most urgent; color()
//       gives its colour. The classes are set on the alarm page (/api/alarms/classes).
//   SkipperAlarms.list(el, { objects: ['WW100100'] })   table that keeps itself up to date,
//       of the objects and everything below them; returns { update(), destroy() }
//
// Rows come from /api/alarms/ws (see src/alarms/feed.rs). The table draws only the rows in
// view, so it stays fast with thousands of alarms. While the mouse is over it the rows keep
// their place: a new alarm must not move the row under the pointer just before a click.
(() => {
  'use strict';
  const ROW = 30;        // height of a table row [px]
  const HOLD_MS = 10000; // longest time that the rows keep their place

  const mk = (name, attrs, ...kids) => {
    const n = document.createElement(name);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (k === 'class') n.className = v;
      else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
      else if (v !== undefined && v !== null && v !== false) n.setAttribute(k, v === true ? '' : v);
    }
    for (const c of kids.flat()) if (c !== null && c !== undefined && c !== false) n.append(c);
    return n;
  };
  document.head.append(mk('style', {}, `
  .fa { --fa-line:var(--line, #dde1e6); --fa-panel:var(--panel, #fff); --fa-muted:var(--muted, #66707a); font-size:13px; display:flex; flex-direction:column; min-height:0; height:100%; background:var(--fa-panel); color:var(--text, #1d2329); }
  .fa-row, .fa-head { display:grid; column-gap:10px; align-items:center; padding:0 10px; }
  .fa-head { flex:none; height:28px; color:var(--fa-muted); font-size:12px; border-bottom:1px solid var(--fa-line); overflow:hidden; scrollbar-gutter:stable; }
  .fa-head button { all:unset; cursor:pointer; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
  .fa-head button:focus-visible { outline:2px solid var(--accent, #2457c5); }
  .fa-body { flex:1; overflow-y:auto; overflow-x:hidden; position:relative; min-height:0; scrollbar-gutter:stable; }
  .fa-rows { position:relative; }
  .fa-row { position:absolute; left:0; right:0; height:${ROW}px; border-bottom:1px solid var(--fa-line); }
  .fa-row > * { white-space:nowrap; overflow:hidden; text-overflow:ellipsis; min-width:0; }
  .fa-row:hover { background:color-mix(in srgb, var(--accent, #2457c5) 7%, transparent); }
  .fa-row.unacked { font-weight:600; }
  .fa-row.gone { opacity:.4; }
  .fa-row .fa-obj { color:inherit; text-decoration:none; cursor:pointer; }
  .fa-row .fa-obj:hover { text-decoration:underline; }
  .fa-row .fa-acts { display:flex; gap:4px; justify-content:flex-end; }
  .fa-muted { color:var(--fa-muted); font-weight:400; }
  .fa-prio { display:inline-block; min-width:22px; text-align:center; border-radius:4px; color:#fff; font-weight:600; font-size:12px; line-height:18px; padding:0 4px; }
  .fa-color .fa-row { background:color-mix(in srgb, var(--pc) 22%, var(--fa-panel)); border-bottom-color:var(--fa-panel); }
  .fa-color .fa-row.unacked { background:var(--pc); color:var(--pi); }
  .fa-color .fa-row.unacked .fa-muted { color:inherit; }
  .fa-color .fa-row.unacked .fa-prio { box-shadow:inset 0 0 0 1px var(--pi); }
  .fa-color .fa-row .fa-btn { color:var(--text, #1d2329); }
  .fa-color .fa-row:hover { filter:brightness(1.06); }
  .fa-btn { background:var(--fa-panel, var(--panel, #fff)); color:inherit; border:1px solid var(--fa-line, var(--line, #dde1e6)); border-radius:5px; padding:1px 8px; font:inherit; font-size:12px; font-weight:400; cursor:pointer; white-space:nowrap; }
  .fa-btn:hover:not(:disabled) { border-color:currentColor; }
  .fa-btn:disabled { opacity:.45; cursor:default; }
  .fa-btn.pri { background:var(--accent-fill, var(--accent, #2457c5)); border-color:var(--accent-fill, var(--accent, #2457c5)); color:#fff; }
  .fa-empty { padding:14px 10px; color:var(--fa-muted); }
  .fa-dlg { border:1px solid var(--line, #dde1e6); border-radius:8px; background:var(--panel, #fff); color:var(--text, #1d2329); width:440px; max-width:94vw; font:14px/1.4 system-ui, sans-serif; }
  .fa-dlg ul { margin:6px 0 10px; padding-left:18px; color:var(--muted, #66707a); font-size:13px; }
  .fa-dlg label { display:block; margin:10px 0 4px; font-size:12px; color:var(--muted, #66707a); }
  .fa-dlg textarea, .fa-dlg input, .fa-dlg select { width:100%; box-sizing:border-box; font:inherit; color:inherit; background:var(--bg, #f4f5f7); border:1px solid var(--line, #dde1e6); border-radius:6px; padding:5px 8px; }
  .fa-dlg .fa-foot { display:flex; gap:8px; justify-content:flex-end; margin-top:12px; }
  .fa-dlg .fa-foot .fa-btn { padding:6px 12px; font-size:14px; }
  .fa-err { color:var(--bad, #b42318); min-height:1.4em; margin-top:6px; }
  .fa-toast { position:fixed; bottom:16px; left:50%; transform:translateX(-50%); background:#30353b; color:#fff; padding:8px 14px; border-radius:6px; z-index:60; }
  `));

  // ---------------------------------------------------------------- priority classes
  // Highest priority, colour and name of each class; the server sends those in use.
  let classes = [[250, '#d4202a'], [500, '#e8780c'], [750, '#e6c700'], [999, '#2f6fb5']].map(([to, color]) => ({ to, color, name: '' }));
  const sheet = mk('style'); document.head.append(sheet);
  // Black or white text, whichever is easier to read on the colour.
  const ink = c => { const [r, g, b] = [1, 3, 5].map(i => parseInt(c.slice(i, i + 2), 16)); return r * .299 + g * .587 + b * .114 > 150 ? '#000' : '#fff'; };
  function setClasses(list) {
    classes = list;
    sheet.textContent = list.map((c, i) => `.fa-p${i + 1}, .prio.p${i + 1} { background:${c.color}; color:${ink(c.color)}; }`).join('\n');
  }
  setClasses(classes);
  const classOf = p => { const i = classes.findIndex(c => (+p || 999) <= c.to); return i < 0 ? classes.length : i + 1; };
  const color = p => classes[classOf(p) - 1].color;
  const range = n => `${n > 1 ? classes[n - 2].to + 1 : 1}–${classes[n - 1].to}`;
  const className = n => classes[n - 1].name ? `${classes[n - 1].name} (${range(n)})` : range(n);

  // ---------------------------------------------------------------- live list
  const items = new Map(); // key -> row
  const listeners = new Set();
  // can: the rights of the user. Taking an alarm off the shelf needs only the right, not the switch.
  let can = { ack: false, shelve: false, unshelve: false }, right = false, shelving = false, connected = false, ready = false, version = 0;
  const key = a => a.tag + '\n' + a.alarm;
  // Not where the role of the user may only look (a.view_only).
  const mine = a => !a.view_only;
  const unacked = a => a.phase === 'active_unacked' || a.phase === 'returned_unacked';
  const notify = objects => { version++; for (const f of [...listeners]) try { f({ objects }); } catch (e) { console.error(e); } };

  function connect() {
    const ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/api/alarms/ws');
    ws.onmessage = ev => {
      const m = JSON.parse(ev.data);
      if (m.theme) { window.SkipperTheme?.set(m.theme); return; }
      if (m.can) right = m.can.shelve;
      if (m.shelving !== undefined) shelving = m.shelving;
      can = { ack: m.can ? m.can.ack : can.ack, shelve: right && shelving, unshelve: right };
      if (m.classes) { setClasses(m.classes); if (!m.can) notify(new Set([...items.values()].map(a => a.object))); }
      if (m.shelving !== undefined && !m.can) notify(new Set());
      if (m.can || m.classes || m.shelving !== undefined) return;
      const objects = new Set();
      if (m.full) { for (const a of items.values()) objects.add(a.object); items.clear(); connected = ready = true; }
      for (const a of m.set || []) { objects.add(a.object); items.set(key(a), a); }
      for (const [tag, alarm] of m.del || []) { const k = key({ tag, alarm }), a = items.get(k); if (a) { objects.add(a.object); items.delete(k); } }
      notify(objects);
    };
    ws.onclose = () => {
      if (connected) { connected = false; notify(new Set()); }
      // An ended session answers 401 here, which sends the browser to the login screen.
      setTimeout(() => fetch('/api/info').catch(() => { }).finally(connect), 2000);
    };
  }

  const byUrgency = (a, b) => unacked(b) - unacked(a) || a.priority - b.priority || (a.raised_at < b.raised_at ? 1 : a.raised_at > b.raised_at ? -1 : 0) || (key(a) < key(b) ? -1 : 1);
  const cached = make => { let v = -1, r; return () => { if (v !== version) { v = version; r = make(); } return r; }; };
  const active = cached(() => [...items.values()].filter(a => !a.shelved && a.phase !== 'normal').sort(byUrgency));
  // Newest first, but what still needs an acknowledgement before the rest.
  const latest = cached(() => [...active()].sort((a, b) => unacked(b) - unacked(a) || (a.raised_at < b.raised_at ? 1 : a.raised_at > b.raised_at ? -1 : 0)));
  const shelved = cached(() => [...items.values()].filter(a => a.shelved).sort((a, b) => a.shelved.until < b.shelved.until ? -1 : 1));

  // ---------------------------------------------------------------- actions
  function toast(msg) { const t = mk('div', { class: 'fa-toast', role: 'status' }, msg); document.body.append(t); setTimeout(() => t.remove(), 4000); }
  async function post(path, body) {
    const r = await fetch(path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (!r.ok) throw new Error(await r.text() || r.status);
    return r.json();
  }
  const ids = list => list.map(a => ({ tag: a.tag, alarm: a.alarm }));
  const phase = a => T('alarm.phase.' + a.phase);

  // Dialog with a title, the alarms it is about, fields and a button. `run` may throw.
  function dialog(title, list, fields, button, run) {
    const err = mk('div', { class: 'fa-err', role: 'alert' });
    const ok = mk('button', { class: 'fa-btn pri', type: 'submit' }, button);
    const names = list.slice(0, 5).map(a => mk('li', {}, `${a.object || a.tag} · ${I18n.text(a, 'message') || a.alarm}`));
    if (list.length > 5) names.push(mk('li', {}, T('alarm.and_more', { count: list.length - 5 })));
    const form = mk('form', {}, mk('strong', {}, title), mk('ul', {}, names), fields, err,
      mk('div', { class: 'fa-foot' }, mk('button', { class: 'fa-btn', type: 'button', onclick: () => d.close() }, T('common.cancel')), ok));
    const d = mk('dialog', { class: 'fa-dlg' }, form);
    d.addEventListener('close', () => d.remove());
    form.addEventListener('submit', async ev => {
      ev.preventDefault(); ok.disabled = true; err.textContent = '';
      try { await run(); d.close(); } catch (e) { err.textContent = e.message; } finally { ok.disabled = false; }
    });
    document.body.append(d); d.showModal();
  }

  async function ack(list) {
    list = list.filter(a => unacked(a) && mine(a));
    if (!list.length) return;
    const go = async () => { const r = await post('/api/alarms/ack', { items: ids(list) }); if (list.length > 1) toast(T('alarm.acked', { count: r.count })); };
    if (list.length === 1) { try { await go(); } catch (e) { toast(e.message); } return; }
    dialog(T('alarm.ack_many', { count: list.length }), list, [], T('alarm.ack'), go);
  }

  const DURATIONS = [15, 60, 240, 480, 1440];
  function shelve(list) {
    list = list.filter(mine);
    if (!list.length) return;
    const reason = mk('textarea', { rows: 2, required: true, maxlength: 500 });
    const local = d => new Date(d - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
    const until = mk('input', { type: 'datetime-local', min: local(new Date()), max: local(new Date(Date.now() + 7 * 86400e3)) });
    const custom = mk('div', { hidden: true }, mk('label', {}, T('alarm.shelve_until'), until));
    const dur = mk('select', {}, DURATIONS.map(m => mk('option', { value: m, selected: m === 60 }, m < 60 ? T('alarm.minutes', { count: m }) : T('alarm.hours', { count: m / 60 }))), mk('option', { value: '' }, T('alarm.shelve_custom')));
    dur.addEventListener('change', () => { custom.hidden = !!dur.value; until.required = !dur.value; if (!dur.value && !until.value) until.value = local(new Date(Date.now() + 86400e3)); });
    dialog(T('alarm.shelve_title', { count: list.length }), list,
      [mk('label', {}, T('alarm.shelve_for'), dur), custom, mk('label', {}, T('alarm.reason'), reason), mk('div', { class: 'fa-muted' }, T('alarm.shelve_help'))],
      T('alarm.shelve').replace('…', ''), async () => {
        const end = dur.value ? { minutes: +dur.value } : { until: new Date(until.value).toISOString() };
        const r = await post('/api/alarms/shelve', { items: ids(list), reason: reason.value, ...end });
        toast(T('alarm.shelved_done', { count: r.count }));
      });
    reason.focus();
  }

  async function unshelve(list) {
    list = list.filter(mine);
    try { const r = await post('/api/alarms/unshelve', { items: ids(list) }); toast(T('alarm.unshelved_done', { count: r.count })); } catch (e) { toast(e.message); }
  }

  // ---------------------------------------------------------------- table
  const when = ts => !ts ? '' : new Date(ts).toDateString() === new Date().toDateString() ? I18n.time(ts) : `${I18n.dayMonth(ts)} ${I18n.time(ts)}`;
  const text = (a, b) => I18n.compare(a ?? '', b ?? '');
  // From the alarm to its acknowledgement, or until now.
  const waited = a => a.raised_at ? Math.max(0, (unacked(a) ? Date.now() : Date.parse(a.changed_at)) - Date.parse(a.raised_at)) : 0;
  const duration = ms => { const s = Math.floor(ms / 1000), d = Math.floor(s / 86400), p = n => String(n).padStart(2, '0'); return `${d ? d + ' d ' : ''}${p(Math.floor(s / 3600) % 24)}:${p(Math.floor(s / 60) % 60)}:${p(s % 60)}`; };
  const badge = p => mk('span', { class: 'fa-prio fa-p' + classOf(p), title: className(classOf(p)) }, String(p));
  const COLS = {
    prio: { w: '40px', label: 'alarm.col.prio', cmp: (a, b) => a.priority - b.priority, cell: a => mk('span', {}, badge(a.priority)) },
    time: { w: '104px', label: 'alarm.col.since', cmp: (a, b) => text(b.raised_at, a.raised_at), cell: a => mk('span', { title: I18n.dateTime(a.raised_at) }, when(a.raised_at)) },
    object: { w: 'minmax(90px, .8fr)', label: 'alarm.col.object', cmp: (a, b) => text(a.object, b.object), cell: (a, o) => a.system ? mk('a', { class: 'fa-obj', title: T('alarm.open_system'), href: '/system?node=' + encodeURIComponent(a.object) }, a.object) : o.onObject ? mk('a', { class: 'fa-obj', title: a.tag, onclick: () => o.onObject(a.object, a) }, a.object) : mk('a', { class: 'fa-obj', title: T('alarm.open_trend', { tag: a.tag }), href: '/trend?tag=' + encodeURIComponent(a.tag) }, a.object) },
    message: { w: 'minmax(120px, 3fr)', label: 'alarm.col.message', cmp: (a, b) => text(I18n.text(a, 'message'), I18n.text(b, 'message')), cell: a => mk('span', { title: `${a.tag} · ${a.alarm}` }, a.count > 1 ? mk('b', { title: T('alarm.times_tip', { count: a.count }) }, `${a.count}× `) : '', I18n.text(a, 'message') || a.alarm) },
    area: { w: 'minmax(80px, .9fr)', label: 'alarm.col.area', cmp: (a, b) => text(a.area, b.area), cell: a => mk('span', { class: 'fa-muted', title: (a.path || []).join(' / ') }, a.area || '') },
    state: { w: 'minmax(150px, 1.3fr)', label: 'alarm.col.state', cmp: (a, b) => text(phase(a), phase(b)), cell: a => mk('span', { class: 'fa-muted', title: phase(a) + (a.acked_by ? ` (${a.acked_by})` : '') }, phase(a) + (a.acked_by ? ` (${a.acked_by})` : '')) },
    operator: { w: 'minmax(60px, .7fr)', label: 'alarm.col.operator', cmp: (a, b) => text(a.acked_by, b.acked_by), cell: a => mk('span', { class: 'fa-muted' }, a.acked_by || '') },
    waited: { w: '92px', label: 'alarm.col.waited', cmp: (a, b) => waited(a) - waited(b), cell: a => { const n = mk('span', { class: 'fa-muted', style: 'font-variant-numeric:tabular-nums' }, duration(waited(a))); if (unacked(a)) n.dataset.since = a.raised_at; return n; } },
    reason: { w: 'minmax(100px, 2fr)', label: 'alarm.reason', cmp: (a, b) => text(a.shelved?.reason, b.shelved?.reason), cell: a => mk('span', { title: a.shelved?.reason }, a.shelved?.reason || '') },
    by: { w: 'minmax(50px, .7fr)', label: 'alarm.col.by', cmp: (a, b) => text(a.shelved?.by, b.shelved?.by), cell: a => mk('span', { class: 'fa-muted' }, a.shelved?.by || '') },
    until: { w: '104px', label: 'alarm.col.until', cmp: (a, b) => text(a.shelved?.until, b.shelved?.until), cell: a => mk('span', { title: I18n.dateTime(a.shelved?.until) }, when(a.shelved?.until)) },
  };
  const below = names => { const s = new Set(names); return a => s.has(a.object) || (a.path || []).some(p => s.has(p)); };

  // Options: objects (names), filter (function), shelved (show the shelf), select
  // (checkboxes), columns, colored (whole rows in the colour of the priority), actions (false:
  // no buttons), shelve (false: no button for that), onObject(object, row), onUpdate(table).
  function list(el, o = {}) {
    const names = o.columns || (o.shelved ? ['prio', 'object', 'message', 'reason', 'state', 'by', 'until'] : el.clientWidth && el.clientWidth < 640 ? ['prio', 'time', 'object', 'message'] : ['prio', 'time', 'object', 'message', 'state', 'area']);
    const cols = names.map(n => [n, COLS[n]]);
    const selected = new Set(), nodes = new Map();
    let filter = o.filter || (() => true), sort = null, order = [], sorted = 0, hover = false, late = null, frame = 0;
    const mayShelve = () => can.shelve && o.shelve !== false;
    const inScope = o.objects ? below(o.objects) : () => true;
    const head = mk('div', { class: 'fa-head' }), rows = mk('div', { class: 'fa-rows' }), empty = mk('div', { class: 'fa-empty' });
    const body = mk('div', { class: 'fa-body' }, rows, empty);
    const root = mk('div', { class: 'fa' + (o.colored ? ' fa-color' : '') }, head, body);
    if (el.isConnected && !el.clientHeight) root.style.height = '260px';
    el.append(root);
    const all = mk('input', { type: 'checkbox', title: T('alarm.select_all'), onchange: () => { selected.clear(); if (all.checked) current().forEach(a => selected.add(key(a))); draw(); o.onUpdate?.(api); } });
    let acts = '';
    function layout() {
      // Room for the buttons this user gets.
      const px = o.actions === false ? 0 : o.shelved ? (can.unshelve ? 100 : 0) : (can.ack ? 100 : 0) + (mayShelve() ? 116 : 0);
      acts = px ? px + 'px' : '';
      const grid = [o.select ? '18px' : '', ...cols.map(([, c]) => c.w), acts].filter(Boolean).join(' ');
      root.style.setProperty('--g', grid); head.style.gridTemplateColumns = grid;
      head.replaceChildren(...(o.select ? [all] : []), ...cols.map(([n, c]) => mk('button', { onclick: () => { sort = sort?.n !== n ? { n, dir: 1 } : sort.dir > 0 ? { n, dir: -1 } : null; layout(); refresh(true); } }, T(c.label) + (sort?.n === n ? (sort.dir > 0 ? ' ▲' : ' ▼') : ''))), acts ? mk('span') : '');
      nodes.forEach(x => x.node.remove()); nodes.clear();
    }
    const current = () => order.filter(k => { const a = items.get(k); return a && shows(a); }).map(k => items.get(k));
    const shows = a => (o.shelved ? !!a.shelved : !a.shelved && a.phase !== 'normal') && inScope(a) && filter(a);
    function refresh(now) {
      // Under the mouse the rows keep their place, but not forever.
      if (!now && hover && Date.now() - sorted < HOLD_MS) { late ??= setTimeout(() => refresh(true), HOLD_MS); draw(); o.onUpdate?.(api); return; }
      clearTimeout(late); late = null; sorted = Date.now();
      let l = (o.shelved ? shelved() : active()).filter(shows);
      if (sort) { const c = COLS[sort.n].cmp; l = l.map((a, i) => [a, i]).sort((x, y) => sort.dir * c(x[0], y[0]) || x[1] - y[1]).map(x => x[0]); }
      order = l.map(key);
      for (const k of selected) if (!items.has(k)) selected.delete(k);
      draw(); o.onUpdate?.(api);
    }
    function draw() {
      frame = 0;
      rows.style.height = order.length * ROW + 'px';
      empty.hidden = order.length > 0;
      empty.textContent = !connected ? T('alarm.no_connection') : T(o.shelved ? 'alarm.none_shelved' : 'alarm.none');
      const from = Math.max(0, Math.floor(body.scrollTop / ROW) - 5), to = Math.min(order.length, Math.ceil((body.scrollTop + body.clientHeight) / ROW) + 5);
      const keep = new Set();
      for (let i = from; i < to; i++) {
        const k = order[i], a = items.get(k), gone = !a || !shows(a);
        keep.add(k);
        let x = nodes.get(k);
        // The server sends a new object for every change, so the reference tells.
        if (a && (!x || x.row !== a)) { x?.node.remove(); x = { row: a, node: build(a, k) }; nodes.set(k, x); rows.append(x.node); }
        if (!x) continue;
        x.node.style.top = i * ROW + 'px';
        x.node.classList.toggle('gone', gone);
        if (o.select) x.node.firstChild.checked = selected.has(k);
        x.node.querySelectorAll('button').forEach(b => { b.disabled = gone; });
      }
      for (const [k, x] of nodes) if (!keep.has(k)) { x.node.remove(); nodes.delete(k); }
      all.checked = order.length > 0 && selected.size > 0 && order.every(k => selected.has(k));
    }
    function build(a, k) {
      const act = [];
      if (o.shelved) { if (can.unshelve && mine(a)) act.push(mk('button', { class: 'fa-btn', onclick: () => unshelve([a]) }, T('alarm.unshelve'))); } else {
        if (can.ack && unacked(a) && mine(a)) act.push(mk('button', { class: 'fa-btn', onclick: () => ack([a]) }, T('alarm.ack')));
        // System alarms (a.system) are not shelved: fix the cause or change the limit.
        if (mayShelve() && !a.system && mine(a)) act.push(mk('button', { class: 'fa-btn', onclick: () => shelve([a]) }, T('alarm.shelve')));
      }
      const n = mk('div', { class: 'fa-row' + (unacked(a) ? ' unacked' : '') },
        o.select ? mk('input', { type: 'checkbox', onchange: ev => { ev.target.checked ? selected.add(k) : selected.delete(k); draw(); o.onUpdate?.(api); } }) : null,
        cols.map(([, c]) => c.cell(a, o)), acts ? mk('span', { class: 'fa-acts' }, act) : null);
      n.style.gridTemplateColumns = 'var(--g)';
      if (o.colored) { const c = color(a.priority); n.style.setProperty('--pc', c); n.style.setProperty('--pi', ink(c)); }
      return n;
    }
    const later = () => { frame ||= requestAnimationFrame(draw); };
    body.addEventListener('scroll', later);
    body.addEventListener('pointerenter', ev => { hover = ev.pointerType === 'mouse'; });
    body.addEventListener('pointerleave', () => { hover = false; if (late) refresh(true); });
    const size = new ResizeObserver(later); size.observe(body);
    const clock = names.includes('waited') ? setInterval(() => rows.querySelectorAll('[data-since]').forEach(n => { n.textContent = duration(Math.max(0, Date.now() - Date.parse(n.dataset.since))); }), 1000) : 0;
    let rights = '';
    const changed = () => {
      if (!el.isConnected && root.isConnected === false && seen) { destroy(); return; }
      seen ||= root.isConnected;
      const r = JSON.stringify([can, classes]); if (r !== rights) { rights = r; layout(); }
      refresh();
    };
    let seen = root.isConnected;
    const stop = onChange(changed);
    function destroy() { stop(); clearInterval(clock); size.disconnect(); clearTimeout(late); cancelAnimationFrame(frame); root.remove(); }
    const api = {
      update: () => refresh(true), destroy,
      setFilter: f => { filter = f; body.scrollTop = 0; refresh(true); },
      /** Rows as shown, in order. */
      rows: current,
      selected: () => [...selected].map(k => items.get(k)).filter(a => a && shows(a)),
      clear: () => { selected.clear(); draw(); o.onUpdate?.(api); },
    };
    changed(); refresh(true);
    return api;
  }

  function onChange(fn) { listeners.add(fn); return () => listeners.delete(fn); }
  window.SkipperAlarms = {
    active, latest, shelved, onChange, ack, shelve, unshelve, list, unacked, mine, below, when, phase, mk, badge, duration, classOf, className, range, color, ink,
    get classes() { return classes; },
    get can() { return can; }, get shelving() { return shelving; }, get connected() { return connected; }, get ready() { return ready; },
  };
  connect();
})();
