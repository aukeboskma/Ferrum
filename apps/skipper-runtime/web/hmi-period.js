// A period for a whole process display: the element `time_range` (time picker) sets it, and
// `alarm_history` (alarms of that period) and `trend` elements with `period: true` follow
// it. With a time picker and an alarm history an engineer draws an alarm history page;
// a web page element can take the period too ({from}/{to} in its address, hmi-web.js).
//
//   SkipperPeriod.get(ctx)            { from, to, live, span } (ms), or null without picker
//   SkipperPeriod.on(ctx, fn)         fn(period) after each change; returns an unsubscribe
//
// time_range:    span_s (start span, default 8 h), presets ("1h,8h,24h,7d")
// alarm_history: object (this object and below), span_s (without picker), size, columns
'use strict';
(() => {
  const NS = 'http://www.w3.org/2000/svg';
  const TYPES = ['time_range', 'alarm_history'];
  const mk = (tag, attrs = {}, ...kids) => { const n = document.createElement(tag); for (const [k, v] of Object.entries(attrs)) { if (k.startsWith('on')) n[k] = v; else if (v !== undefined && v !== null && v !== false) n.setAttribute(k, v === true ? '' : v); } n.append(...kids.flat().filter(x => x !== null && x !== undefined)); return n; };
  const svgEl = (name, attrs, parent, text) => { const n = document.createElementNS(NS, name); for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v); if (text !== undefined) n.textContent = text; parent?.append(n); return n; };
  const tr = (k, a, fb) => (window.T ? T(k, a) : fb);

  document.head.append(mk('style', {}, `
  .hp { box-sizing:border-box; font:13px/1.4 system-ui, -apple-system, "Segoe UI", sans-serif; color:#1d2329; background:#fff; border:1px solid #c4c9ce; color-scheme:light; height:100%; }
  .hp button, .hp input, .hp select { font:inherit; color:inherit; border:1px solid #c4c9ce; border-radius:5px; background:#fff; padding:2px 7px; }
  .hp button { cursor:pointer; } .hp button.on { background:#2457c5; border-color:#2457c5; color:#fff; }
  .hp-range { display:flex; align-items:center; gap:6px; padding:5px 8px; flex-wrap:wrap; }
  .hp-range .grow { flex:1; } .hp-range .lab { color:#5c6670; }
  .hp-range input[type=datetime-local] { width:13.5em; }
  .hp-hist { display:flex; flex-direction:column; }
  .hp-hist .scroll { flex:1; overflow:auto; min-height:0; }
  .hp-hist table { border-collapse:collapse; width:100%; }
  .hp-hist th { position:sticky; top:0; background:#eef0f3; text-align:left; font-weight:600; padding:3px 6px; border-bottom:1px solid #c4c9ce; white-space:nowrap; }
  .hp-hist td { padding:3px 6px; border-bottom:1px solid #e3e6ea; white-space:nowrap; vertical-align:top; }
  .hp-hist td.wrap { white-space:normal; } .hp-hist .muted { color:#5c6670; }
  .hp-hist .foot { padding:3px 8px; color:#5c6670; border-top:1px solid #c4c9ce; display:flex; gap:8px; align-items:center; }
  `));

  // ---------------------------------------------------------------- the period per display
  const state = new WeakMap(); // ctx -> { p, fns:Set, owner }
  const S = ctx => { let s = state.get(ctx); if (!s) { s = { p: null, fns: new Set(), owner: null }; state.set(ctx, s); } return s; };
  function get(ctx) { const s = S(ctx); return s.owner?.isConnected ? s.p : null; }
  function on(ctx, fn) { const s = S(ctx); s.fns.add(fn); return () => s.fns.delete(fn); }
  function set(ctx, p) { const s = S(ctx); s.p = p; for (const fn of [...s.fns]) { try { fn(p); } catch (e) { console.warn(e); } } }
  // A live period moves with the clock: from/to are worked out when read.
  const now = p => p.live ? { ...p, to: Date.now(), from: Date.now() - p.span } : p;

  const parseSpan = t => { const m = String(t).trim().match(/^(\d+(?:\.\d+)?)\s*(m|h|d|w)$/i); return m ? +m[1] * { m: 60e3, h: 3600e3, d: 86400e3, w: 604800e3 }[m[2].toLowerCase()] : null; };
  const spanText = ms => ms % 604800e3 === 0 && ms >= 2 * 604800e3 ? tr('hmi.period.weeks', { n: ms / 604800e3 }, ms / 604800e3 + ' w') : ms % 86400e3 === 0 && ms > 86400e3 ? tr('hmi.period.days', { n: ms / 86400e3 }, ms / 86400e3 + ' d') : ms % 3600e3 === 0 ? tr('hmi.period.hours', { n: ms / 3600e3 }, ms / 3600e3 + ' h') : tr('hmi.period.minutes', { n: Math.round(ms / 60e3) }, Math.round(ms / 60e3) + ' min');
  const local = ms => { const d = new Date(ms - new Date(ms).getTimezoneOffset() * 60e3); return d.toISOString().slice(0, 16); };
  const presets = e => (e.presets || '1h,8h,24h,7d').split(',').map(parseSpan).filter(Boolean);

  // ---------------------------------------------------------------- time picker
  function timeRange(e, inner, ctx) {
    const s = S(ctx), list = presets(e);
    let p = { live: true, span: (e.span_s || 0) * 1000 || list[1] || list[0] || 8 * 3600e3 };
    const from = mk('input', { type: 'datetime-local' }), to = mk('input', { type: 'datetime-local' });
    const live = mk('button', { title: tr('hmi.period.live_tip', {}, '') }, tr('hmi.period.live', {}, 'Now'));
    const btns = list.map(ms => mk('button', { onclick: () => change({ live: p.live, span: ms, to: p.live ? undefined : p.to }) }, spanText(ms)));
    const shift = dir => () => { const q = now(p), d = (q.to - q.from) * dir; const t = Math.min(Date.now(), q.to + d); change({ live: false, span: q.to - q.from, to: t, from: t - (q.to - q.from) }); };
    function change(q) {
      if (q.live) p = { live: true, span: q.span };
      else { const t = q.to ?? Date.now(), f = q.from ?? t - q.span; p = { live: false, from: f, to: t, span: t - f }; }
      paint(); set(ctx, now(p));
    }
    function paint() {
      const q = now(p);
      btns.forEach((b, i) => b.classList.toggle('on', Math.abs(list[i] - q.span) < 1000));
      live.classList.toggle('on', p.live);
      if (document.activeElement !== from) from.value = local(q.from);
      if (document.activeElement !== to) to.value = local(q.to);
    }
    from.onchange = to.onchange = () => { const f = Date.parse(from.value), t = Date.parse(to.value); if (f < t) change({ live: false, from: f, to: t }); else paint(); };
    live.onclick = () => change({ live: true, span: now(p).span });
    inner.className = 'hp hp-range';
    inner.append(mk('span', { class: 'lab' }, tr('hmi.period.label', {}, 'Period')), ...btns,
      mk('button', { title: tr('hmi.period.earlier', {}, ''), onclick: shift(-1) }, '◀'), from, mk('span', { class: 'lab' }, '–'), to,
      mk('button', { title: tr('hmi.period.later', {}, ''), onclick: shift(1) }, '▶'), live);
    s.owner = inner; paint();
    // Live: tell the followers once a minute that "now" moved.
    const tick = setInterval(() => { if (!inner.isConnected) { clearInterval(tick); return; } if (p.live) { paint(); set(ctx, now(p)); } }, 60e3);
    queueMicrotask(() => set(ctx, now(p)));
    return { destroy: () => clearInterval(tick) };
  }

  // ---------------------------------------------------------------- alarm history
  function alarmHistory(e, inner, ctx) {
    const A = window.SkipperAlarms;
    const body = mk('tbody'), foot = mk('span', { class: 'grow' }), more = mk('button', { hidden: true }, tr('hmi.period.more', {}, 'More'));
    const at = t => t ? (window.I18n?.dateTime ? I18n.dateTime(t) : new Date(t).toLocaleString()) : '';
    const dur = (a, b) => b && A?.duration ? A.duration(Date.parse(b) - Date.parse(a)) : '';
    const head = [['alarm.col.prio', 'Prio'], ['alarm.col.object', 'Object'], ['alarm.col.message', 'Message'], ['alarm.col.raised', 'Raised'], ['alarm.col.acked', 'Acknowledged'], ['alarm.col.operator', 'Operator'], ['alarm.col.cleared', 'Gone'], ['alarm.col.active_for', 'Active for']];
    const cols = e.columns === 'short' ? head.slice(0, 4) : head;
    const scroll = mk('div', { class: 'scroll' }, mk('table', {}, mk('thead', {}, mk('tr', {}, cols.map(([k, fb]) => mk('th', {}, tr(k, {}, fb))))), body));
    inner.className = 'hp hp-hist';
    inner.append(scroll, mk('div', { class: 'foot' }, foot, more));
    let run = 0, rows = [], period = null;
    const fallback = () => { const span = (e.span_s || 86400) * 1000; return { live: true, from: Date.now() - span, to: Date.now(), span }; };
    async function load(next) {
      const my = next ? run : ++run, p = period || fallback();
      if (!next) { rows = []; body.textContent = ''; scroll.scrollTop = 0; }
      const q = new URLSearchParams({ limit: '200', from: new Date(p.from).toISOString(), to: new Date(p.to).toISOString() });
      if (e.object) q.set('object', e.object);
      const last = rows.at(-1); if (last) { q.set('before', last.raised_at); q.set('before_id', last.id); }
      foot.textContent = tr('common.loading', {}, '…');
      try {
        const r = await fetch('/api/alarms/occurrences?' + q); if (!r.ok) throw new Error(await r.text() || r.status);
        const got = await r.json(); if (my !== run) return;
        rows.push(...got);
        for (const a of got) {
          const cells = [mk('td', {}, A?.badge ? A.badge(a.priority) : String(a.priority)), mk('td', {}, a.object || a.tag), mk('td', { class: 'wrap' }, (window.I18n?.text ? I18n.text(a, 'message') : a.message) || a.alarm),
            mk('td', {}, at(a.raised_at)), mk('td', {}, at(a.acked_at)), mk('td', { class: 'muted' }, a.acked_by || ''),
            mk('td', {}, at(a.cleared_at) || mk('b', {}, tr(a.ended_at ? 'alarm.removed' : 'alarm.still_active', {}, ''))), mk('td', { class: 'muted' }, dur(a.raised_at, a.cleared_at))];
          body.append(mk('tr', {}, cells.slice(0, cols.length)));
        }
        more.hidden = got.length < 200;
        foot.textContent = rows.length ? tr('hmi.period.count', { count: rows.length, from: at(p.from), to: at(p.to) }, `${rows.length}`) : tr('alarm.no_history', {}, 'Nothing in this period.');
      } catch (err) { if (my === run) foot.textContent = tr('common.error', { msg: err.message }, err.message); }
    }
    more.onclick = () => load(true);
    const off = on(ctx, p => { period = p; load(); });
    period = get(ctx); load();
    // Without a picker: keep the last span up to date every minute.
    const tick = setInterval(() => { if (!inner.isConnected) { clearInterval(tick); off(); return; } if (!get(ctx) && !scroll.scrollTop) load(); }, 60e3);
    return { destroy: () => { clearInterval(tick); off(); } };
  }

  // ---------------------------------------------------------------- drawing
  const drawn = new WeakMap(); // ctx -> Map(id -> { key, div, view })
  function svgElement(e, g, ctx) {
    const w = e.w || (e.type === 'time_range' ? 640 : 900), h = e.h || (e.type === 'time_range' ? 40 : 300);
    if (ctx.editor) return example(e, g, w, h);
    if (!drawn.has(ctx)) drawn.set(ctx, new Map());
    const own = drawn.get(ctx), key = JSON.stringify(e);
    let it = own.get(e.id);
    if (!it || it.key !== key || !it.div.isConnected) {
      for (const [id, x] of own) if (x === it || !x.div.isConnected) { x.view?.destroy(); own.delete(id); }
      const zoom = Math.max(6, e.size || 13) / 13;
      const inner = mk('div', { style: `zoom:${zoom};width:${w / zoom}px;height:${h / zoom}px` });
      const div = mk('div', { style: `width:${w}px;height:${h}px` }, inner);
      for (const t of ['pointerdown', 'wheel', 'click']) div.addEventListener(t, ev => ev.stopPropagation(), { passive: t !== 'click' });
      it = { key, div, view: e.type === 'time_range' ? timeRange(e, inner, ctx) : alarmHistory(e, inner, ctx) };
      own.set(e.id, it);
    }
    const fo = svgEl('foreignObject', { width: w, height: h }, g);
    fo.append(it.div);
  }
  // Drawn once, they keep themselves up to date (a redraw would lose the scroll position).
  function keeps(e, ctx) { return TYPES.includes(e.type) && !ctx.editor && !e.anim?.length && !e.visibleWhen?.length; }

  function example(e, g, w, h) {
    svgEl('rect', { width: w, height: h, fill: '#fff', stroke: '#9aa3ad', rx: 3 }, g);
    const t = (x, y, s, fill = '#1d2329', size = 13) => svgEl('text', { x, y, 'font-size': size, fill, 'font-family': 'system-ui, sans-serif', 'dominant-baseline': 'central' }, g, s);
    if (e.type === 'time_range') {
      let x = 8; t(x, h / 2, tr('hmi.period.label', {}, 'Period'), '#5c6670'); x += 60;
      for (const ms of presets(e)) { const lab = spanText(ms), bw = lab.length * 7 + 14; svgEl('rect', { x, y: h / 2 - 11, width: bw, height: 22, rx: 4, fill: ms === (e.span_s || 0) * 1000 ? '#2457c5' : '#fff', stroke: '#c4c9ce' }, g); t(x + 7, h / 2, lab, ms === (e.span_s || 0) * 1000 ? '#fff' : '#1d2329'); x += bw + 5; }
      t(x + 6, h / 2, '◀  dd-mm-jjjj uu:mm – dd-mm-jjjj uu:mm  ▶', '#5c6670');
    } else {
      svgEl('rect', { width: w, height: 24, fill: '#eef0f3' }, g);
      t(8, 12, tr('hmie.period.alarm_history', {}, 'Alarm history') + (e.object ? ' · ' + e.object : '') + ' — ' + tr('hmie.period.follows', {}, 'follows the time picker'), '#1d2329');
      for (let i = 0; i < Math.min(6, Math.floor((h - 30) / 24)); i++) { svgEl('rect', { x: 8, y: 32 + i * 24, width: 26, height: 16, rx: 3, fill: ['#d4202a', '#e8a33a', '#f0d64a'][i % 3] }, g); svgEl('rect', { x: 44, y: 37 + i * 24, width: Math.max(10, w * .5 - i * 20), height: 6, rx: 3, fill: '#dfe3e7' }, g); }
    }
  }

  // ---------------------------------------------------------------- trends that follow
  // A trend element with `period: true` shows the period of the time picker on its display
  // (whatever the order they are drawn in); without a picker it keeps its own span.
  function followTrends() {
    const T0 = window.SkipperTrend; if (!T0 || T0.__period) return;
    const orig = T0.svgElement, mine = new WeakMap();
    const opts = (p, e) => !p ? { from: 0, to: 0, span_s: e.span_s || 3600, live: e.live !== false }
      : p.live ? { from: 0, to: 0, span_s: Math.round(p.span / 1000), live: true } : { from: p.from, to: p.to, live: false };
    T0.svgElement = function (e, g, ctx) {
      if (!e.period || ctx.editor || !window.ResizeObserver) return orig.call(this, e, g, ctx);
      const w = e.w || 360, h = e.h || 200, key = JSON.stringify(e);
      if (!mine.has(ctx)) mine.set(ctx, new Map());
      const own = mine.get(ctx); let it = own.get(e.id);
      if (!it || it.key !== key) {
        it?.view.destroy(); it?.off();
        const div = mk('div', { style: `width:${w}px;height:${h}px;box-sizing:border-box;padding:4px 6px;background:#fff;border:1px solid #c4c9ce;border-radius:4px;overflow:hidden` });
        const view = T0.mount(div, { tags: (e.tags || []).filter(Boolean), step: e.step || null, object: e.object || '', height: h - 36, ...opts(get(ctx), e) });
        const off = on(ctx, p => { if (!div.isConnected && it.drawn) { off(); return; } view.update(opts(p, e)); });
        it = { key, div, view, off }; own.set(e.id, it);
      }
      it.drawn = true;
      svgEl('foreignObject', { width: w, height: h }, g).append(it.div);
    };
    T0.__period = true;
  }
  // The trend script may load after this one.
  if (window.SkipperTrend) followTrends(); else addEventListener('DOMContentLoaded', followTrends);

  window.SkipperPeriod = { get, on, svgElement, keeps, TYPES };
})();
