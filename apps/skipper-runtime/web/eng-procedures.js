// Engineering screen: a request to a database that runs on command, under the text of the
// request (device-fetch.js): may it change data, which right and confirmation, and what
// starts it by itself. The server (skipper-model, procedure.rs) has the last word.
(() => {
  'use strict';
  const t = (key, args) => I18n.t('procedures.' + key, args);
  const LEVELS = ['none', 'confirm', 'password', 'second'], WHEN = ['change', 'true', 'interval', 'daily'];
  const WHAT = { change: ['tag', 'me.State'], true: ['condition', 'me.State == 5 and me.Level > 80'], interval: ['every_s', '60'], daily: ['at', '06:00'] };
  const options = (list, now, label) => list.map(k => `<option value="${k}" ${k === now ? 'selected' : ''}>${esc(label(k))}</option>`).join('');

  // The values in a text, as `pieces` on the server finds them.
  function needs(text, sql = true) {
    const skip = sql ? /'[^']*'|"[^"]*"|--[^\n]*|\/\*[\s\S]*?\*\// : /(?!)/;
    const found = new Map();
    const both = new RegExp(`${skip.source}|\\{\\s*([\\p{L}_][\\p{L}\\p{N}_.-]*)(\\??)\\s*\\}`, 'gu');
    for (const m of String(text || '').matchAll(both)) if (m[1]) found.set(m[1], (found.get(m[1]) ?? true) && !!m[2]);
    const names = [...found.keys()];
    return {
      object: names.some(n => n === 'me' || n.startsWith('me.')),
      given: names.filter(n => n !== 'me' && !n.includes('.')).map(name => ({ name, optional: found.get(name) })),
    };
  }

  const cell = (label, input, hint) => `<div style="display:grid;gap:3px" title="${esc(hint || '')}"><label style="margin:0">${esc(label)}</label>${input}</div>`;
  function start(s, need) {
    const [key, eg] = WHAT[s.on];
    return `<div data-start style="border:1px solid var(--line);border-radius:6px;padding:4px 8px 8px;margin-top:6px"><div style="display:flex;gap:8px;align-items:end;flex-wrap:wrap">
        ${cell(t('on'), `<select data-r="on" data-redraw>${options(WHEN, s.on, k => t('when.' + k))}</select>`)}
        <div style="flex:1;min-width:200px;display:grid;gap:3px"><label style="margin:0">${esc(t('what.' + s.on))}</label><input style="width:100%;box-sizing:border-box" data-r="what" value="${esc(s[key] ?? '')}" placeholder="${eg}"></div>
        ${cell(t('for'), `<input data-r="for" value="${esc(s.for || '')}" style="width:160px" placeholder="${need.object ? 'PL100100' : ''}">`, t('for_help'))}
        ${cell(t('wait'), `<input data-r="wait" type="number" min="0" step="any" class="num" style="width:80px" value="${(s.wait_ms || 0) / 1000}">`, t('wait_help'))}
        <button type="button" class="btn small danger" data-run="remove">✕</button></div>
      ${need.given.length ? `<div style="display:flex;gap:8px;flex-wrap:wrap;margin-top:6px">${need.given.map(g => cell(g.name + (g.optional ? '' : ' *'), `<input data-with="${esc(g.name)}" value="${esc(s.with?.[g.name] ?? '')}" placeholder="{me.BatchId}" style="width:180px">`)).join('')}</div>` : ''}</div>`;
  }

  /** Under the text of a request. */
  function fields(r) {
    const run = r.run, need = needs(r.text);
    return `<div data-run-box style="margin:4px 0 12px"><div style="display:flex;gap:12px;align-items:end;flex-wrap:wrap">
        ${cell(t('mode'), `<select data-r="mode" data-redraw>${options(['scan', 'command'], run ? 'command' : 'scan', k => t('mode_' + k))}</select>`)}
        ${run ? `${cell(t('function'), `<input data-r="function" value="${esc(run.function || 'procedure.run')}" style="width:170px">`, T('eng.operate.help'))}
        ${cell(T('eng.operate.confirm'), `<select data-r="confirm">${options(LEVELS, run.confirm || 'none', k => T('operate.level.' + k))}</select>`)}
        <label style="display:inline-flex;gap:6px;align-items:center;margin:0 0 6px"><input type="checkbox" data-r="writes" style="width:auto" ${run.writes ? 'checked' : ''}> ${esc(t('writes'))}</label>` : ''}</div>
      ${run ? `<div style="margin-top:6px"><b>${esc(t('starts'))}</b> <button type="button" class="btn small sec" data-run="add">${esc(t('start_add'))}</button> <span class="muted">${esc(run.start?.length ? need.given.length ? t('values_help') : '' : t('starts_none'))}</span>${(run.start || []).map(s => start(s, need)).join('')}</div>` : ''}</div>`;
  }

  /** `{ run }` as the server stores it; nothing for a request that goes with the scan. */
  function read(tr) {
    const box = tr.querySelector('[data-run-box]'), v = k => box.querySelector(`[data-r=${k}]`);
    if (!box || v('mode').value !== 'command') return {};
    const run = { writes: false, function: 'procedure.run', confirm: 'none' };
    if (v('function')) Object.assign(run, { writes: v('writes').checked, function: v('function').value.trim() || 'procedure.run', confirm: v('confirm').value });
    const start = [...box.querySelectorAll('[data-start]')].map(d => {
      const f = k => d.querySelector(`[data-r=${k}]`).value.trim(), on = f('on'), was = f('what');
      const filled = [...d.querySelectorAll('[data-with]')].filter(i => i.value.trim() !== '').map(i => [i.dataset.with, i.value.trim()]);
      const wait = Math.round(Math.max(0, +f('wait') || 0) * 1000);
      return {
        on, [WHAT[on][0]]: on === 'interval' ? Math.max(0, Math.round(+was || 0)) : was,
        ...(f('for') ? { for: f('for') } : {}), ...(wait ? { wait_ms: wait } : {}),
        ...(filled.length ? { with: Object.fromEntries(filled) } : {}),
      };
    });
    if (start.length) run.start = start;
    return { run };
  }

  function redraw(tr, change) {
    const r = { text: tr.querySelector('[data-f=text]').value, ...read(tr) };
    change?.(r.run);
    tr.querySelector('[data-run-box]').outerHTML = fields(r);
  }
  document.addEventListener('click', ev => {
    const b = ev.target.closest?.('[data-run]'); if (!b) return;
    const tr = b.closest('tr[data-request]'), at = [...tr.querySelectorAll('[data-start]')].indexOf(b.closest('[data-start]'));
    redraw(tr, run => { if (b.dataset.run === 'add') (run.start ||= []).push({ on: 'change', tag: '' }); else run.start.splice(at, 1); });
  });
  document.addEventListener('change', ev => {
    const tr = ev.target.closest?.('tr[data-request]'); if (!tr?.querySelector('[data-run-box]')) return;
    // Another text can have other values.
    if (ev.target.dataset.redraw !== undefined || ev.target.dataset.f === 'text') redraw(tr);
  });

  window.SkipperRun = { fields, read, needs };
})();
