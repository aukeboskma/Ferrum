// Faceplate of a production unit (template TP_Unit, made by `skipper step7 --units`) and the
// control types it is built from. They can be used in any faceplate:
//
//   batchtable  rows (running, queued batch) x columns (recipe, material, amounts)
//   unitboard   sources, phases and destinations, with the conditions of the picked one
//   parameters  live settings of the object `<object>_Par`, with a search field
//   notes       notes of the trend tool about this object
//   synoptic    the display that belongs to the template, or a drawing of the transfers
//
// An alarm list with `children: true` also shows what is below the object.
//
// Phases are objects `<unit>_<phase>` of template TP_Fase below the unit (a CIP circuit is
// one too, TP_CIP, see hmi-cip.js); transfers are named
// <from>_<to>_Xfer. Conditions are the attributes IL1.. and RF1..: true = blocks, and the
// description of the attribute is the text. Every command goes through ctx.write.
'use strict';
(() => {
  const H = window.SkipperHMI;
  if (!H?.CONTROLS) return;
  const { L, tagOf, C } = H;
  const TOGGLE = 1073741824, STOP = 4194304;
  const RUNNING = 1152, HELD = 4224;
  const PHASE_ORDER = ['Prod', 'ProdCream', 'ProdCirc', 'ProdCh', 'WCirc', 'Ster', 'CIP', 'Hiber', 'Cool', 'PrTest', 'QA', 'Maint', 'Common'];

  document.head.append(Object.assign(document.createElement('style'), { textContent: `
  .fp { max-width:calc(100% - 20px); }
  .fp-wide .fp-ctl-value, .fp-wide .fp-ctl-state { display:inline-flex; width:33%; }
  .fp-ctl-batchtable .fp-body, .fp-ctl-unitboard .fp-body, .fp-ctl-parameters .fp-body, .fp-ctl-notes .fp-body, .fp-ctl-synoptic .fp-body, .fp-ctl-alarms .fp-body { width:100%; flex-basis:100%; }
  .fp-table { border-collapse:collapse; width:100%; font-variant-numeric:tabular-nums; }
  .fp-table th { text-align:left; font-weight:400; color:var(--muted); font-size:12px; padding:2px 8px; white-space:nowrap; }
  .fp-table td { padding:3px 8px; border-top:1px solid var(--line); }
  .fp-table td.n { text-align:right; white-space:nowrap; font-weight:600; }
  .fp-table td.first { color:var(--muted); white-space:nowrap; }
  .fp-table .bad { color:var(--hmi-bad); }
  .ub { display:grid; gap:8px 12px; width:100%; align-items:start; grid-template-columns:minmax(0,1fr) minmax(0,1.2fr) minmax(0,1fr); }
  .ub.phases { grid-template-columns:minmax(0,1fr) minmax(0,1.1fr); }
  .ub-bar { grid-column:1/-1; display:flex; gap:4px; }
  .ub-title { font-size:12px; text-transform:uppercase; letter-spacing:.05em; color:var(--muted); font-weight:600; margin-bottom:4px; display:flex; justify-content:space-between; gap:6px; }
  .fp-table th.n { text-align:right; }
  .ub-title span, .ub-title label { font-weight:400; text-transform:none; letter-spacing:0; }
  .ub-list { display:flex; flex-direction:column; gap:3px; }
  .ub-item { display:flex; gap:5px; align-items:center; padding:3px 5px; border:1px solid var(--line); border-radius:4px; background:var(--bg); cursor:pointer; min-height:32px; }
  .ub-item.on { border-color:var(--hmi-active); }
  .ub-item.run { background:color-mix(in srgb, var(--hmi-active) 22%, var(--bg)); }
  .ub-item.fault { border-color:var(--hmi-fault); }
  .ub-item.sel { outline:2px solid #2348a8; }
  .ub-ic { width:18px; text-align:center; flex:none; font-size:12px; font-weight:700; }
  .ub-name { flex:1; min-width:0; font-weight:600; }
  .ub-name small { display:block; font-weight:400; color:var(--muted); overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .ub-b { width:26px; height:24px; padding:3px; flex:none; border:1px solid var(--line); border-radius:4px; background:var(--panel); color:var(--text); cursor:pointer; }
  .ub-b svg { width:100%; height:100%; display:block; pointer-events:none; }
  .ub-b.on { background:#30353b; color:#fff; }
  .canvas .ub-b svg, .canvas svg.fp-synoptic { position:static; inset:auto; }
  .ub-b:disabled { opacity:.35; cursor:not-allowed; }
  .ub-cond { border:1px solid var(--line); border-radius:4px; padding:6px 8px; }
  .ub:not(.phases) .ub-cond { grid-column:1/-1; }
  .ub-cond .fp-phase-cmds { margin:4px 0 6px; }
  .ub-lists { display:grid; grid-template-columns:1fr 1fr; gap:4px 12px; }
  .phases .ub-lists { grid-template-columns:1fr; }
  .ub-lists h5 { margin:2px 0; font-size:12px; color:var(--muted); font-weight:600; }
  .fp-il.unknown { color:var(--muted); }
  .ub-facts { color:var(--muted); font-size:12px; }
  .fp-scroll { max-height:420px; overflow:auto; width:100%; }
  .fp-search { width:100%; font:inherit; color:var(--text); background:var(--bg); border:1px solid var(--line); border-radius:5px; padding:4px 8px; }
  .fp-noteform { display:flex; gap:6px; width:100%; }
  .fp-noteitem { width:100%; border-top:1px solid var(--line); padding:5px 0; }
  .fp-noteitem p { margin:2px 0; white-space:pre-wrap; overflow-wrap:anywhere; }
  .fp-synoptic { width:100%; max-height:460px; display:block; }
  .fp-ctl-unitboard { container-type:inline-size; }
  .fp-ctl-batchtable .fp-body { overflow-x:auto; }
  @container (max-width:640px) { .ub, .ub.phases, .ub-lists { grid-template-columns:minmax(0,1fr); } }
  ` }));

  const RELEASE = { get text() { return T('hmi.cip.release'); }, value: TOGGLE, allowedIn: [512], confirm: true };

  const ICONS = {
    play: 'M5 3l14 9-14 9z', pause: 'M5 3h5v18H5zM14 3h5v18h-5z', stop: 'M4 4h16v16H4z',
    reset: 'M12 5V1L6 6l6 5V8a5 5 0 1 1-5 5H4a8 8 0 1 0 8-8z',
    lock: 'M7 10V7a5 5 0 0 1 10 0v3h2v11H5V10zm2.5 0h5V7a2.5 2.5 0 0 0-5 0z',
    unlock: 'M7 10V7a5 5 0 0 1 9.8-1.4l-2.4.7A2.5 2.5 0 0 0 9.5 7v3H19v11H5V10z',
    eye: 'M12 5C6 5 2.5 9.5 1 12c1.5 2.5 5 7 11 7s9.5-4.5 11-7c-1.5-2.5-5-7-11-7zm0 11a4 4 0 1 1 0-8 4 4 0 0 1 0 8z',
  };
  function setIcon(b, name) {
    if (b.dataset.icon === name) return;
    b.dataset.icon = name; b.textContent = '';
    const s = H.el('svg', { viewBox: '0 0 24 24', fill: 'currentColor', 'fill-rule': 'evenodd' }, b);
    H.el('path', { d: ICONS[name] }, s);
  }
  const yes = v => v === true || (typeof v === 'number' && v !== 0);
  const templates = o => o?.templates?.length ? o.templates : o?.template ? [o.template] : [];
  const natural = (a, b) => a.localeCompare(b, undefined, { numeric: true });
  const can = (ctx, tag, v) => ctx.canWrite && (!ctx.can || ctx.can(tag, v));
  const visible = n => n.isConnected && !n.closest('[hidden]');
  const setText = (n, t) => { if (n.textContent !== t) n.textContent = t; };
  async function api(path, method, body) {
    const r = await fetch(path, { method: method || 'GET', headers: body ? { 'content-type': 'application/json' } : {}, body: body && JSON.stringify(body) });
    if (!r.ok) throw new Error(await r.text() || r.status);
    return r.status === 204 ? null : r.json();
  }

  // Transfers that match a pattern such as *_{object}_Xfer: [{ object, text }].
  function transfers(pattern, obj, ctx) {
    if (!pattern) return [];
    const esc = x => x.replace(/[.+?^${}()|[\]\\]/g, '\\$&');
    const re = new RegExp('^' + esc(pattern).replace('\\{object\\}', esc(obj)).replace(/\*/g, '(.+?)') + '$');
    return [...(ctx.objects?.keys?.() || [])].sort(natural).flatMap(n => { const m = n.match(re); return m ? [{ object: n, text: m.slice(1).join(' ') || n }] : []; });
  }
  // Phases of a unit. `only` = list of prefixes; without it all, production first.
  function phasesOf(obj, ctx, template, only) {
    const rank = p => { const i = PHASE_ORDER.indexOf(p); return i < 0 ? 99 : i; };
    return [...(ctx.objects?.values?.() || [])]
      .filter(o => (o.parent === obj || o.name === obj) && templates(o).includes(template || 'TP_Fase'))
      .map(o => { const key = o.name.startsWith(obj + '_') ? o.name.slice(obj.length + 1) : o.name; return { object: o.name, key, text: L(o, 'description') || key }; })
      .filter(p => !only?.length || only.includes(p.key))
      .sort((a, b) => rank(a.key) - rank(b.key) || natural(a.key, b.key));
  }
  // A CIP circuit that waits for its station or has it. Starting it again would give the request back.
  const requested = (object, ctx) => ['Queued', 'Selected'].some(a => yes(ctx.value(tagOf(object, a))?.v));
  // The object, everything below it and its transfers, for the alarm list.
  function below(obj, ctx) {
    const out = new Set([obj]);
    let grew = true;
    while (grew) { grew = false; for (const o of ctx.objects?.values?.() || []) if (o.parent && out.has(o.parent) && !out.has(o.name)) { out.add(o.name); grew = true; } }
    for (const p of ['*_{object}_Xfer', '{object}_*_Xfer']) for (const x of transfers(p, obj, ctx)) out.add(x.object);
    return [...out];
  }
  H.below = below;
  // Conditions in use: attributes IL<n> / RF<n> with a text.
  function conditions(object, kind, ctx) {
    const out = [];
    for (let n = 1; ; n++) {
      const t = ctx.tags?.get?.(`${object}.${kind}${n}`);
      if (!t) return out;
      const text = L(t, 'description'); if (text) out.push({ tag: t.name, text });
    }
  }
  // What last changed the state of a phase. The catalogue falls back to general step texts; those are not reasons.
  const reasonText = (v, ctx) => { const n = Number(v); return n ? textOf('TextID', n, ctx) || String(n) : ''; };
  function textOf(scope, n, ctx) {
    const t = ctx.stepText?.(scope, n);
    return t && t !== ctx.stepText('', n) ? t : '';
  }

  H.unit = { phasesOf, requested, textOf, can, yes, setText, setIcon };

  // ---------------------------------------------------------------- batch table
  H.CONTROLS.batchtable = (body, c, obj, ctx, { h, updaters }) => {
    const t = h('table', 'fp-table', undefined, body), head = h('tr', '', undefined, t);
    h('th', '', '', head);
    // A column without any address is left out: this unit does not have the value.
    const cols = (c.columns || []).filter(col => (col.attrs || []).some(a => a && (ctx.preview || ctx.tags?.get?.(tagOf(obj, a))?.address)));
    for (const col of cols) h('th', 'n', L(col, 'label'), head);
    const cells = [];
    (c.rows || []).forEach((r, i) => {
      const tr = h('tr', '', undefined, t); h('td', 'first', L(r, 'label'), tr);
      for (const col of cols) { const td = h('td', 'n', '', tr), a = col.attrs[i]; if (a) cells.push([td, col, tagOf(obj, a)]); }
    });
    updaters.push(() => {
      for (const [td, col, tag] of cells) {
        const s = ctx.value(tag), u = col.unit ?? ctx.tags?.get?.(tag)?.unit;
        const empty = !s || s.v === null || s.v === undefined || (col.zero === false && !s.v);
        setText(td, empty ? '–' : col.id ? String(s.v) : H.valueText(s, col, obj, ctx) + (u ? ' ' + u : ''));
        td.classList.toggle('bad', !!s && !s.good);
      }
    });
  };

  // ---------------------------------------------------------------- sources, phases, destinations
  H.CONTROLS.unitboard = (body, c, obj, ctx, { h, updaters }) => {
    const src = transfers(c.sources, obj, ctx), dst = transfers(c.destinations, obj, ctx);
    const phases = phasesOf(obj, ctx, c.phaseTemplate, c.phases);
    const routes = !!(c.sources || c.destinations);
    const box = h('div', 'ub' + (routes ? '' : ' phases'), undefined, body);
    let next = false, sel = null, all = false, drawn = '';
    const rows = [];

    const button = (parent, icon, title, fn) => { const b = h('button', 'ub-b', undefined, parent); setIcon(b, icon); b.title = title; b.setAttribute('aria-label', title); b.onclick = ev => { ev.stopPropagation(); fn(); }; return b; };
    const pick = x => { sel = x; drawn = ''; update(); };
    const item = (parent, x) => {
      const r = h('div', 'ub-item', undefined, parent), ic = h('span', 'ub-ic', '', r), name = h('span', 'ub-name', x.text, r);
      const sub = h('small', '', '', name); r.title = x.object; r.onclick = () => pick(x);
      return { x, r, ic, sub };
    };
    // `still`: checked again after the dialog, because the state can change while it is open.
    const send = (x, value, text, confirm, still) => ctx.write(tagOf(x.object, x.cmd), value, { text: `${x.text}: ${text}`, confirm, still });
    // Acquired, selected or in the queue: the toggle gives the transfer back.
    const taken = x => ['Acquired', 'Geselecteerd', 'Gevraagd'].some(a => yes(val(x.object, a)));
    const sendPhase = (x, m) => send(x, m.value, L(m, 'text'), !!m.confirm, () => allowed(x, m, Number(val(x.object, 'State'))));

    if (routes) {
      const bar = h('div', 'ub-bar', undefined, box);
      const tabs = [false, true].map(n => { const b = h('button', 'fp-btn', T(n ? 'hmi.unit.next_batch' : 'hmi.unit.this_batch'), bar); b.onclick = () => { next = n; update(); }; return b; });
      updaters.push(() => tabs.forEach((b, i) => b.classList.toggle('on', next === !!i)));
    }
    const column = (title, list, plan) => {
      const col = h('div', '', undefined, box), hd = h('div', 'ub-title', title, col), pl = h('span', '', '', hd), ul = h('div', 'ub-list', undefined, col);
      if (plan) updaters.push(() => { const v = ctx.value(tagOf(obj, plan[next ? 1 : 0]))?.v; setText(pl, v ? T('hmi.unit.planned', { tank: v }) : ''); });
      if (!list.length) h('div', 'fp-note', T('hmi.unit.none'), ul);
      for (const it of list) {
        const x = Object.assign({ cmd: 'Commando', kind: 'xfer' }, it), row = item(ul, x);
        row.lock = button(row.r, 'unlock', T('hmi.unit.request'), () => { const was = taken(x); send(x, TOGGLE, row.lock.title, true, () => taken(x) === was && !row.lock.disabled); });
        row.stop = button(row.r, 'stop', T('hmi.unit.stop'), () => send(x, STOP, T('hmi.unit.stop'), true, () => !row.stop.disabled));
        button(row.r, 'eye', T('hmi.unit.show_conditions'), () => pick(x));
        rows.push(row);
      }
    };
    const command = v => H.TP_COMMANDS.find(m => m.value === v);
    const play = s => s === HELD ? command(524288) : command(65536);
    const phaseColumn = () => {
      const col = h('div', '', undefined, box); h('div', 'ub-title', T('hmi.unit.phases'), col);
      const ul = h('div', 'ub-list', undefined, col);
      if (!phases.length) h('div', 'fp-note', T('hmi.unit.no_phases'), ul);
      for (const it of phases) {
        const x = Object.assign({ cmd: 'C', kind: 'phase', cip: templates(ctx.objects?.get?.(it.object)).includes('TP_CIP') }, it), row = item(ul, x);
        const go = cm => () => { const m = cm(row.state); if (m) sendPhase(x, m); };
        row.btns = [[() => row.play, 'play'], [() => command(262144), 'pause'], [() => x.cip && row.state === 512 && requested(x.object, ctx) ? RELEASE : command(STOP), 'stop']].map(([cm, icon]) => [button(row.r, icon, '', go(cm)), cm]);
        rows.push(row);
      }
    };
    if (c.sources) column(T('hmi.unit.source'), src, c.planned && [c.planned[0], c.planned[2]]);
    phaseColumn();
    if (c.destinations) column(T('hmi.unit.destination'), dst, c.planned && [c.planned[1], c.planned[3]]);
    sel = rows.find(r => r.x.kind === 'phase')?.x || rows[0]?.x || null;

    // Conditions of the picked phase or transfer.
    const cond = h('div', 'ub-cond', undefined, box), hd = h('div', 'ub-title', '', cond), ttl = h('b', '', '', hd);
    const lab = h('label', '', undefined, hd), cb = h('input', '', undefined, lab); cb.type = 'checkbox'; lab.append(' ' + T('hmi.unit.all'));
    cb.onchange = () => { all = cb.checked; drawn = ''; update(); };
    const facts = h('div', 'ub-facts', '', cond), cmds = h('div', 'fp-phase-cmds', undefined, cond), lists = h('div', 'ub-lists', undefined, cond);
    const cmdBtns = H.TP_COMMANDS.map(m => { const b = h('button', 'fp-btn' + (m.danger ? ' danger' : ''), L(m, 'text'), cmds); b.onclick = () => sendPhase(sel, m); return [b, m]; });
    // Why no command works here (no right, or not a simulation), instead of only grey buttons.
    const whyLine = h('div', 'fp-note', '', cond); cmds.after(whyLine);

    const val = (o, a) => ctx.value(tagOf(o, a))?.v;
    const allowed = (x, m, state) => !!m && !(x.cip && m.value === 65536 && (requested(x.object, ctx) || !val(x.object, 'Program'))) && (m.allowedIn || []).includes(state) && !(m.interlocked && val(x.object, 'IL') !== false) && can(ctx, tagOf(x.object, x.cmd), m.value);
    const stateName = s => { const f = H.TP_STATES.find(y => y.value === Number(s)); return f ? L(f, 'text') : s === undefined || s === null ? '–' : String(s); };

    function updateRow(row) {
      const { x, r, ic, sub } = row, v = a => val(x.object, a);
      r.classList.toggle('sel', x === sel);
      if (x.kind === 'phase') {
        const s = Number(v('State')), step = v('StepNo');
        row.state = s; row.play = play(s);
        r.classList.toggle('run', s === RUNNING); r.classList.toggle('fault', yes(v('RF')) || s === 8192);
        setText(ic, s === RUNNING ? '▶' : s === HELD ? '❚❚' : s === 2048 ? '✓' : s === 8192 || s === 16384 ? '■' : yes(v('IL')) ? '⛔' : '');
        const st = step === undefined || step === null ? '' : ctx.stepText?.(x.object, step) || (Number(step) ? String(step) : '');
        const wait = x.cip && s === 512 && requested(x.object, ctx) ? T(yes(v('Selected')) ? 'hmi.cip.selected' : 'hmi.cip.queued', { place: v('QueuePlace') || '–' }) : '';
        setText(sub, [wait || stateName(v('State')), s === RUNNING || s === HELD ? st : ''].filter(Boolean).join(' · '));
        // After a stop the first button resets the phase.
        const reset = command(131072), needsReset = reset.allowedIn.includes(s);
        if (needsReset) row.play = reset;
        row.btns.forEach(([b, cm], i) => { const m = cm(); b.disabled = !allowed(x, m, s); b.title = L(m, 'text'); b.setAttribute('aria-label', b.title); if (!i) setIcon(b, needsReset ? 'reset' : 'play'); });
        return;
      }
      const run = yes(v('Actief')), held = yes(v('Held')), acq = taken(x), blocked = v('Interlock') !== false, prio = v('Volgorde');
      const on = next ? yes(v('Gevraagd')) : yes(v('Geselecteerd')) || run || held;
      r.classList.toggle('on', on); r.classList.toggle('run', run && !next); r.classList.toggle('fault', yes(v('Storing')));
      setText(ic, yes(v('Storing')) ? '⚠' : !next && held ? '❚❚' : !next && run ? '▶' : on ? (prio ? String(prio) : '●') : blocked && !acq ? '⛔' : '');
      const f = n => H.fmtValue(n, { decimals: 0 }), amount = v('Hoeveelheid'), target = v('Doel');
      setText(sub, on && (amount || target) ? `${f(amount ?? 0)} / ${f(target ?? 0)}` : '');
      setIcon(row.lock, acq ? 'lock' : 'unlock'); row.lock.classList.toggle('on', acq);
      row.lock.title = T(acq ? 'hmi.unit.release' : 'hmi.unit.request'); row.lock.setAttribute('aria-label', row.lock.title);
      const tag = tagOf(x.object, x.cmd);
      row.lock.disabled = !can(ctx, tag, TOGGLE) || (blocked && !acq);
      row.stop.disabled = !can(ctx, tag, STOP) || !(run || held);
    }
    function updateConditions() {
      cond.hidden = !sel; if (!sel) return;
      const o = sel.object, v = a => val(o, a), phase = sel.kind === 'phase';
      setText(ttl, T('hmi.unit.conditions', { name: sel.text }));
      cmds.hidden = !phase;
      const tag = tagOf(o, sel.cmd), values = phase ? H.TP_COMMANDS.map(m => m.value) : [TOGGLE, STOP];
      setText(whyLine, ctx.why && !values.some(n => can(ctx, tag, n)) ? ctx.why(tag, values[0]) || '' : ''); whyLine.hidden = !whyLine.textContent;
      if (phase) for (const [b, m] of cmdBtns) b.disabled = !allowed(sel, m, Number(v('State')));
      const why = reasonText(v('Reason'), ctx), time = v('RemTime'), amount = v('RemAmount');
      setText(facts, [
        phase && time > 0 && T('hmi.unit.time_left', { value: H.fmtValue(time, { decimals: 0 }) }),
        phase && amount > 0 && T('hmi.unit.amount_left', { value: H.fmtValue(amount, { decimals: 0 }) }),
        why && T('hmi.unit.last_reason', { text: why }),
      ].filter(Boolean).join(' · '));
      const groups = [['IL', 'Interlock', 'hmi.unit.interlocks'], ['RF', 'RF', 'hmi.unit.running_faults']].map(([kind, sum, title]) => {
        const list = conditions(o, kind, ctx).map(it => { const s = ctx.value(it.tag); return Object.assign(it, { st: !s || !s.good || s.v === null || s.v === undefined ? 'unknown' : yes(s.v) ? 'bad' : 'ok' }); });
        // Programs without texts still have the summary bit.
        if (!list.length) { const s = ctx.value(tagOf(o, phase ? kind : sum)); list.push({ text: T('hmi.unit.no_texts'), st: !s?.good ? 'unknown' : yes(s.v) ? 'bad' : 'ok' }); }
        return { title: T(title), list };
      });
      const key = JSON.stringify([o, all, groups]);
      if (key === drawn) return; drawn = key;
      lists.textContent = '';
      for (const g of groups) {
        const col = h('div', '', undefined, lists); h('h5', '', g.title, col);
        const shown = g.list.filter(i => all || i.st !== 'ok');
        if (!shown.length) h('div', 'fp-il ok', '✓ ' + T('hmi.fp.il_all_ok'), col);
        for (const i of shown) h('div', 'fp-il ' + i.st, { ok: '✓ ', bad: '⛔ ', unknown: '? ' }[i.st] + i.text, col);
      }
    }
    let ready = false;
    const paint = () => { rows.forEach(updateRow); updateConditions(); };
    updaters.push(paint); ready = true;
    function update() { if (ready) updaters.forEach(f => f()); }
  };

  // ---------------------------------------------------------------- alarms of the unit and what is below it
  H.CONTROLS.alarmtree = (body, c, obj, ctx, { h, updaters, closers }) => {
    const names = below(obj, ctx);
    if (window.SkipperAlarms?.list) {
      const box = h('div', '', undefined, body); box.style.cssText = `width:100%;height:${c.height || 320}px`;
      let v = null;
      updaters.push(() => { if (visible(box)) v ||= window.SkipperAlarms.list(box, { objects: names }); });
      closers.push(() => v?.destroy?.());
      return;
    }
    const list = h('div', 'fp-scroll', undefined, body);
    let drawn = null;
    updaters.push(() => {
      const as = names.flatMap(n => (ctx.alarms?.(n) || []).map(a => [n, a])).sort((a, b) => (a[1].priority || 999) - (b[1].priority || 999));
      const key = JSON.stringify(as); if (key === drawn) return; drawn = key;
      list.textContent = '';
      if (!as.length) h('span', 'fp-muted', T('hmi.fp.no_alarms'), list);
      for (const [n, a] of as) { const r = h('div', 'fp-alarm', undefined, list); h('span', 'prio p' + (window.SkipperAlarms?.classOf(a.priority) || 1), String(a.priority || ''), r); h('b', '', ` ${n} `, r); h('span', '', L(a, 'message') || a.alarm, r); }
    });
  };

  // ---------------------------------------------------------------- parameters
  H.CONTROLS.parameters = (body, c, obj, ctx, { h, updaters }) => {
    const of = H.fill(c.object || '{object}_Par', { object: obj });
    const list = [...(ctx.tags?.values?.() || [])].filter(t => t.name.startsWith(of + '.')).sort((a, b) => natural(a.name, b.name));
    if (!list.length) { h('div', 'fp-note', T('hmi.unit.no_parameters', { object: of }), body); return; }
    const find = h('input', 'fp-search', undefined, body); find.type = 'search'; find.placeholder = T('hmi.unit.search'); find.setAttribute('aria-label', find.placeholder);
    const table = h('table', 'fp-table', undefined, h('div', 'fp-scroll', undefined, body));
    const rows = list.map(t => {
      const tr = h('tr', '', undefined, table), attr = t.name.slice(of.length + 1), text = L(t, 'description');
      h('td', '', attr, tr); h('td', 'first', text, tr).style.whiteSpace = 'normal';
      return { t, tr, v: h('td', 'n', '–', tr), key: `${attr} ${text}`.toLowerCase() };
    });
    find.oninput = () => { const w = find.value.toLowerCase().split(/\s+/).filter(Boolean); for (const r of rows) r.tr.hidden = !w.every(x => r.key.includes(x)); };
    updaters.push(() => {
      if (!visible(table)) return;
      for (const r of rows) { const s = ctx.value(r.t.name); setText(r.v, s ? H.fmtValue(s.v, {}) + (r.t.unit ? ' ' + r.t.unit : '') : '–'); r.v.classList.toggle('bad', !!s && !s.good); }
    });
  };

  // ---------------------------------------------------------------- notes (the notes of the trend tool)
  H.CONTROLS.notes = (body, c, obj, ctx, { h, updaters }) => {
    const form = h('div', 'fp-noteform', undefined, body), inp = h('textarea', 'fp-search', undefined, form), add = h('button', 'fp-btn', T('hmi.unit.add_note'), form);
    inp.rows = 2; inp.maxLength = 2000; inp.placeholder = T('hmi.unit.note_ph', { object: obj }); inp.setAttribute('aria-label', inp.placeholder);
    form.hidden = !ctx.canWrite;
    const list = h('div', 'fp-scroll', undefined, body), err = h('div', 'err', '', body);
    const mine = n => n.tag && (n.tag === obj || n.tag.startsWith(obj + '.') || n.tag.startsWith(obj + '_'));
    const run = async fn => { try { err.textContent = ''; await fn(); } catch (e) { err.textContent = e.message; } };
    async function load() {
      const to = new Date(Date.now() + 60000), from = new Date(to - (c.days || 90) * 86400000);
      const notes = (await api(`/api/trend/notes?from=${encodeURIComponent(from.toISOString())}&to=${encodeURIComponent(to.toISOString())}`)).filter(mine).reverse();
      list.textContent = '';
      if (!notes.length) h('div', 'fp-note', T('hmi.unit.no_notes', { count: c.days || 90 }), list);
      for (const n of notes) {
        const d = h('div', 'fp-noteitem', undefined, list), top = h('div', 'ub-title', undefined, d);
        h('span', '', [new Date(n.t).toLocaleString(I18n.locale), n.user, n.tag === obj ? '' : n.tag].filter(Boolean).join(' · '), top);
        if (n.can_delete && ctx.canWrite) { const x = h('button', 'fp-btn', T('hmi.unit.delete_note'), top); x.onclick = () => run(async () => { await api('/api/trend/notes/' + n.id, 'DELETE'); await load(); }); }
        h('p', '', n.text, d);
      }
    }
    add.onclick = () => run(async () => {
      const text = inp.value.trim(); if (!text) return;
      add.disabled = true;
      try { await api('/api/trend/notes', 'POST', { ts: new Date().toISOString(), tag: obj, text }); inp.value = ''; await load(); } finally { add.disabled = false; }
    });
    let loaded = false;
    updaters.push(() => { if (loaded || !visible(list)) return; loaded = true; run(load); });
  };

  // ---------------------------------------------------------------- synoptic
  // Drawing of the transfers for a unit without its own display.
  function drawing(obj, ctx) {
    const src = transfers('*_{object}_Xfer', obj, ctx), dst = transfers('{object}_*_Xfer', obj, ctx);
    const n = Math.max(src.length, dst.length, 1), row = 40, height = Math.max(240, n * row + 40), mid = height / 2;
    const elements = [], active = [];
    const add = e => elements.push(Object.assign({ id: 'e' + elements.length, layer: 'l' }, e));
    const side = (list, x, x1, x2) => list.forEach((t, i) => {
      const y = mid + (i - (list.length - 1) / 2) * row;
      const points = x < x1 ? [[x + 150, y], [x1, y], [x1, mid], [x2, mid]] : [[x2, mid], [x1, mid], [x1, y], [x, y]];
      add({ type: 'line', points, stroke: '@shade', sw: 3 });
      // On top of every grey line, as they share the last part.
      active.push({ type: 'line', object: t.object, points, stroke: C.on, sw: 4, visibleWhen: [{ attr: 'Actief', op: '==', value: true }] });
      add({ type: 'button', x, y: y - 14, w: 150, h: 28, text: t.text, action: { type: 'faceplate', object: t.object } });
    });
    side(src, 20, 230, 320); side(dst, 730, 670, 580);
    active.forEach(add);
    add({ type: 'rect', x: 320, y: mid - 70, w: 260, h: 140, fill: C.fill, stroke: C.line, sw: 2 });
    add({ type: 'text', x: 450, y: mid - 38, text: obj, size: 20, anchor: 'middle', bold: true });
    add({ type: 'value', tag: obj + '.Prod_State', x: 340, y: mid - 18, w: 220, h: 26, size: 15, format: '{value}', align: 'middle', map: H.TP_STATES });
    add({ type: 'value', tag: obj + '.Actual', x: 340, y: mid + 18, w: 220, h: 26, size: 15, format: '{value} {unit}', align: 'middle', decimals: 0 });
    return { title: obj, width: 900, height, layers: [{ id: 'l', name: 'l' }], elements };
  }
  H.CONTROLS.synoptic = (body, c, obj, ctx, { h, updaters }) => {
    const svg = H.el('svg', { class: 'fp-synoptic' }, body), err = h('div', 'fp-note', '', body);
    let view = null, doc = null, started = false;
    const shown = new Map(); // tag -> value as drawn
    async function load() {
      const tpls = templates(ctx.objects?.get?.(obj));
      let name = c.display || '';
      if (!name) {
        const docs = (await api('/api/hmi/list')).docs.filter(d => d.kind === 'display' && d.released && d.templates?.length);
        name = tpls.map(t => docs.find(d => d.templates[0] === t)).find(Boolean)?.name;
      }
      doc = name ? (await api('/api/hmi/doc?kind=display&name=' + encodeURIComponent(name))).doc : null;
      const own = Object.assign({}, ctx, { layerVisible: undefined, selected: undefined });
      if (!doc) { doc = drawing(obj, ctx); err.textContent = T('hmi.unit.no_display', { template: tpls[0] || '' }); } else doc = JSON.parse(JSON.stringify(doc).replaceAll('{me}', JSON.stringify(obj).slice(1, -1)));
      view = H.renderDisplay(svg, doc, own);
      for (const e of doc.elements) for (const t of H.depsOf(e, ctx.lib)) shown.set(t, ctx.value(t)?.v);
    }
    svg.addEventListener('click', ev => {
      const g = ev.target.closest('.hmi-click'), e = g && doc?.elements.find(x => x.id === g.dataset.id); if (!e || !ctx.click) return;
      ctx.click(e, ev);
    });
    updaters.push(() => {
      if (!visible(svg)) return;
      if (!started) { started = true; load().catch(e => { err.textContent = e.message; }); } else if (view) {
        const changed = [...shown.keys()].filter(t => shown.get(t) !== ctx.value(t)?.v);
        for (const t of changed) shown.set(t, ctx.value(t)?.v);
        if (changed.length) view.redraw(changed);
      }
    });
  };

  // ---------------------------------------------------------------- the faceplate
  const nl = (label, dutch) => ({ label, label_i18n: { nl: dutch } });
  const col = (label, dutch, attrs, extra) => Object.assign(nl(label, dutch), { attrs, decimals: 0 }, extra);
  // A number that is a name: no thousands separator, and 0 = none.
  const ident = { id: true, zero: false };
  const tab = (title, dutch, controls) => ({ title, title_i18n: { nl: dutch }, controls });
  H.BUILTIN_FACEPLATES['TP Unit'] = {
    title: '{object}', appliesTo: ['TP_Unit'], builtin: true, tabs: true, width: 940,
    header: [{ id: 'h1', type: 'batchtable',
      rows: [nl('Running', 'Huidig'), nl('Queued', 'Wachtrij'), nl('Queued 2', 'Wachtrij 2')],
      columns: [
        col('Batch id', 'Batch-id', ['BatchID', 'BatchIDQue'], ident),
        col('Recipe', 'Recept', ['Recipe', 'RecipeQue', 'RecipeQue2'], ident),
        col('Material', 'Materiaal', ['Material', 'MaterialQue', 'MaterialQue2'], ident),
        col('Material 2', 'Materiaal 2', ['Material2', 'Material2Que', 'Material2Que2'], ident),
        col('Target', 'Doel', ['Target', 'TargetQue']), col('Actual', 'Werkelijk', ['Actual']),
        col('Dosing target', 'Doel dosering', ['Target2', 'Target2Que']), col('Actual 2', 'Werkelijk 2', ['Actual2'])] }],
    sections: [
      tab('Production', 'Productie', [
        { id: 'c1', type: 'unitboard', sources: '*_{object}_Xfer', destinations: '{object}_*_Xfer', phases: ['Prod', 'ProdCream'], planned: ['SourceTank', 'DestTank', 'SourceTankQue', 'DestTankQue'] },
        { id: 'c2', type: 'value', ...nl('Fill ratio', 'Vulgraad'), attr: 'FillRatio', decimals: 0 },
        { id: 'c3', type: 'value', ...nl('Product time', 'Producttijd'), attr: 'ActualProductTime', duration: 'min' },
        { id: 'c4', type: 'value', ...nl('Cleaned time', 'Schoontijd'), attr: 'RemainTimeCleaned', duration: 'h' },
        { id: 'c5', type: 'value', label: 'Work id', label_i18n: { nl: 'Work-id' }, attr: 'WorkID', decimals: 0 },
        { id: 'c6', type: 'state', ...nl('Queue', 'Wachtrij'), map: [
          { when: [{ attr: 'BatchPause', op: '==', value: true }], text: 'Paused', text_i18n: { nl: 'Gepauzeerd' }, color: C.paused },
          { when: [{ attr: 'BatchQueued', op: '==', value: true }], text: 'Batch queued', text_i18n: { nl: 'Batch in wachtrij' } },
          { when: [], text: 'Empty', text_i18n: { nl: 'Leeg' } }] },
      ]),
      tab('Phases', 'Fases', [{ id: 'c7', type: 'unitboard' }]),
      tab('CIP', 'CIP', [{ id: 'c13', type: 'cip' }, { id: 'c14', type: 'unitboard', phaseTemplate: 'TP_CIP' }]),
      tab('Parameters', 'Parameters', [{ id: 'c8', type: 'parameters', object: '{object}_Par' }]),
      tab('Alarms', 'Alarmen', [{ id: 'c9', type: 'alarms', children: true }]),
      tab('Notes', 'Notities', [{ id: 'c10', type: 'notes' }]),
      tab('Trends', 'Trends', [{ id: 'c11', type: 'trend', inline: true, attrs: ['Actual', 'Target', 'FillRatio'], step: 'Prod_StepNo', span_s: 28800 }]),
      tab('Synoptic', 'Synoptic', [{ id: 'c12', type: 'synoptic' }]),
    ],
  };

  // ---------------------------------------------------------------- editor: names, start values and fields
  H.UNIT_CONTROLS = () => [['batchtable', T('hmie.unit.batchtable')], ['unitboard', T('hmie.unit.unitboard')], ['cip', T('hmie.unit.cip')], ['parameters', T('hmie.unit.parameters')], ['notes', T('hmie.unit.notes')], ['synoptic', T('hmie.unit.synoptic')]];
  H.newUnitControl = type => {
    const all = H.BUILTIN_FACEPLATES['TP Unit'], c = all.header.concat(...all.sections.map(s => s.controls)).find(x => x.type === type);
    return c && JSON.parse(JSON.stringify(c));
  };
  // Simple fields; `list` ones are comma separated. The table of a batchtable is edited as JSON.
  H.UNIT_FIELDS = () => ({
    batchtable: [['rows', T('hmie.unit.rows'), 'json'], ['columns', T('hmie.unit.columns'), 'json']],
    unitboard: [['sources', T('hmi.unit.source'), 'text'], ['destinations', T('hmi.unit.destination'), 'text'], ['phases', T('hmie.unit.only_phases'), 'list']],
    parameters: [['object', T('hmie.unit.of_object'), 'text']],
    notes: [['days', T('hmie.unit.days'), 'num']],
    synoptic: [['display', T('hmie.unit.display'), 'text']],
  });
})();
