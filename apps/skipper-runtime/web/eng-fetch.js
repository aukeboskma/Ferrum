// Engineering screen: the requests of other software (REST and SQL), trying one, and picking
// values from the answer for the I/O list. The form itself is in device-fetch.js. Uses the
// globals of eng.html (S, esc, readForm, renderEditor, saved).
(() => {
  'use strict';
  const t = (key, args) => I18n.t('devices.fetch.' + key, args);
  const has = key => I18n.has('devices.fetch.' + key);
  const MOST = 200; // children of one list on the screen

  async function ask(path, data) {
    const r = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
    const text = await r.text();
    let body; try { body = JSON.parse(text); } catch { body = {}; }
    if (!r.ok) throw new Error(body.code && has('error.' + body.code) ? t('error.' + body.code) : body.errors?.join('\n') || text || r.status);
    return body;
  }

  // ---------- addresses ----------
  // Same rules as `steps` on the server.
  const quote = (s, special) => special.test(s) || s === '' || s !== s.trim() ? `"${s}"` : s;
  const fieldStep = k => k === 'count()' ? '"count()"' : quote(k, /[.[\]"]/);
  const join = (path, step) => !path || step.startsWith('[') ? path + step : `${path}.${step}`;
  const scalar = v => v === null || typeof v !== 'object';
  const whereStep = (k, v) => `[${quote(k, /[=\]"]/)}=${quote(String(v), /[\]"]/)}]`;

  function guess(v) {
    if (typeof v === 'boolean') return 'BOOL';
    if (typeof v === 'number') return Number.isInteger(v) && Math.abs(v) < 2 ** 31 ? 'DINT' : 'REAL';
    const s = String(v ?? '');
    if (/^\d{4}-\d\d-\d\d[T ]\d\d:\d\d/.test(s)) return 'DATE_AND_TIME';
    if (/^\d{4}-\d\d-\d\d$/.test(s)) return 'DATE';
    return `STRING[${s.length <= 40 ? 40 : s.length <= 80 ? 80 : 254}]`;
  }
  // stock#tanks[name=TA100100].level becomes stock.TA100100.level
  const tagName = (request, path) => [request, ...path.replace(/\[(?:[^=\]]*=)?"?([^\]"]*)"?\]/g, '.$1').replace(/count\(\)/, 'count').split('.')]
    .filter((p, i, all) => p && p !== all[i - 1]).join('.').replace(/[{}"@#\s]/g, '_');

  // ---------- the answer ----------
  const dlg = document.createElement('dialog');
  dlg.style.cssText = 'width:min(1250px,96vw)';
  document.body.append(dlg);

  function tryRequest(tr) {
    const at = [...tr.parentElement.children].indexOf(tr);
    const text = tr.querySelector('[data-f=text]').value.trim(), request = tr.querySelector('[data-f=name]').value.trim();
    readForm('devices');
    const device = S.draft.name, kind = S.draft.kind, picked = new Map();
    const stored = !S.isNew && saved('devices', device);
    // Only a request that is stored can be used by a tag.
    const known = stored && (stored.requests || []).some(r => r.name === request);
    const { name, scan_groups, enabled, ...draft } = S.draft;
    dlg.innerHTML = `<h3 style="margin:0 0 4px">${esc(t('answer_title', { request: request || at + 1 }))}</h3>
      <div id="ft-state" class="muted" style="margin:0 0 8px;white-space:pre-wrap">${esc(t('asking'))}</div>
      <form id="ft-with" style="margin:0 0 8px;display:flex;gap:8px;align-items:end;flex-wrap:wrap" hidden></form>
      <div id="ft-by" style="margin:0 0 8px" hidden></div>
      <div style="display:grid;grid-template-columns:minmax(0,1.1fr) minmax(0,1fr);gap:12px">
        <div class="tree wide" id="ft-answer" style="height:52vh;overflow:auto"></div>
        <div class="wide" id="ft-picked" style="height:52vh;overflow:auto"></div></div>
      <div class="err" id="ft-err" style="min-height:1.4em;margin-top:6px;white-space:pre-wrap">${known ? '' : esc(t('save_first'))}</div>
      <div style="display:flex;gap:8px;justify-content:flex-end"><button type="button" class="btn sec" id="ft-close">${esc(T('common.close'))}</button><button type="button" class="btn" id="ft-add" disabled></button></div>`;
    const q = x => dlg.querySelector(x), err = q('#ft-err');
    let answer, by = '', object = '';
    // What has to be filled in first; a request that runs on command never starts unasked.
    const need = SkipperRun.needs(text, kind === 'sql'), run = !!SkipperRun.read(tr).run;

    const drawPicked = () => {
      q('#ft-picked').innerHTML = picked.size ? `<table><thead><tr><th>${esc(t('tag'))}</th><th>${esc(T('eng.col.type'))}</th><th>${esc(T('eng.col.address'))}</th><th></th></tr></thead><tbody>${[...picked].map(([a, p]) => `<tr data-a="${esc(a)}"><td><input data-f="name" value="${esc(p.name)}" style="min-width:240px"></td><td><input data-f="type" value="${esc(p.type)}" style="width:145px"></td><td><code style="overflow-wrap:anywhere">${esc(a)}</code></td><td><button type="button" class="btn small danger">✕</button></td></tr>`).join('')}</tbody></table>` : `<p class="muted">${esc(t('pick_help'))}</p>`;
      q('#ft-picked').querySelectorAll('tr[data-a]').forEach(row => {
        const a = row.dataset.a;
        row.querySelectorAll('input').forEach(i => { i.oninput = () => { picked.get(a)[i.dataset.f] = i.value.trim(); }; });
        row.querySelector('button').onclick = () => { picked.delete(a); mark(); drawPicked(); };
      });
      q('#ft-add').textContent = t('add', { count: picked.size });
      q('#ft-add').disabled = !known || !picked.size;
    };
    const address = path => `${kind}:${request || 'x'}${need.object ? '@' + object : ''}${path ? '#' + path : ''}`;
    const mark = () => q('#ft-answer').querySelectorAll('input[data-path]').forEach(i => { i.checked = picked.has(address(i.dataset.path)); });
    const leaf = (path, v) => `<label style="display:inline-flex;gap:6px;align-items:baseline;cursor:pointer;color:inherit;margin:0"><input type="checkbox" style="width:auto" data-path="${esc(path)}" data-type="${esc(guess(v))}"><span>${v === null ? `<i class="muted">${esc(t('empty'))}</i>` : esc(String(v).slice(0, 200))}</span></label>`;

    // One element of a list: by the value of the chosen field, or by its place.
    const element = (path, e, i) => path + (by && e !== null && !scalar(e) && scalar(e[by] ?? null) && e[by] != null ? whereStep(by, e[by]) : `[${i}]`);
    function tree(v, path) {
      if (scalar(v)) return leaf(path, v);
      const list = Array.isArray(v), keys = list ? v.slice(0, MOST) : Object.keys(v);
      const rows = keys.map((k, i) => {
        const at = list ? element(path, k, i) : join(path, fieldStep(k)), child = list ? k : v[k];
        const title = `<span class="muted">${esc(list ? at.slice(path.length) : k)}</span>`;
        return `<li>${scalar(child) ? `<div style="display:flex;gap:8px">${title} ${leaf(at, child)}</div>` : `<details ${list && i > 2 ? '' : 'open'}><summary>${title}</summary>${tree(child, at)}</details>`}</li>`;
      });
      if (list) rows.unshift(`<li><div style="display:flex;gap:8px"><span class="muted">${esc(t('count'))}</span> ${leaf(join(path, 'count()'), v.length)}</div></li>`);
      if (list && v.length > MOST) rows.push(`<li class="muted">${esc(t('more', { count: v.length - MOST }))}</li>`);
      return `<ul>${rows.join('')}</ul>`;
    }
    function table({ columns, rows }) {
      const c = by ? columns.indexOf(by) : -1;
      const start = (r, i) => c >= 0 && r[c] !== null ? whereStep(by, r[c]) + '.' : i ? `[${i}].` : '';
      return `<div style="margin-bottom:6px;display:flex;gap:8px"><span class="muted">${esc(t('count'))}</span> ${leaf('count()', rows.length)}</div>
        <table><thead><tr>${columns.map(n => `<th>${esc(n)}</th>`).join('')}</tr></thead><tbody>${rows.slice(0, MOST).map((r, i) => `<tr>${r.map((v, k) => `<td>${leaf(start(r, i) + fieldStep(columns[k]), v)}</td>`).join('')}</tr>`).join('')}</tbody></table>
        ${rows.length > MOST ? `<p class="muted">${esc(t('more', { count: rows.length - MOST }))}</p>` : ''}
        ${run ? `<p style="margin:10px 0 4px">${esc(I18n.t('procedures.last'))}</p>${[['ok()', true], ['time()', new Date().toISOString()], ['error()', '']].map(([p, v]) => `<div>${leaf(p, v).replace(/<span>.*<\/span>/, `<span><code>${p}</code> ${esc(I18n.t('procedures.last_' + p.slice(0, -2)))}</span>`)}</div>`).join('')}` : ''}`;
    }
    // Fields that can tell the elements of a list apart.
    function keysOf(v, found = new Set()) {
      if (scalar(v)) return found;
      if (Array.isArray(v)) for (const e of v.slice(0, MOST)) if (e && !scalar(e) && !Array.isArray(e)) for (const k of Object.keys(e)) if (scalar(e[k])) found.add(k);
      for (const c of Object.values(v).slice(0, MOST)) keysOf(c, found);
      return found;
    }
    function draw() {
      q('#ft-answer').innerHTML = kind === 'sql' ? table(answer) : tree(answer, '');
      q('#ft-answer').querySelectorAll('input[data-path]').forEach(i => {
        i.onchange = () => {
          const a = address(i.dataset.path);
          if (i.checked) picked.set(a, { name: (need.object ? object + '.' : '') + tagName(request, i.dataset.path), type: i.dataset.type }); else picked.delete(a);
          drawPicked();
        };
      });
      mark();
    }

    q('#ft-close').onclick = () => dlg.close();
    q('#ft-add').onclick = async () => {
      err.textContent = '';
      const upsert = [...picked].map(([address, p]) => ({ name: p.name, device, address, type: p.type.toUpperCase(), description: '' }));
      const names = upsert.map(p => p.name), twice = names.filter((n, i) => names.indexOf(n) !== i);
      if (names.includes('')) { err.textContent = t('name_missing'); return; }
      if (twice.length) { err.textContent = t('name_twice', { names: [...new Set(twice)].join(', ') }); return; }
      q('#ft-add').disabled = true;
      try {
        // Never silently point a tag that is in use at something else.
        const there = (await ask('/api/eng/io/lookup', { names })).filter(p => { const n = upsert.find(u => u.name === p.name); return p.device !== device || p.address !== n.address; });
        if (there.length) { err.textContent = t('name_taken', { names: there.map(p => p.name).join(', ') }); return; }
        const r = await ask('/api/eng/io/save', { upsert, comment: t('comment', { name: device }) });
        picked.clear(); mark(); drawPicked();
        err.innerHTML = `<span class="ok">${esc(t('added', { count: r.tags }))}</span>`;
      } catch (e) { err.textContent = e.message; } finally { q('#ft-add').disabled = !known || !picked.size; }
    };
    drawPicked(); dlg.showModal();

    const start = values => ask('/api/eng/fetch/try', { device: draft, text, run, object, values }).then(r => {
      const state = q('#ft-state'); if (!state) return;
      if (!r.ok) {
        state.innerHTML = `<b class="err">${esc(has('error.' + r.code) ? t('error.' + r.code) : t('error.answer'))}</b><div>${esc(r.error)}</div>`;
        return;
      }
      state.innerHTML = `<b class="ok">${esc(t('works', { ms: r.ms }))}</b>${r.key === false && draft.password ? ` <span class="err">${esc(t('no_key'))}</span>` : ''}`;
      answer = r.data;
      if (run) state.innerHTML += `<div>${esc(I18n.t('procedures.undone'))}</div>`;
      const keys = kind === 'sql' ? (answer.rows.length > 1 ? answer.columns : []) : [...keysOf(answer)];
      if (keys.length) {
        q('#ft-by').hidden = false;
        q('#ft-by').innerHTML = `<label>${esc(t('by'))} <select style="width:auto"><option value="">${esc(t('by_place'))}</option>${keys.map(k => `<option>${esc(k)}</option>`).join('')}</select></label> <span class="muted">${esc(t('by_help'))}</span>`;
        q('#ft-by select').onchange = e => { by = e.target.value; draw(); };
      }
      draw();
    }).catch(e => { const s = q('#ft-state'); if (s) s.innerHTML = `<b class="err">${esc(e.message)}</b>`; });
    if (!run && !need.object && !need.given.length) { start({}); return; }
    const f = q('#ft-with'), one = (name, label, eg, required) => `<div><label>${esc(label)}</label><input name="${esc(name)}" placeholder="${esc(eg)}" ${required ? 'required' : ''} autocomplete="off"></div>`;
    q('#ft-state').textContent = I18n.t(run ? 'procedures.try_help' : 'procedures.try_values');
    f.innerHTML = (need.object ? one('me', I18n.t('procedures.object'), 'PL100100', true) : '') + need.given.map(g => one('=' + g.name, g.name + (g.optional ? '' : ' *'), '{PL100100.BatchId}', !g.optional)).join('')
      + `<button class="btn">${esc(I18n.t(run ? 'procedures.try_undone' : 'procedures.ask'))}</button>`;
    f.hidden = false;
    f.onsubmit = ev => {
      ev.preventDefault();
      const all = new FormData(f), values = {};
      object = String(all.get('me') || '').trim();
      for (const g of need.given) if (all.get('=' + g.name).trim() !== '') values[g.name] = all.get('=' + g.name);
      picked.clear(); drawPicked(); q('#ft-by').hidden = true; q('#ft-answer').innerHTML = ''; q('#ft-state').textContent = t('asking');
      start(values);
    };
    f.querySelector('input,button').focus();
  }

  document.addEventListener('click', ev => {
    const b = ev.target.closest?.('[data-fetch]'); if (!b) return;
    const rows = document.querySelector('#f-ft-requests');
    if (b.dataset.fetch === 'try') tryRequest(b.closest('tr'));
    else if (b.dataset.fetch === 'remove') b.closest('tr').remove();
    else {
      rows.insertAdjacentHTML('beforeend', SkipperDevices.get('sql').requestRow({}, !!rows.dataset.sql, esc));
      rows.lastElementChild.querySelector('input').focus();
    }
  });
  // These decide which other fields there are.
  document.addEventListener('change', ev => {
    if (['f-ft-auth', 'f-ft-tls'].includes(ev.target.id)) { readForm('devices'); renderEditor(); }
  });
})();
