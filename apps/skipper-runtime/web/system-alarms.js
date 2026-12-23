// System alarms on the page System: the list, what happened to them, and the dialog for
// the limits and the system alarms (/api/system/settings).
//
//   <section id="sys-alarms"></section>
//   <script src="/system-alarms.js"></script>   after i18n.js and alarms.js
(() => {
  'use strict';
  const root = document.getElementById('sys-alarms');
  if (!root) return;
  const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const LIMITS = [
    ['disk_warn_pct', '%'], ['disk_fault_pct', '%'], ['memory_warn_pct', '%'], ['cpu_warn_pct', '%'], ['cpu_warn_after_s', 's'],
  ];
  const style = document.createElement('style');
  style.textContent = `
    #sys-alarms .sa-list { height:220px; }
    #sys-alarms details { padding:0 12px 10px; }
    #sys-alarms summary { cursor:pointer; color:var(--muted); padding:6px 0; }
    dialog.sa { border:1px solid var(--line); border-radius:8px; background:var(--panel); color:var(--text); padding:0; width:min(900px, 96vw); max-height:92vh; }
    dialog.sa::backdrop { background:rgba(0,0,0,.35); }
    dialog.sa form { display:flex; flex-direction:column; max-height:92vh; }
    dialog.sa .body { overflow:auto; padding:4px 16px 12px; }
    dialog.sa h2 { font-size:15px; margin:0; padding:12px 16px; border-bottom:1px solid var(--line); }
    dialog.sa h3 { font-size:13px; margin:14px 0 6px; }
    dialog.sa .lim { display:grid; grid-template-columns:repeat(auto-fill, minmax(190px, 1fr)); gap:8px 14px; }
    dialog.sa .lim label { display:flex; flex-direction:column; gap:3px; font-size:12px; color:var(--muted); }
    dialog.sa input[type=number] { width:100%; }
    dialog.sa td input[type=number] { width:76px; }
    dialog.sa .foot { display:flex; gap:10px; align-items:center; padding:10px 16px; border-top:1px solid var(--line); }
    dialog.sa .foot .spacer { flex:1; }
    dialog.sa .help { color:var(--muted); font-size:12px; margin:4px 0; }
  `;
  document.head.append(style);

  async function call(path, opts) {
    const r = await fetch(path, { cache: 'no-store', ...opts });
    const text = await r.text();
    let body = null; try { body = JSON.parse(text); } catch { /* text */ }
    if (!r.ok) throw new Error(body?.error || text || r.status);
    return body;
  }

  root.innerHTML = `<h2><span data-i18n="system.alarms.title"></span><span class="muted" id="sa-leader" style="font-weight:400"></span>
      <span style="flex:1"></span><button class="btn sec" type="button" id="sa-open" data-i18n="system.alarms.settings"></button></h2>
    <div class="sa-list" id="sa-list"></div>
    <details id="sa-hist"><summary data-i18n="system.alarms.history"></summary><div class="scroll" id="sa-hist-body"></div></details>`;

  let history = [];
  async function loadHistory() {
    try {
      const o = await call('/api/system/alarms');
      history = o.history || [];
      const l = o.leader;
      document.getElementById('sa-leader').textContent = l?.valid ? T('system.alarms.leader', { node: l.node }) : T('system.alarms.no_leader');
      if (document.getElementById('sa-hist').open) drawHistory();
    } catch { /* the page itself says the database is away */ }
  }
  function drawHistory() {
    const rows = history.map(h => `<tr><td class="nw">${esc(I18n.dateTime(h.ts))}</td><td>${esc(h.node)}</td><td>${esc(T('system.alarms.event.' + h.event))}${h.user ? ' (' + esc(h.user) + ')' : ''}</td><td>${esc(h.priority)}</td><td>${esc(h.message)}</td></tr>`);
    document.getElementById('sa-hist-body').innerHTML = rows.length
      ? `<table><thead><tr>${['time', 'server', 'event', 'prio', 'message'].map(k => `<th>${esc(T('system.alarms.col.' + k))}</th>`).join('')}</tr></thead><tbody>${rows.join('')}</tbody></table>`
      : `<p class="pad muted">${esc(T('system.alarms.no_history'))}</p>`;
  }
  document.getElementById('sa-hist').addEventListener('toggle', drawHistory);

  // --- the dialog ---------------------------------------------------------------------
  const dlg = document.createElement('dialog');
  dlg.className = 'sa';
  document.body.append(dlg);
  let loaded = null;

  const num = (name, value, attrs = '') => `<input type="number" step="any" name="${name}" value="${value ?? ''}" ${attrs}>`;
  function nodeRow(name, o) {
    const nodes = loaded.nodes.map(n => n.node);
    if (name && !nodes.includes(name)) nodes.push(name);
    const opts = ['', ...nodes].map(n => `<option${n === name ? ' selected' : ''}>${esc(n)}</option>`).join('');
    return `<tr><td><select name="node">${opts}</select></td>${LIMITS.map(([k]) => `<td>${num(k, o?.[k], `placeholder="${loaded.settings.limits[k]}"`)}</td>`).join('')}
      <td><button type="button" class="btn sec" data-del>×</button></td></tr>`;
  }
  function draw() {
    const s = loaded.settings, ro = !loaded.may_change;
    const changed = loaded.changed_by ? T('system.alarms.changed', { by: loaded.changed_by, at: I18n.dateTime(loaded.changed_at) }) : T('system.alarms.never_changed');
    dlg.innerHTML = `<form method="dialog">
      <h2>${esc(T('system.alarms.settings_title'))}</h2>
      <div class="body"><fieldset ${ro ? 'disabled' : ''} style="border:0;padding:0;margin:0">
        <p class="help">${esc(T('system.alarms.settings_help'))}</p>
        <h3>${esc(T('system.alarms.limits'))}</h3>
        <div class="lim">${LIMITS.map(([k, u]) => `<label>${esc(T('system.alarms.limit.' + k))} (${u})${num('g_' + k, s.limits[k], 'required min="0"')}</label>`).join('')}
          <label>${esc(T('system.alarms.limit.silent_after_s'))} (s)${num('silent_after_s', s.silent_after_s, 'required min="10" max="3600"')}</label></div>
        <h3>${esc(T('system.alarms.per_vm'))}</h3>
        <p class="help">${esc(T('system.alarms.per_vm_help'))}</p>
        <div class="scroll"><table><thead><tr><th>${esc(T('system.alarms.col.server'))}</th>${LIMITS.map(([k, u]) => `<th>${esc(T('system.alarms.limit.' + k))} (${u})</th>`).join('')}<th></th></tr></thead>
          <tbody id="sa-nodes">${Object.entries(s.nodes).map(([n, o]) => nodeRow(n, o)).join('')}</tbody></table></div>
        <button type="button" class="btn sec" id="sa-add" style="margin-top:6px">${esc(T('system.alarms.add_vm'))}</button>
        <h3>${esc(T('system.alarms.kinds'))}</h3>
        <p class="help">${esc(T('system.alarms.kinds_help'))}</p>
        <table><thead><tr><th>${esc(T('system.alarms.col.alarm'))}</th><th>${esc(T('system.alarms.col.on'))}</th><th>${esc(T('system.alarms.col.prio'))}</th></tr></thead><tbody>
          ${loaded.kinds.map(k => { const a = s.alarms[k] || loaded.first.alarms[k]; return `<tr data-kind="${esc(k)}"><td>${esc(T('system.alarms.kind.' + k))}<div class="muted">${esc(T('system.alarms.kind_help.' + k))}</div></td>
            <td><input type="checkbox" name="on"${a.on ? ' checked' : ''}></td><td>${num('priority', a.priority, 'min="1" max="999" required')}</td></tr>`; }).join('')}
        </tbody></table>
      </fieldset></div>
      <div class="foot"><span class="muted">${esc(changed)}</span><span class="err" id="sa-err"></span><span class="spacer"></span>
        <button type="button" class="btn sec" id="sa-first" ${ro ? 'hidden' : ''}>${esc(T('system.alarms.first'))}</button>
        <button value="cancel" class="btn sec" formnovalidate>${esc(T(ro ? 'system.alarms.close' : 'system.alarms.cancel'))}</button>
        <button value="save" class="btn" id="sa-save" ${ro ? 'hidden' : ''}>${esc(T('system.alarms.save'))}</button></div>
    </form>`;
    const tbody = dlg.querySelector('#sa-nodes');
    dlg.querySelector('#sa-add').onclick = () => tbody.insertAdjacentHTML('beforeend', nodeRow('', {}));
    tbody.onclick = e => { if (e.target.dataset.del !== undefined) e.target.closest('tr').remove(); };
    dlg.querySelector('#sa-first').onclick = () => { loaded.settings = structuredClone(loaded.first); draw(); };
    dlg.querySelector('form').onsubmit = async e => {
      if (e.submitter?.value !== 'save') return;
      e.preventDefault();
      try {
        await call('/api/system/settings', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(collect()) });
        dlg.close();
      } catch (err) { dlg.querySelector('#sa-err').textContent = err.message; }
    };
  }
  function collect() {
    const f = dlg.querySelector('form'), v = n => Number(f.elements[n].value);
    const limits = Object.fromEntries(LIMITS.map(([k]) => [k, v('g_' + k)]));
    const nodes = {};
    for (const tr of dlg.querySelectorAll('#sa-nodes tr')) {
      const name = tr.querySelector('[name=node]').value.trim();
      if (!name) continue;
      const o = {};
      for (const [k] of LIMITS) { const x = tr.querySelector(`[name=${k}]`).value; if (x !== '') o[k] = Number(x); }
      nodes[name] = o;
    }
    const alarms = {};
    for (const tr of dlg.querySelectorAll('tr[data-kind]')) alarms[tr.dataset.kind] = { on: tr.querySelector('[name=on]').checked, priority: Number(tr.querySelector('[name=priority]').value) };
    return { limits, nodes, silent_after_s: v('silent_after_s'), alarms };
  }
  document.getElementById('sa-open').onclick = async () => {
    try { loaded = await call('/api/system/settings'); } catch (e) { document.getElementById('sa-leader').textContent = e.message; return; }
    draw();
    dlg.showModal();
  };

  (async () => {
    await I18n.init();
    I18n.apply(root);
    SkipperAlarms.list(document.getElementById('sa-list'), { filter: a => !!a.system, columns: ['prio', 'time', 'object', 'message', 'state'] });
    loadHistory();
    setInterval(loadHistory, 10000);
  })();
})();
