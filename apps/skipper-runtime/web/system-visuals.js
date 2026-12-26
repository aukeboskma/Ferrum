// VMs and engines at a glance: window.SkipperSystemVisuals. Used by the page /dashboard and,
// as the elements `system_nodes` and `system_engines`, on any process display.
//
//   nodes(el, { node })      a tile per VM: state, CPU, memory, disk, database connections, services
//   engines(el, { group })   a card per engine (pair): which server is active, its PLCs, their
//                            scan groups and the objects in them, and a forced switch-over
//   svgElement(e, g, ctx)    the same on a display (foreignObject)
//
// Data: /api/system/engines, every 5 s while something shows it. Parts return { destroy() }.
(() => {
  'use strict';
  const NS = 'http://www.w3.org/2000/svg';
  const TYPES = ['system_nodes', 'system_engines'];
  const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const num = (v, d = 0) => v == null ? '–' : (window.I18n ? I18n.num(v, d, d) : Number(v).toFixed(d));
  const ago = s => s == null ? '–' : s < 60 ? `${Math.round(s)} s` : s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : `${Math.floor(s / 86400)} d`;

  const style = document.createElement('style');
  style.textContent = `
  .sv { box-sizing:border-box; font:13px/1.4 system-ui, -apple-system, "Segoe UI", sans-serif; color:var(--text, #1d2329); }
  .sv * { box-sizing:border-box; }
  .sv-el { background:var(--panel); border:1px solid var(--line); overflow:auto; height:100%; padding:6px; }
  .sv-tiles { display:grid; grid-template-columns:repeat(auto-fill, minmax(170px, 1fr)); gap:8px; }
  .sv-tile { display:block; text-decoration:none; color:inherit; border:1px solid var(--line, #dde1e6); border-left:6px solid var(--muted, #66707a); border-radius:6px; padding:6px 8px; background:var(--bg, #f4f5f7); }
  .sv-ok { border-left-color:var(--good, #1f7a3d); } .sv-degraded { border-left-color:var(--warn, #9a6700); } .sv-fault { border-left-color:var(--bad, #b42318); } .sv-unknown { opacity:.7; }
  .sv-tile b { font-size:14px; } .sv-muted { color:var(--muted, #66707a); font-size:12px; }
  .sv-st { float:right; font-size:12px; font-weight:600; text-transform:uppercase; }
  .sv-st.ok { color:var(--good, #1f7a3d); } .sv-st.degraded { color:var(--warn, #9a6700); } .sv-st.fault { color:var(--bad, #b42318); } .sv-st.unknown { color:var(--muted, #66707a); }
  .sv-bars { display:grid; grid-template-columns:auto 1fr 38px; gap:2px 6px; align-items:center; font-size:12px; margin-top:4px; }
  .sv-bar { height:6px; background:var(--line, #dde1e6); border-radius:3px; overflow:hidden; } .sv-bar i { display:block; height:100%; background:var(--accent, #2457c5); }
  .sv-bar i.warn { background:var(--warn, #9a6700); } .sv-bar i.bad { background:var(--bad, #b42318); }
  .sv-prob { font-size:12px; color:var(--bad, #b42318); margin-top:3px; }
  .sv-cards { display:grid; gap:10px; }
  .sv-card { border:1px solid var(--line, #dde1e6); border-left:6px solid var(--muted, #66707a); border-radius:6px; background:var(--panel, #fff); }
  .sv-card > header { display:flex; gap:10px; align-items:center; flex-wrap:wrap; padding:8px 10px; border-bottom:1px solid var(--line, #dde1e6); }
  .sv-card > header b { font-size:14px; }
  .sv-mem { display:flex; gap:8px; flex-wrap:wrap; padding:8px 10px; }
  .sv-m { border:1px solid var(--line, #dde1e6); border-radius:5px; padding:3px 8px; font-size:12px; }
  .sv-m.active { border-color:var(--good, #1f7a3d); background:color-mix(in srgb, var(--good, #1f7a3d) 10%, transparent); }
  .sv-m.late { opacity:.6; border-style:dashed; }
  .sv-role { font-weight:600; }
  .sv-btn { font:inherit; font-size:12px; border:1px solid var(--line, #dde1e6); background:var(--panel, #fff); color:var(--text, #1d2329); border-radius:5px; padding:3px 10px; cursor:pointer; }
  .sv-btn.go { background:var(--bad, #b42318); border-color:var(--bad, #b42318); color:#fff; }
  .sv-btn:disabled { opacity:.5; cursor:default; }
  .sv-note { font-size:12px; color:var(--muted, #66707a); }
  .sv-note.bad { color:var(--bad, #b42318); }
  .sv details { padding:0 10px 6px; }
  .sv summary { cursor:pointer; padding:3px 0; }
  .sv table { border-collapse:collapse; width:100%; font-size:12px; }
  .sv th, .sv td { text-align:left; padding:3px 6px; border-bottom:1px solid var(--line, #dde1e6); vertical-align:top; }
  .sv th { color:var(--muted, #66707a); font-weight:500; }
  .sv .ok { color:var(--good, #1f7a3d); } .sv .bad { color:var(--bad, #b42318); } .sv .warn { color:var(--warn, #9a6700); }
  .sv-objs { display:flex; flex-wrap:wrap; gap:3px; padding:4px 0; }
  .sv-objs span { font-size:12px; border:1px solid var(--line, #dde1e6); border-radius:3px; padding:0 4px; }
  `;
  document.head.append(style);

  // --- data, shared by everything on the page -------------------------------------------
  let data = null, error = null, timer = null;
  const views = new Set();
  async function load() {
    try {
      const r = await fetch('/api/system/engines', { cache: 'no-store' });
      const body = await r.json().catch(() => null);
      if (!r.ok) throw new Error(body?.error || r.status);
      data = body; error = null;
    } catch (e) { error = e.message; }
    for (const v of views) v.draw();
  }
  function subscribe(v) {
    views.add(v);
    if (!timer) { load(); timer = setInterval(load, 5000); } else if (data || error) v.draw();
    return () => { views.delete(v); if (!views.size) { clearInterval(timer); timer = null; } };
  }

  const ORDER = ['ok', 'degraded', 'fault'];
  const worst = (a, b) => ORDER.indexOf(b) > ORDER.indexOf(a) ? b : a;
  const late = x => x.age_s > 3 * x.interval_s + 5;

  // --- VMs -------------------------------------------------------------------------------
  function nodeState(n, d) {
    if (late(n)) return 'unknown';
    return d.engines.filter(e => e.node === n.node && !late(e)).reduce((a, e) => worst(a, e.health), n.health || 'ok');
  }
  function bar(label, v, warnAt, badAt) {
    const cls = v >= badAt ? 'bad' : v >= warnAt ? 'warn' : '';
    return `<span>${esc(label)}</span><span class="sv-bar"><i class="${cls}" style="width:${Math.max(0, Math.min(100, v || 0))}%"></i></span><span>${esc(num(v))} %</span>`;
  }
  function nodes(el, o = {}) {
    const root = document.createElement('div'); root.className = 'sv sv-tiles'; el.append(root);
    const v = {
      draw() {
        if (!data) { root.innerHTML = `<p class="sv-note${error ? ' bad' : ''}">${esc(error ? T('sysv.unavailable', { why: error }) : T('sysv.loading'))}</p>`; return; }
        const list = data.nodes.filter(n => !o.node || n.node === o.node);
        root.innerHTML = list.length ? list.map(n => {
          const st = nodeState(n, data);
          const engines = data.engines.filter(e => e.node === n.node).map(e => T('sysv.role.' + (e.data.role || 'single')));
          const down = (n.services_expected ?? 0) - (n.services_up ?? 0);
          return `<a class="sv-tile sv-${st}" href="/system?node=${encodeURIComponent(n.node)}">
            <span class="sv-st ${st}">${esc(T('system.state.' + st))}</span><b>${esc(n.node)}</b> <span class="sv-muted">${esc(n.role)}</span>
            <div class="sv-bars">${bar(T('sysv.cpu'), n.cpu, 80, 95)}${bar(T('sysv.mem'), n.mem, 85, 95)}${bar(T('sysv.disk'), n.disk, 85, 95)}${n.db_max ? bar(T('sysv.db'), n.db_used / n.db_max * 100, 80, 95) : ''}</div>
            ${n.db_max ? `<div class="sv-muted">${esc(T('sysv.connections', { used: num(n.db_used), max: num(n.db_max), free: num(Math.max(0, n.db_max - n.db_used)) }))}</div>` : ''}
            <div class="sv-muted">${esc(T('sysv.services', { up: n.services_up ?? 0, expected: n.services_expected ?? 0 }))}${engines.length ? ' · ' + esc(T('sysv.engine', { role: engines.join(', ') })) : ''}</div>
            ${st === 'unknown' ? `<div class="sv-prob">${esc(T('sysv.silent', { age: ago(n.age_s) }))}</div>` : ''}
            ${down > 0 ? `<div class="sv-prob">${esc(T('sysv.down', { n: down }))}</div>` : ''}
          </a>`;
        }).join('') : `<p class="sv-note">${esc(T('sysv.no_nodes'))}</p>`;
      },
    };
    const stop = subscribe(v);
    return { destroy() { stop(); root.remove(); } };
  }

  // --- engines ---------------------------------------------------------------------------
  /** Engines by pair: the group, its members, the layout of the active one. */
  function pairs(d) {
    const m = new Map();
    // A server that has not reported for ten minutes is gone, not part of a pair.
    for (const e of d.engines.filter(e => e.age_s < 600)) {
      const g = e.data.group || e.data.node || e.node;
      if (!m.has(g)) m.set(g, { group: g, kind: e.data.kind || 'plc', members: [] });
      m.get(g).members.push(e);
    }
    for (const p of m.values()) {
      p.members.sort((a, b) => a.node.localeCompare(b.node));
      p.active = p.members.find(e => e.data.role === 'active' && !late(e)) || p.members.find(e => e.data.role === 'single' && !late(e));
      p.standby = p.members.find(e => e.data.role === 'standby' && !late(e));
      p.layout = (d.layouts.find(l => l.node === p.active?.node) || d.layouts.find(l => p.members.some(e => e.node === l.node)))?.data;
      p.state = p.active ? p.active.health : 'fault';
      p.last = d.switches.find(s => s.grp === p.group);
      p.command = d.commands.find(c => c.grp === p.group);
    }
    return [...m.values()].sort((a, b) => a.group.localeCompare(b.group));
  }

  function scanTable(plc, layout) {
    const groups = new Map();
    for (const g of layout?.scan_groups || []) groups.set(g.name, { ...g });
    for (const s of plc?.scan_groups || []) groups.set(s.name, { ...(groups.get(s.name) || { name: s.name }), live: s });
    if (!groups.size) return `<p class="sv-note">${esc(T('sysv.no_groups'))}</p>`;
    const now = Date.parse(data.now);
    return `<table><thead><tr>${['group', 'interval', 'actual', 'cycle', 'good', 'tags', 'objects'].map(k => `<th>${esc(T('sysv.col.' + k))}</th>`).join('')}</tr></thead><tbody>` +
      [...groups.values()].map(g => {
        const l = g.live || {};
        const good = l.last_good ? (now - Date.parse(l.last_good)) / 1000 : null;
        const slow = l.actual_interval_ms && g.interval_ms && l.actual_interval_ms > g.interval_ms * 1.5;
        const objs = g.objects || [];
        return `<tr><td>${esc(g.name)}</td><td>${esc(num(g.interval_ms ?? l.requested_interval_ms))} ms</td><td class="${slow ? 'warn' : ''}">${l.actual_interval_ms == null ? '–' : esc(num(l.actual_interval_ms)) + ' ms'}</td>
          <td>${l.duration_us == null ? '–' : esc(num(l.duration_us / 1000, 1)) + ' ms'}</td><td class="${good != null && good > 30 ? 'bad' : ''}">${good == null ? '–' : esc(ago(good))}</td>
          <td>${esc(g.tags ?? '–')}</td><td>${objs.length ? `<details><summary>${esc(objs.length)}</summary><div class="sv-objs">${objs.map(x => `<span>${esc(x)}</span>`).join('')}</div></details>` : '–'}</td></tr>`;
      }).join('') + '</tbody></table>';
  }

  function commandNote(p) {
    const c = p.command;
    if (!c || c.age_s > 120) return '';
    const what = c.result == null ? (c.taken_by ? 'taken' : 'waiting') : c.result;
    const bad = !['handing_over', 'taken', 'waiting'].includes(what);
    return `<span class="sv-note${bad ? ' bad' : ''}">${esc(T('sysv.cmd.' + what, { by: c.requested_by, node: c.taken_by || '' }))}</span>`;
  }

  function engines(el, o = {}) {
    const root = document.createElement('div'); root.className = 'sv sv-cards'; el.append(root);
    const open = new Set(), confirm = new Set();
    root.addEventListener('toggle', e => { const k = e.target.dataset?.k; if (k) e.target.open ? open.add(k) : open.delete(k); }, true);
    root.addEventListener('click', async e => {
      const b = e.target.closest('button[data-switch]');
      if (!b) return;
      const g = b.dataset.switch;
      if (!confirm.has(g)) { confirm.add(g); v.draw(); setTimeout(() => { confirm.delete(g); v.draw(); }, 8000); return; }
      confirm.delete(g); b.disabled = true;
      try {
        const r = await fetch('/api/system/engines/switch', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ group: g }) });
        const body = await r.json().catch(() => ({}));
        if (!r.ok) v.fail = { g, why: T('sysv.refused.' + (body.error || 'other')) };
      } catch (err) { v.fail = { g, why: err.message }; }
      load();
    });
    const v = {
      fail: null,
      draw() {
        if (!data) { root.innerHTML = `<p class="sv-note${error ? ' bad' : ''}">${esc(error ? T('sysv.unavailable', { why: error }) : T('sysv.loading'))}</p>`; return; }
        const list = pairs(data).filter(p => !o.group || p.group === o.group);
        root.innerHTML = list.length ? list.map(p => {
          const st = p.active ? p.state : 'fault';
          const can = data.may_switch && p.active && p.standby;
          const plcs = p.active?.data.plcs || [];
          const layoutPlcs = p.layout?.plcs || [];
          const names = [...new Set([...layoutPlcs.map(x => x.name), ...plcs.map(x => x.name)])];
          const scripts = Object.values(p.active?.data.scripts || {});
          const k = id => `${p.group}|${id}`;
          return `<div class="sv-card sv-${st}">
            <header><b>${esc(p.group)}</b><span class="sv-muted">${esc(T('sysv.kind.' + p.kind))}</span><span class="sv-st ${st}">${esc(T('system.state.' + st))}</span>
              <span style="flex:1"></span>${commandNote(p)}${v.fail?.g === p.group ? `<span class="sv-note bad">${esc(v.fail.why)}</span>` : ''}
              ${can ? `<button class="sv-btn${confirm.has(p.group) ? ' go' : ''}" data-switch="${esc(p.group)}" title="${esc(T('sysv.switch_tip', { from: p.active.node, to: p.standby.node }))}">${esc(T(confirm.has(p.group) ? 'sysv.switch_sure' : 'sysv.switch', { to: p.standby.node }))}</button>` : ''}</header>
            <div class="sv-mem">${p.members.map(e => `<span class="sv-m${e === p.active ? ' active' : ''}${late(e) ? ' late' : ''}"><a href="/system?node=${encodeURIComponent(e.node)}">${esc(e.node)}</a> · <span class="sv-role">${esc(T('sysv.role.' + (late(e) ? 'gone' : e.data.role || 'single')))}</span> · ${esc(e.summary)}</span>`).join('')}
              ${!p.active ? `<span class="sv-note bad">${esc(T('sysv.no_active'))}</span>` : p.members.length > 1 && !p.standby ? `<span class="sv-note bad">${esc(T('sysv.no_standby'))}</span>` : ''}
              ${p.last ? `<span class="sv-note">${esc(T('sysv.last', { when: window.I18n ? I18n.dateTime(p.last.ts) : p.last.ts, what: p.last.message }))}</span>` : ''}</div>
            ${names.map(n => {
              const live = plcs.find(x => x.name === n), lay = layoutPlcs.find(x => x.name === n);
              const objs = new Set((lay?.scan_groups || []).flatMap(g => g.objects || []));
              const conn = live ? (live.connected ? `<span class="ok">${esc(T('system.connected'))}</span>` : `<span class="bad">${esc(T('system.not_connected'))}</span>`) : `<span class="sv-muted">${esc(T('sysv.not_read'))}</span>`;
              return `<details data-k="${esc(k(n))}"${open.has(k(n)) ? ' open' : ''}><summary><b>${esc(n)}</b> <span class="sv-muted">${esc(lay?.address || '')}</span> · ${conn} · ${esc(T('sysv.plc_line', { groups: (lay?.scan_groups || live?.scan_groups || []).length, objects: objs.size }))}${live?.overruns ? ` · <span class="warn">${esc(T('sysv.overruns', { n: live.overruns }))}</span>` : ''}</summary>${scanTable(live, lay)}</details>`;
            }).join('')}
            ${scripts.length ? `<details data-k="${esc(k('scripts'))}"${open.has(k('scripts')) ? ' open' : ''}><summary>${esc(T('sysv.scripts', { n: scripts.length, errors: scripts.filter(s => s.last_error).length }))}</summary>
              <table><thead><tr>${['script', 'runs', 'errors', 'last_error'].map(c => `<th>${esc(T('system.col.' + c))}</th>`).join('')}</tr></thead><tbody>${Object.entries(p.active.data.scripts).map(([id, s]) => `<tr><td>${esc(id)}</td><td>${esc(s.runs)}</td><td class="${s.errors ? 'bad' : ''}">${esc(s.errors)}</td><td class="${s.last_error ? 'bad' : ''}">${esc(s.last_error || '')}</td></tr>`).join('')}</tbody></table></details>` : ''}
          </div>`;
        }).join('') : `<p class="sv-note">${esc(T('sysv.no_engines'))}</p>`;
      },
    };
    const stop = subscribe(v);
    return { destroy() { stop(); root.remove(); } };
  }

  // --- on a display ------------------------------------------------------------------------
  const drawn = new WeakMap();
  function svgElement(e, g, ctx) {
    const w = e.w || 600, h = e.h || 300;
    if (ctx.editor) return example(e, g, w, h);
    if (!drawn.has(ctx)) drawn.set(ctx, new Map());
    const own = drawn.get(ctx), key = JSON.stringify(e);
    let it = own.get(e.id);
    if (!it || it.key !== key || !it.div.isConnected) {
      if (it) { it.view.destroy(); own.delete(e.id); }
      const zoom = Math.max(6, e.size || 13) / 13;
      const inner = document.createElement('div');
      inner.className = 'sv sv-el on-display'; inner.style.cssText = `zoom:${zoom};width:${w / zoom}px;height:${h / zoom}px`;
      const div = document.createElement('div'); div.style.cssText = `width:${w}px;height:${h}px`; div.append(inner);
      for (const t of ['pointerdown', 'wheel']) div.addEventListener(t, ev => ev.stopPropagation(), { passive: true });
      it = { key, div, view: e.type === 'system_nodes' ? nodes(inner, { node: e.node }) : engines(inner, { group: e.engine }) };
      own.set(e.id, it);
    }
    const fo = document.createElementNS(NS, 'foreignObject');
    fo.setAttribute('width', w); fo.setAttribute('height', h);
    fo.append(it.div); g.append(fo);
  }
  function keeps(e, ctx) {
    return TYPES.includes(e.type) && !ctx.editor && !e.anim?.length && !e.visibleWhen?.length && !ctx.groups?.[e.group]?.visibleWhen?.length;
  }
  // In the editor: what it will look like.
  function example(e, g, w, h) {
    const s = e.size || 13;
    const add = (name, attrs, text) => { const n = document.createElementNS(NS, name); for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v); if (text) n.textContent = text; g.append(n); };
    add('rect', { x: 0, y: 0, width: w, height: h, fill: '#fff', stroke: '#9aa3ad' });
    const filter = e.type === 'system_nodes' ? e.node : e.engine;
    add('text', { x: 8, y: s + 6, 'font-size': s, fill: '#1d2329', 'font-family': 'system-ui, sans-serif', 'font-weight': 600 }, T('sysv.el.' + e.type) + (filter ? ` · ${filter}` : ''));
    const cols = e.type === 'system_nodes' ? Math.max(1, Math.floor((w - 8) / 178)) : 1, bh = e.type === 'system_nodes' ? s * 5 : s * 4;
    for (let i = 0, y = s * 2 + 10; y + bh < h && i < 12; i++) {
      const c = i % cols, x = 8 + c * ((w - 8) / cols);
      add('rect', { x, y, width: (w - 8) / cols - 8, height: bh, rx: 5, fill: '#f4f5f7', stroke: '#dde1e6' });
      add('rect', { x, y, width: 5, height: bh, fill: ['#1f7a3d', '#1f7a3d', '#9a6700'][i % 3] });
      if (c === cols - 1) y += bh + 8;
    }
  }

  window.SkipperSystemVisuals = { TYPES, nodes, engines, svgElement, keeps, reload: load };
})();
