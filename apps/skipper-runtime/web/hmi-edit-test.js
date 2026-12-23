// Test values in the display editor: draw the display as the operator sees it, with live
// values from the runtime and/or values you set yourself (a valve on fault, a tank at
// 80 %), without a PLC. Nothing is written. Loaded after hmi-edit-shell.js; the editor's
// draw() asks window.hmiTestCtx() for the context to draw with.
'use strict';
(() => {
  let on = false, live = true;
  const manual = new Map(); // tag -> value
  const sample = tag => manual.has(tag) ? { v: manual.get(tag), good: true } : live ? values.get(tag) : undefined;
  window.hmiTestCtx = () => {
    if (!on || kind !== 'display') return null;
    return Object.assign({}, ctxEditor, { editor: false, lib, value: sample, alarms: () => [], layerVisible: l => !l.editorHidden && l.visible !== false });
  };

  document.head.append(h('style', {}, `
  .canvas.testing { outline:3px solid #e8780c; outline-offset:-3px; }
  .canvas.testing::after { content:attr(data-test); position:absolute; top:8px; left:50%; transform:translateX(-50%); background:#e8780c; color:#fff; padding:2px 10px; border-radius:10px; font-size:12px; pointer-events:none; }
  #b-test.on { background:#e8780c; color:#fff; border-color:#e8780c; }
  .tv { padding:4px 8px 16px; }
  .tv .obj-h { font-weight:600; margin:10px 0 2px; }
  .tv .r { display:grid; grid-template-columns:1fr 70px 90px; gap:4px; align-items:center; padding:1px 0; }
  .tv .r .n { overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .tv .r .lv { color:var(--muted); font-size:11px; text-align:right; font-variant-numeric:tabular-nums; overflow:hidden; }
  .tv .r.set .n { color:#b35a00; font-weight:600; }
  .tv .r input, .tv .r select { width:100%; }
  .tv .bar2 { display:flex; gap:6px; align-items:center; flex-wrap:wrap; margin:6px 0; }
  `));

  // Toggle button next to Preview, and a tab on the right.
  // Built before the translations load: texts come in through data-i18n.
  const btn = h('button', { id: 'b-test', class: 'canvas-only', 'data-i18n-title': 'hmie.test.tip', onclick: () => setOn(!on) }, '▶ ', h('span', { 'data-i18n': 'hmie.test.button' }, 'Test'));
  $('#b-preview').after(btn);
  const tabBtn = h('button', { 'data-t': 'test', 'data-i18n': 'hmie.test.tab', onclick: () => window.wsSetTab?.('test') }, 'Test values');
  const pane = h('div', { class: 'ws-pane', 'data-p': 'test', hidden: true }, h('div', { class: 'tv', id: 'tv' }));
  $('#ws-tabs')?.append(tabBtn); $('#ws-tabs')?.parentElement.append(pane);

  function setOn(v) {
    on = v && kind === 'display';
    btn.classList.toggle('on', on);
    $('#canvas').classList.toggle('testing', on); $('#canvas').dataset.test = T('hmie.test.badge');
    if (on) window.wsSetTab?.('test');
    draw(); renderPanel();
  }

  // Tags the display reads, by object.
  function usedTags() {
    const d = new Set();
    for (const e of doc?.elements || []) for (const t of H.depsOf(e, lib)) if (t) d.add(t);
    for (const g of Object.values(doc?.groups || {})) for (const c of g.visibleWhen || []) { if (c.expr === undefined) d.add(c.tag || (g.object ? g.object + '.' + c.attr : c.attr)); }
    return [...d].filter(t => !t.includes('{')).sort((a, b) => a.localeCompare(b, 'nl', { numeric: true }));
  }
  const fmt = s => !s || s.v === undefined || s.v === null ? '–' : typeof s.v === 'number' ? (Number.isInteger(s.v) ? String(s.v) : s.v.toFixed(2)) : String(s.v);
  function renderPanel() {
    const box = $('#tv'); if (!box) return; box.textContent = '';
    if (kind !== 'display' || !doc) return;
    box.append(h('div', { class: 'bar2' },
      h('button', { class: on ? 'pri' : '', onclick: () => setOn(!on) }, on ? T('hmie.test.stop') : '▶ ' + T('hmie.test.button')),
      h('label', {}, (() => { const c = h('input', { type: 'checkbox' }); c.checked = live; c.onchange = () => { live = c.checked; redraw(); renderPanel(); }; return c; })(), ' ', T('hmie.test.live')),
      h('button', { disabled: !manual.size, onclick: () => { manual.clear(); redraw(); renderPanel(); } }, T('hmie.test.reset'))));
    box.append(h('div', { class: 'help', style: 'margin:0 0 6px' }, T('hmie.test.help')));
    const list = usedTags();
    if (!list.length) box.append(h('p', { class: 'hint', style: 'padding:0' }, T('hmie.test.none')));
    let last = null;
    for (const tag of list) {
      const i = tag.lastIndexOf('.'), obj = i > 0 ? tag.slice(0, i) : '', attr = i > 0 ? tag.slice(i + 1) : tag;
      if (obj !== last) { box.append(h('div', { class: 'obj-h' }, obj || '—')); last = obj; }
      const info = tags.get(tag), isBool = info?.data_type === 'BOOL' || typeof (manual.get(tag) ?? values.get(tag)?.v) === 'boolean';
      let input;
      if (isBool) {
        input = h('select', {}, h('option', { value: '' }, '—'), h('option', { value: 'true' }, T('common.on')), h('option', { value: 'false' }, T('common.off')));
        input.value = manual.has(tag) ? String(manual.get(tag)) : '';
        input.onchange = () => { if (input.value === '') manual.delete(tag); else manual.set(tag, input.value === 'true'); changed(); };
      } else {
        input = h('input', { value: manual.has(tag) ? String(manual.get(tag)) : '', placeholder: '—' });
        input.onchange = () => { const s = input.value.trim(); if (s === '') manual.delete(tag); else manual.set(tag, parseVal(s)); changed(); };
      }
      box.append(h('div', { class: 'r' + (manual.has(tag) ? ' set' : ''), title: tag }, h('span', { class: 'n' }, attr), h('span', { class: 'lv', 'data-tag': tag, title: T('hmie.test.live_value') }, fmt(values.get(tag))), input));
    }
  }
  function changed() { if (!on) setOn(true); else redraw(); renderPanel(); }
  function redraw() { if (on) draw(); }
  // Live values: refresh the drawing and the live column every second.
  setInterval(() => {
    if (!on || kind !== 'display') return;
    if (live && !drag && !drawing) draw();
    document.querySelectorAll('#tv .lv').forEach(n => { n.textContent = fmt(values.get(n.dataset.tag)); });
  }, 1000);
  // Follow the editor: a new document or kind ends test mode; edits keep the panel current.
  const wrap = (fnName, after) => { const orig = window[fnName]; window[fnName] = function (...a) { const r = orig.apply(this, a); after(r, a); return r; }; };
  wrap('showKind', () => { if (on && kind !== 'display') setOn(false); tabBtn.hidden = kind !== 'display'; renderPanel(); });
  wrap('openDoc', r => { Promise.resolve(r).then(() => { manual.clear(); if (on) setOn(false); renderPanel(); }); });
  wrap('updateState', () => { if (!pane.hidden) renderPanelSoon(); });
  let t = null; const renderPanelSoon = () => { if (!t) t = setTimeout(() => { t = null; renderPanel(); }, 300); };
})();
