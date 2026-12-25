// Trend tool: pick an object (e.g. WW100100) and add tags of it and of everything below it.
//
//   TrendObjects.open({ catalog, query, room, add(tags) })
//
// The tree comes from the deployed objects (/api/objects: parent = container) plus objects
// that only exist in the historian (first part of the tag name). "Below" means children via
// parent and, optionally, objects that carry the name as a part (WW100100_CIP,
// TA100101_WW100100_Xfer): the plant names phases and xfers that way. A large object can
// have thousands of attributes, so the list filters by kind and text and starts with a
// small selection: the object's own facts and its step.
//
// A group is a saved selection relative to an object: the tag names with the object's name
// replaced by {object} ("{object}.TT01.PV", "{object}_CIP.TT.PV"), kept with the template of
// the object it was made on. It is stored as a trend in the trend library (definition.group),
// so a group made on one tank works for every tank of that template.
(function () {
  'use strict';
  const FACTS = new Set(['analog', 'flow', 'counter']);
  const KINDS = ['analog', 'flow', 'counter', 'digital', 'state', 'identity'];
  const LIST_MAX = 400, TREE_MAX = 300, START_FACTS = 6;
  const esc = v => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  const objOf = tag => tag.split('.')[0];
  let models = null;

  function css() {
    if (document.getElementById('tobj-css')) return;
    const s = document.createElement('style'); s.id = 'tobj-css';
    s.textContent = `
#tobj-dlg { width:min(1100px, 96vw); padding:12px 14px; }
#tobj-dlg .cols { display:grid; grid-template-columns:minmax(240px, 1fr) 2fr; gap:12px; margin-top:8px; }
#tobj-dlg .box { border:1px solid var(--line); border-radius:6px; height:58vh; overflow:auto; }
#tobj-dlg .node { padding:2px 6px; cursor:pointer; white-space:nowrap; display:flex; gap:6px; align-items:center; }
#tobj-dlg .node:hover { background:color-mix(in srgb, var(--accent) 8%, transparent); }
#tobj-dlg .node.on { background:color-mix(in srgb, var(--accent) 16%, transparent); }
#tobj-dlg .node .tw { width:14px; color:var(--muted); text-align:center; flex:none; }
#tobj-dlg .node .n { margin-left:auto; color:var(--muted); font-size:12px; }
#tobj-dlg .chips { display:flex; flex-wrap:wrap; gap:4px; }
#tobj-dlg .chip { font-size:12px; padding:1px 8px; border-radius:10px; border:1px solid var(--line); background:var(--panel); cursor:pointer; }
#tobj-dlg .chip.on { background:var(--accent-fill, var(--accent)); border-color:var(--accent-fill, var(--accent)); color:#fff; }
#tobj-dlg table { width:100%; border-collapse:collapse; }
#tobj-dlg td, #tobj-dlg th { padding:2px 6px; border-bottom:1px solid var(--line); white-space:nowrap; text-align:left; font-size:13px; }
#tobj-dlg th { position:sticky; top:0; background:var(--panel); color:var(--muted); font-weight:500; font-size:12px; }
#tobj-dlg tr.grp td { background:var(--bg); font-weight:600; font-size:12px; }
#tobj-dlg td.d { color:var(--muted); max-width:260px; overflow:hidden; text-overflow:ellipsis; }`;
    document.head.appendChild(s);
  }

  function dialog() {
    let d = document.getElementById('tobj-dlg');
    if (d) return d;
    css();
    d = document.createElement('dialog'); d.id = 'tobj-dlg';
    d.innerHTML = `<form method="dialog">
  <div style="display:flex;gap:8px;align-items:center"><strong>${esc(T('trend.obj.title'))}</strong><span style="flex:1"></span>
    <label class="small"><input type="checkbox" id="tobj-below" checked> ${esc(T('trend.obj.below'))}</label>
    <label class="small" title="${esc(T('trend.obj.by_name_tip'))}"><input type="checkbox" id="tobj-byname" checked> ${esc(T('trend.obj.by_name'))}</label></div>
  <div class="cols">
    <div><input id="tobj-search" placeholder="${esc(T('trend.obj.search'))}" style="width:100%;margin-bottom:6px" autocomplete="off"><div class="box" id="tobj-tree"></div></div>
    <div><div style="display:flex;gap:8px;align-items:center;margin-bottom:6px"><div class="chips" id="tobj-kinds"></div><span style="flex:1"></span>
      <select id="tobj-group" title="${esc(T('trend.obj.group_tip'))}" style="max-width:220px"></select>
      <input id="tobj-filter" placeholder="${esc(T('trend.obj.filter'))}" style="width:200px" autocomplete="off"></div>
      <div class="box" id="tobj-list"></div></div>
  </div>
  <div id="tobj-save" hidden style="display:flex;gap:8px;align-items:center;margin-top:10px">
    <input id="tobj-gname" maxlength="120" placeholder="${esc(T('trend.obj.group_name'))}" style="width:260px">
    <label class="small"><input type="checkbox" id="tobj-gshared"> ${esc(T('trend.obj.group_shared'))}</label>
    <button class="btn on" type="button" id="tobj-gok">${esc(T('common.save'))}</button><span class="small" id="tobj-gerr" style="color:var(--bad)"></span></div>
  <div style="display:flex;gap:8px;align-items:center;margin-top:10px"><span class="small muted" id="tobj-info"></span><span style="flex:1"></span>
    <button class="btn" type="button" id="tobj-gsave">${esc(T('trend.obj.group_save'))}</button>
    <button class="btn" type="button" id="tobj-all">${esc(T('trend.obj.all'))}</button><button class="btn" type="button" id="tobj-none">${esc(T('trend.obj.none'))}</button>
    <button class="btn" value="cancel" formnovalidate>${esc(T('common.cancel'))}</button><button class="btn on" type="button" id="tobj-add"></button></div>
</form>`;
    document.body.appendChild(d);
    return d;
  }

  async function loadModels() {
    if (models) return models;
    try { const r = await fetch('/api/objects'); models = r.ok ? await r.json() : []; } catch { models = []; }
    return models;
  }

  async function loadGroups() {
    try { const r = await fetch('/api/trend/sets'); return r.ok ? (await r.json()).filter(x => x.definition?.group) : []; } catch { return []; }
  }
  const pattern = (tag, obj) => tag.split(obj).join('{object}');

  // name -> { name, parent, template, description, tags: [catalog entries], kids: [] }
  function buildTree(catalog, list) {
    const m = new Map();
    for (const o of list) m.set(o.name, { name: o.name, parent: o.parent || null, template: o.template || '', description: I18n.text(o, 'description'), tags: [], kids: [] });
    for (const t of catalog) {
      const n = objOf(t.name);
      if (!m.has(n)) m.set(n, { name: n, parent: null, template: '', description: '', tags: [], kids: [], historyOnly: true });
      m.get(n).tags.push(t);
    }
    // An object that only exists in the historian goes under its unit by name
    // (WW100100_CIP under WW100100); an xfer joins two objects and stays at the top.
    for (const o of m.values()) {
      const head = o.name.split('_')[0];
      if (o.historyOnly && head !== o.name && m.has(head) && !/_xfer$/i.test(o.name)) o.parent = head;
    }
    const roots = [];
    for (const o of m.values()) { const p = o.parent && m.get(o.parent); if (p && p !== o) p.kids.push(o); else roots.push(o); }
    const byName = (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true });
    for (const o of m.values()) o.kids.sort(byName);
    roots.sort(byName);
    const count = o => (o.total = o.tags.length + o.kids.reduce((s, k) => s + count(k), 0));
    roots.forEach(count);
    return { m, roots };
  }

  function open(opts) {
    const d = dialog();
    const $ = s => d.querySelector(s);
    const state = { sel: null, open: new Set(), kinds: new Set(KINDS), checked: new Set(), tree: null, groups: [] };
    const known = new Set(opts.catalog.map(t => t.name));
    const room = () => Math.max(0, opts.room);

    function related(o) {
      const out = [o];
      if ($('#tobj-below').checked) { const walk = x => { for (const k of x.kids) { out.push(k); walk(k); } }; walk(o); }
      if ($('#tobj-byname').checked) {
        for (const x of state.tree.m.values()) if (x !== o && !out.includes(x) && x.name.split('_').includes(o.name)) out.push(x);
      }
      return out;
    }
    // A small useful start: own facts, then facts of what is below, plus the first step tag.
    function startSelection(objs) {
      state.checked.clear();
      const own = objs[0].tags, rest = objs.slice(1).flatMap(x => x.tags);
      const facts = [...own, ...rest].filter(t => FACTS.has(t.kind)).slice(0, Math.min(START_FACTS, room()));
      facts.forEach(t => state.checked.add(t.name));
      const step = [...own, ...rest].find(t => t.kind === 'state');
      if (step && state.checked.size < room()) state.checked.add(step.name);
    }

    function renderTree() {
      const q = $('#tobj-search').value.trim().toLowerCase();
      const box = $('#tobj-tree'); const rows = [];
      const match = o => o.name.toLowerCase().includes(q) || o.description.toLowerCase().includes(q) || o.template.toLowerCase().includes(q);
      const hit = o => match(o) || o.kids.some(hit);
      const add = (o, depth) => {
        if (rows.length >= TREE_MAX) return;
        if (q && !hit(o)) return;
        const isOpen = q ? true : state.open.has(o.name);
        rows.push(`<div class="node${state.sel === o ? ' on' : ''}" data-n="${esc(o.name)}" style="padding-left:${6 + depth * 14}px"><span class="tw" data-t="1">${o.kids.length ? (isOpen ? '▾' : '▸') : ''}</span><span>${esc(o.name)}</span><span class="muted small">${esc(o.template || (o.historyOnly ? T('trend.history_only') : ''))}</span><span class="n">${o.total}</span></div>`);
        if (isOpen) for (const k of o.kids) add(k, depth + 1);
      };
      for (const r of state.tree.roots) add(r, 0);
      box.innerHTML = rows.join('') || `<div class="muted small" style="padding:8px">${esc(T('trend.obj.no_object'))}</div>`;
      if (rows.length >= TREE_MAX) box.insertAdjacentHTML('beforeend', `<div class="muted small" style="padding:6px">${esc(T('trend.obj.refine'))}</div>`);
      box.querySelectorAll('.node').forEach(n => n.onclick = e => {
        const o = state.tree.m.get(n.dataset.n);
        if (e.target.dataset.t) { state.open.has(o.name) ? state.open.delete(o.name) : state.open.add(o.name); renderTree(); return; }
        select(o);
      });
    }

    function select(o) {
      state.sel = o; state.open.add(o.name);
      startSelection(related(o));
      renderGroups(); renderTree();
      // A chosen group stays chosen: picking the next tank applies it there.
      const g = state.groups.find(x => String(x.id) === state.group);
      if (g) { $('#tobj-group').value = state.group; applyGroup(g); } else renderList();
    }

    // Groups of this object's template first, then the others.
    function renderGroups() {
      const sel = $('#tobj-group'), o = state.sel;
      const tpl = o?.template || '';
      const mine = state.groups.filter(g => tpl && g.definition.group.template === tpl), other = state.groups.filter(g => !mine.includes(g));
      const opt = g => `<option value="${g.id}">${esc(g.name)}${g.shared ? ' 👥' : ''}</option>`;
      sel.innerHTML = `<option value="">${esc(T('trend.obj.group'))}</option>`
        + (mine.length ? `<optgroup label="${esc(tpl)}">${mine.map(opt).join('')}</optgroup>` : '')
        + (other.length ? `<optgroup label="${esc(T('trend.obj.group_other'))}">${other.map(opt).join('')}</optgroup>` : '');
      sel.disabled = !o || !state.groups.length;
    }
    function applyGroup(g) {
      const o = state.sel; if (!o || !g) return;
      state.checked.clear();
      for (const p of g.definition.group.tags || []) {
        const t = p.split('{object}').join(o.name);
        if (known.has(t) && state.checked.size < room()) state.checked.add(t);
      }
      renderList();
    }
    async function saveGroup() {
      const name = $('#tobj-gname').value.trim(); if (!name || !state.sel) return;
      const definition = { group: { template: state.sel.template || '', tags: [...state.checked].map(t => pattern(t, state.sel.name)) } };
      const r = await fetch('/api/trend/sets', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name, folder: T('trend.obj.groups_folder'), shared: $('#tobj-gshared').checked, definition }) });
      if (!r.ok) { $('#tobj-gerr').textContent = (await r.text()) || r.status; return; }
      $('#tobj-save').hidden = true; state.groups = await loadGroups(); renderGroups();
      const g = state.groups.find(x => x.name === name); if (g) { state.group = String(g.id); $('#tobj-group').value = state.group; }
    }

    function renderList() {
      const box = $('#tobj-list'), o = state.sel;
      if (!o) { box.innerHTML = `<div class="muted" style="padding:16px">${esc(T('trend.obj.pick'))}</div>`; $('#tobj-kinds').innerHTML = ''; info(); return; }
      const objs = related(o), all = objs.flatMap(x => x.tags.map(t => ({ t, x })));
      const cnt = {}; for (const { t } of all) cnt[t.kind] = (cnt[t.kind] || 0) + 1;
      $('#tobj-kinds').innerHTML = KINDS.filter(k => cnt[k]).map(k => `<span class="chip${state.kinds.has(k) ? ' on' : ''}" data-k="${k}">${esc(T('trend.kind.' + k))} ${cnt[k]}</span>`).join('');
      $('#tobj-kinds').querySelectorAll('.chip').forEach(c => c.onclick = () => { const k = c.dataset.k; state.kinds.has(k) ? state.kinds.delete(k) : state.kinds.add(k); renderList(); });
      const words = $('#tobj-filter').value.trim().toLowerCase().split(/\s+/).filter(Boolean);
      const shown = all.filter(({ t }) => state.kinds.has(t.kind) && words.every(w => t.name.toLowerCase().includes(w) || (t.description || '').toLowerCase().includes(w)));
      const rows = []; let last = null;
      for (const { t, x } of shown.slice(0, LIST_MAX)) {
        if (x !== last) { rows.push(`<tr class="grp"><td colspan="4">${esc(x.name)} <span class="muted">${esc(x.description || x.template)}</span></td></tr>`); last = x; }
        const on = state.checked.has(t.name);
        rows.push(`<tr><td><input type="checkbox" data-tag="${esc(t.name)}"${on ? ' checked' : ''}${!on && state.checked.size >= room() ? ' disabled' : ''}></td><td>${esc(t.name.slice(x.name.length + 1) || t.name)}</td><td class="muted small">${esc(T('trend.kind.' + t.kind))}${t.unit ? ' · ' + esc(t.unit) : ''}</td><td class="d">${esc(I18n.text(t, 'description'))}</td></tr>`);
      }
      box.innerHTML = rows.length ? `<table><thead><tr><th></th><th>${esc(T('trend.obj.attr'))}</th><th>${esc(T('trend.obj.kind'))}</th><th>${esc(T('trend.obj.desc'))}</th></tr></thead><tbody>${rows.join('')}</tbody></table>` : `<div class="muted" style="padding:16px">${esc(T('trend.obj.no_tags'))}</div>`;
      if (shown.length > LIST_MAX) box.insertAdjacentHTML('beforeend', `<div class="muted small" style="padding:6px">${esc(T('trend.obj.more', { count: shown.length - LIST_MAX }))}</div>`);
      box.querySelectorAll('input[data-tag]').forEach(c => c.onchange = () => { c.checked ? state.checked.add(c.dataset.tag) : state.checked.delete(c.dataset.tag); renderList(); });
      box._shown = shown;
      info();
    }

    function info() {
      const n = state.checked.size;
      $('#tobj-add').textContent = T('trend.obj.add', { count: n });
      $('#tobj-add').disabled = !n;
      $('#tobj-gsave').disabled = !n;
      $('#tobj-info').textContent = state.sel ? T('trend.obj.room', { count: n, room: room() }) : '';
    }

    $('#tobj-group').onchange = () => { state.group = $('#tobj-group').value; const g = state.groups.find(x => String(x.id) === state.group); if (g) applyGroup(g); else select(state.sel); };
    $('#tobj-gsave').onclick = () => { if (!state.sel || !state.checked.size) return; $('#tobj-save').hidden = false; $('#tobj-gerr').textContent = ''; $('#tobj-gname').focus(); };
    $('#tobj-gok').onclick = saveGroup;
    $('#tobj-search').oninput = renderTree;
    $('#tobj-filter').oninput = renderList;
    $('#tobj-below').onchange = $('#tobj-byname').onchange = () => { if (state.sel) select(state.sel); };
    $('#tobj-all').onclick = () => { for (const { t } of $('#tobj-list')._shown || []) { if (state.checked.size >= room()) break; state.checked.add(t.name); } renderList(); };
    $('#tobj-none').onclick = () => { state.checked.clear(); renderList(); };
    $('#tobj-add').onclick = () => {
      const tags = [...state.checked];
      // Steps last, so facts get the first colours and the step becomes the background.
      tags.sort((a, b) => (opts.catalog.find(t => t.name === a)?.kind === 'state') - (opts.catalog.find(t => t.name === b)?.kind === 'state'));
      d.close(); opts.add(tags);
    };

    $('#tobj-save').hidden = true; $('#tobj-gname').value = '';
    Promise.all([loadModels(), loadGroups()]).then(([list, groups]) => {
      state.tree = buildTree(opts.catalog, list); state.groups = groups;
      $('#tobj-search').value = '';
      const q = (opts.query || '').replace(/\.$/, '');
      const pre = q && (state.tree.m.get(q) || state.tree.m.get(objOf(q)));
      if (pre) { let p = pre; while (p.parent && state.tree.m.get(p.parent)) { p = state.tree.m.get(p.parent); state.open.add(p.name); } select(pre); }
      else { $('#tobj-search').value = q; renderTree(); renderList(); }
      d.showModal();
      $('#tobj-search').focus();
    });
  }

  window.TrendObjects = { open };
})();
