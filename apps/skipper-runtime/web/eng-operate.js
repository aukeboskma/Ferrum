// Engineering screen: how operators write an attribute (right, confirmation, allowed
// values, status attribute). Loaded by eng.html; uses its globals (S, T, esc, opt, clone,
// readForm, renderEditor). The rights themselves are on /rights.
(() => {
  "use strict";
  const LEVELS = ['none', 'confirm', 'password', 'second'];
  const names = {
    none: () => T('operate.level.none'), confirm: () => T('operate.level.confirm'),
    password: () => T('operate.level.password'), second: () => T('operate.level.second'),
  };
  const levelOpts = cur => LEVELS.map(l => opt(l, cur || 'none', names[l]())).join('');

  /** The button in the access column of an attribute. */
  window.operateButton = (a, i) => a.access === 'read' || !a.access ? '' :
    `<button class="btn small sec" style="display:block;width:100%;margin-top:3px" data-operate="${i}" title="${esc(T('eng.operate.tip'))}">${esc(a.operate?.function || T('eng.operate.button'))}</button>`;

  const dlg = document.createElement('dialog');
  dlg.style.width = '620px';
  document.body.append(dlg);

  function edit(i) {
    const a = S.draft.attributes[i], o = clone(a.operate || { function: a.parameter ? 'parameter.write' : 'value.write' });
    o.values ||= [];
    const known = ['value.write', ...Object.keys(rightsNames)].filter((f, k, l) => l.indexOf(f) === k).sort();
    const draw = () => {
      dlg.innerHTML = `<h3 style="margin:0 0 4px">${esc(T('eng.operate.title', { attr: a.name }))}</h3>
        <p class="muted" style="margin:0 0 10px">${esc(T('eng.operate.help'))}</p>
        <label>${esc(T('eng.operate.function'))}</label><input id="op-fn" list="op-fns" value="${esc(o.function)}" pattern="[a-z0-9._\\-]+"><datalist id="op-fns">${known.map(f => `<option value="${esc(f)}">`).join('')}</datalist>
        <label>${esc(T('eng.operate.confirm'))}</label><select id="op-level">${levelOpts(o.confirm)}</select>
        <label>${esc(T('eng.operate.status'))}</label><select id="op-status">${opt('', o.status || '', '–')}${attrs().map(n => opt(n, o.status || '')).join('')}</select>
        <label style="display:flex;gap:6px;align-items:center;margin-top:12px"><input type="checkbox" id="op-entry" style="width:auto" ${o.entry ? 'checked' : ''}> ${esc(T('eng.operate.entry'))}</label>
        <div id="op-limits" style="display:flex;gap:10px" ${o.entry ? '' : 'hidden'}>${['min', 'max'].map(k => `<label>${esc(T('eng.operate.entry_' + k))} <input id="op-${k}" inputmode="decimal" value="${esc(o.entry?.[k] ?? '')}" style="width:110px"></label>`).join('')}</div>
        <h3 style="margin:14px 0 4px">${esc(T('eng.operate.values'))} <button type="button" class="btn small sec" id="op-add">+</button></h3>
        <p class="muted" style="margin:0 0 6px">${esc(T('eng.operate.values_help'))}</p>
        ${o.values.length ? `<table><thead><tr><th>${esc(T('eng.operate.value'))}</th><th>${esc(T('eng.operate.text'))}</th><th>${esc(T('eng.operate.confirm'))}</th><th></th></tr></thead><tbody>${o.values.map((v, k) => `<tr data-k="${k}"><td><input data-v="value" value="${esc(v.value)}" style="width:130px"></td><td><input data-v="text" value="${esc(v.text || '')}" style="width:150px"></td><td><select data-v="confirm">${levelOpts(v.confirm)}</select></td><td><button type="button" class="btn small danger" data-rmv="${k}">✕</button></td></tr>`).join('')}</tbody></table>` : ''}
        <div class="err" id="op-err" style="min-height:1.3em"></div>
        <div style="display:flex;gap:8px;justify-content:flex-end"><button type="button" class="btn sec" id="op-cancel">${esc(T('common.cancel'))}</button><button type="button" class="btn" id="op-ok">${esc(T('eng.apply'))}</button></div>`;
      const q = s => dlg.querySelector(s);
      const read = () => {
        o.function = q('#op-fn').value.trim(); o.confirm = q('#op-level').value;
        if (q('#op-status').value) o.status = q('#op-status').value; else delete o.status;
        const limit = k => q('#op-' + k).value.trim().replace(',', '.');
        if (q('#op-entry').checked) o.entry = Object.fromEntries(['min', 'max'].filter(limit).map(k => [k, Number(limit(k))])); else delete o.entry;
        o.values = [...dlg.querySelectorAll('[data-k]')].map(tr => Object.fromEntries([...tr.querySelectorAll('[data-v]')].map(e => [e.dataset.v, e.value.trim()])));
      };
      q('#op-entry').onchange = () => { q('#op-limits').style.display = q('#op-entry').checked ? 'flex' : 'none'; };
      q('#op-entry').onchange();
      q('#op-add').onclick = () => { read(); o.values.push({ value: '', text: '', confirm: 'none' }); draw(); };
      dlg.querySelectorAll('[data-rmv]').forEach(b => b.onclick = () => { read(); o.values.splice(+b.dataset.rmv, 1); draw(); });
      q('#op-cancel').onclick = () => dlg.close();
      q('#op-ok').onclick = () => {
        read();
        if (!/^[a-z0-9._-]{1,64}$/.test(o.function)) { q('#op-err').textContent = T('eng.operate.bad_function'); return; }
        if (o.values.some(v => v.value === '')) { q('#op-err').textContent = T('eng.operate.bad_value'); return; }
        if (o.entry && (Object.values(o.entry).some(Number.isNaN) || o.entry.min > o.entry.max)) { q('#op-err').textContent = T('eng.operate.entry_bad'); return; }
        a.operate = o; dlg.close(); renderEditor();
      };
    };
    draw(); dlg.showModal();
  }

  const attrs = () => S.draft.attributes.map(x => x.name).filter(Boolean);
  let rightsNames = {};
  fetch('/api/rights/me').then(r => r.ok ? r.json() : null).then(r => { if (r) rightsNames = r.functions; }).catch(() => { });

  document.addEventListener('click', ev => {
    const b = ev.target.closest?.('[data-operate]'); if (!b) return;
    readForm('templates'); edit(+b.dataset.operate);
  });
  // Releasing a command for the real PLC is a step of its own: say what it means.
  document.addEventListener('change', ev => {
    const s = ev.target; if (!s.matches?.('#attrs select[data-f=access]')) return;
    const a = S.draft.attributes[+s.closest('tr').dataset.i];
    if (a?.access === 'simulation' && s.value === 'read_write' && !confirm(T('eng.operate.release', { attr: a.name }))) { s.value = 'simulation'; return; }
    readForm('templates'); renderEditor();
  });
})();
