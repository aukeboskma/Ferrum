// The development environment: templates and visuals (top left), objects (bottom left) and
// the open editors as tabs. The editors are /eng and /hmi/edit in a frame (ide-frame.js).
'use strict';
(() => {
  const $ = s => document.querySelector(s);
  const el = (tag, props, ...kids) => { const n = Object.assign(document.createElement(tag), props); n.append(...kids); return n; };
  const canon = v => JSON.stringify(v, (_, x) => x && typeof x === 'object' && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort(([a], [b]) => a < b ? -1 : 1)) : x);
  const store = {
    get(k, d) { try { return JSON.parse(localStorage.getItem('skipper.ide.' + k)) ?? d; } catch { return d; } },
    set(k, v) { try { localStorage.setItem('skipper.ide.' + k, JSON.stringify(v)); } catch { /* not kept */ } },
  };
  async function api(path, body, method = 'POST') {
    const r = await fetch(path, body === undefined ? undefined : { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    const text = await r.text();
    let j = null; try { j = JSON.parse(text); } catch { /* plain text */ }
    if (!r.ok) throw new Error(j?.code && I18n.has('ide.err.' + j.code) ? T('ide.err.' + j.code, { ...j, names: (j.names || []).slice(0, 8).join(', ') + (j.names?.length > 8 ? ' …' : '') }) : j?.errors?.join('\n') || text || String(r.status));
    return j;
  }
  let toastTimer = null;
  function toast(text, bad) {
    const t = $('#toast'); t.textContent = text; t.classList.toggle('bad', !!bad); t.hidden = false;
    clearTimeout(toastTimer); toastTimer = setTimeout(() => { t.hidden = true; }, bad ? 9000 : 3500);
  }
  const fails = p => Promise.resolve(p).catch(e => toast(e.message, true));

  const VISUALS = ['display', 'faceplate', 'symbol'];
  const ENG = ['templates', 'instances', 'devices'];
  const D = { node: '', model: { templates: [], instances: [], devices: [] }, deployed: { templates: {}, instances: {}, devices: [] }, docs: [], folders: null };
  const by = { templates: new Map(), instances: new Map(), devices: new Map() };

  // ------------------------------------------------------------------ icons
  const ICON = {
    folder: '<path d="M1.5 4h4.6l1.4 1.6h7V13h-13z" fill="#e8b84a" stroke="#a97c16"/>',
    templates: '<rect x="2" y="2" width="12" height="12" rx="2" fill="none" stroke="#6b7fd7" stroke-dasharray="2.4 1.6"/><rect x="5" y="5" width="6" height="6" fill="#6b7fd7"/>',
    instances: '<path d="M8 1.6 14 5v6l-6 3.4L2 11V5z" fill="#5aa9a0" stroke="#2f746c"/><path d="M2 5l6 3.3L14 5M8 8.3v6" fill="none" stroke="#2f746c"/>',
    area: '<path d="M2 14V6l4 2.4V6l4 2.4V3h4v11z" fill="#9aa7b4" stroke="#5c6975"/>',
    devices: '<rect x="1.5" y="3" width="13" height="10" rx="1" fill="#8793a0" stroke="#56616c"/><path d="M5 3v10M8.5 3v10" stroke="#56616c"/><circle cx="12" cy="6" r="1.1" fill="#7ee08a"/>',
    display: '<rect x="1.5" y="2.5" width="13" height="9" rx="1" fill="#4f8fd9" stroke="#2c5f9c"/><path d="M5.5 14h5M8 11.5V14" stroke="#2c5f9c" fill="none"/><path d="M4 8.5l2.4-2.6 2 1.8L12 4.8" stroke="#fff" fill="none"/>',
    faceplate: '<rect x="3" y="1.5" width="10" height="13" rx="1.2" fill="#d98a4f" stroke="#99582a"/><path d="M5 4.5h6M5 7h6" stroke="#fff"/><rect x="5" y="10" width="2.6" height="2" fill="#fff"/><rect x="8.6" y="10" width="2.6" height="2" fill="#fff"/>',
    symbol: '<path d="M2 4l12 8V4L2 12z" fill="#a77bd1" stroke="#6b4791" stroke-linejoin="round"/>',
    node: '<rect x="2" y="2" width="12" height="5" rx="1" fill="#6f7b87"/><rect x="2" y="9" width="12" height="5" rx="1" fill="#6f7b87"/><circle cx="4.6" cy="4.5" r="1" fill="#7ee08a"/><circle cx="4.6" cy="11.5" r="1" fill="#7ee08a"/>',
    group: '<circle cx="8" cy="8" r="5.5" fill="none" stroke="#8793a0" stroke-dasharray="2 2"/>',
    deploy: '<path d="M8 13V4M4.4 7.4 8 3.6l3.6 3.8" fill="none" stroke="#3f9d5c" stroke-width="2"/>',
    all: '<path d="M2 4h12M2 8h12M2 12h12" stroke="#8793a0" stroke-width="1.6"/>',
  };
  const icon = k => { const t = document.createElement('template'); t.innerHTML = `<svg class="ic" viewBox="0 0 16 16" aria-hidden="true">${ICON[k] || ICON.group}</svg>`; return t.content.firstChild; };

  // ------------------------------------------------------------------ data
  async function load() {
    const [m, h, f] = await Promise.all([api('/api/eng/model'), api('/api/hmi/list'), api('/api/ide/folders'), checkout.load()]);
    D.node = m.node; D.model = m.model; D.deployed = m.deployed; D.docs = h.docs.filter(d => VISUALS.includes(d.kind)); D.folders = f;
    for (const k of ENG) by[k] = new Map(D.model[k].map(o => [o.name, o]));
    index(); draw(); describe();
  }
  const exists = r => r.kind === 'folder' ? D.folders[r.tree].folders.includes(r.name) : VISUALS.includes(r.kind) ? D.docs.some(d => d.kind === r.kind && d.name === r.name) : by[r.kind]?.has(r.name);

  // Running compared with saved: ok, chg (other version), '' (not running).
  let deployedDevices = new Map();
  function status(kind, o) {
    if (kind === 'devices') { const d = deployedDevices.get(o.name); return !d ? '' : d === canon(o) ? 'ok' : 'chg'; }
    const v = D.deployed[kind][o.name];
    return !v ? '' : v === o.version ? 'ok' : 'chg';
  }
  const STATUS = { ok: 'ide.state.ok', chg: 'ide.state.changed', '': 'ide.state.none', del: 'ide.state.removed' };

  // Lookups for the trees, made once per load.
  let kids, derived, made, onDevice, gone, ofTemplate;
  const push = (m, k, v) => { const l = m.get(k); if (l) l.push(v); else m.set(k, [v]); };
  function index() {
    const names = (a, b) => I18n.compare(a.name, b.name);
    kids = new Map(); derived = new Map(); made = new Map(); onDevice = new Map();
    for (const k of ENG) D.model[k].sort(names);
    D.docs.sort(names);
    for (const o of D.model.instances) {
      push(kids, by.instances.has(o.parent) ? o.parent : '', o);
      push(made, o.template, o);
      push(onDevice, by.devices.has(o.device) ? o.device : '', o);
    }
    for (const t of D.model.templates) push(derived, by.templates.has(t.parent) ? t.parent : '', t);
    ofTemplate = new Map(); for (const d of D.docs) for (const t of d.templates || []) push(ofTemplate, t, d);
    deployedDevices = new Map((D.deployed.devices || []).map(d => [d.name, canon(d)]));
    gone = Object.keys(D.deployed.instances).filter(n => !by.instances.has(n)).sort(I18n.compare);
    for (const t of ['templates', 'visuals']) D.folders[t].folders.sort(I18n.compare);
  }

  // ------------------------------------------------------------------ nodes of the trees
  // { id, icon, label, sub, state, ref: { kind, name, tree }, kids: () => [node] }
  const levelOf = o => by.templates.get(o.template)?.level;
  function instanceNode(o, under, kidsOf) {
    const level = levelOf(o);
    const inside = under && o.name.startsWith(under + '_') ? ` [${o.name.slice(under.length + 1)}]` : '';
    return {
      id: 'i:' + o.name, icon: ['enterprise', 'site', 'area', 'process_cell'].includes(level) ? 'area' : 'instances',
      label: o.name + inside, sub: I18n.text(o, 'description') || o.template, state: status('instances', o),
      ref: { kind: 'instances', name: o.name }, kids: kidsOf ? () => (kidsOf.get(o.name) || []).map(k => instanceNode(k, o.name, kidsOf)) : null,
      many: kidsOf?.has(o.name),
    };
  }
  const templateNode = (t, nested) => ({
    id: 't:' + t.name, icon: 'templates', label: t.name, state: status('templates', t),
    sub: nested ? T('ide.count', { count: made.get(t.name)?.length || 0 }) : t.parent ? '← ' + t.parent : I18n.text(t, 'description'),
    ref: { kind: 'templates', name: t.name },
    kids: nested ? () => [...(derived.get(t.name) || []).map(d => templateNode(d, true)), ...(made.get(t.name) || []).map(o => instanceNode(o))] : () => (ofTemplate.get(t.name) || []).map(visualNode),
    many: nested ? derived.has(t.name) || made.has(t.name) : ofTemplate.has(t.name),
  });
  const visualNode = d => ({
    id: `v:${d.kind}/${d.name}`, icon: d.kind, label: d.name, sub: d.title !== d.name && d.kind === 'display' ? d.title : '',
    state: !d.released ? '' : d.released === d.latest ? 'ok' : 'chg', visual: true, ref: { kind: d.kind, name: d.name },
  });
  const itemKey = r => VISUALS.includes(r.kind) ? `${r.kind}/${r.name}` : r.name;
  function folderTree(tree, items, node) {
    const F = D.folders[tree], known = new Set(F.folders), inside = new Map(), sub = new Map();
    for (const p of F.folders) push(sub, p.includes('/') ? p.slice(0, p.lastIndexOf('/')) : '', p);
    for (const o of items) { const p = F.items[tree === 'visuals' ? `${o.kind}/${o.name}` : o.name]; push(inside, known.has(p) ? p : '', o); }
    const level = path => [
      ...(sub.get(path) || []).map(p => ({ id: 'f:' + p, icon: 'folder', label: p.slice(p.lastIndexOf('/') + 1), ref: { kind: 'folder', name: p, tree }, kids: () => level(p), many: sub.has(p) || inside.has(p) })),
      ...(inside.get(path) || []).map(node)];
    return level('');
  }

  const VIEWS = {
    templates: { pane: 'top', roots: () => folderTree('templates', D.model.templates, t => templateNode(t)), flat: () => D.model.templates.map(t => templateNode(t)) },
    visuals: {
      pane: 'top', filter: true,
      roots: () => folderTree('visuals', shownDocs(), visualNode), flat: () => shownDocs().map(visualNode),
    },
    model: { pane: 'bottom', roots: () => (kids.get('') || []).map(o => instanceNode(o, null, kids)), flat: () => D.model.instances.map(o => instanceNode(o, o.parent)) },
    deployment: {
      pane: 'bottom', flat: () => [...D.model.devices.map(deviceNode), ...D.model.instances.map(o => instanceNode(o))],
      roots: () => [{
        id: 'node', icon: 'node', label: D.node, ref: { kind: 'node', name: D.node }, many: true, open: true,
        kids: () => [
          ...D.model.devices.map(deviceNode),
          ...(onDevice.has('') ? [{ id: 'g:none', icon: 'group', label: T('ide.no_plc'), many: true, kids: () => onDevice.get('').map(o => instanceNode(o)) }] : []),
          ...(gone.length ? [{ id: 'g:gone', icon: 'group', label: T('ide.gone'), many: true, open: true, kids: () => gone.map(n => ({ id: 'x:' + n, icon: 'instances', label: n, state: 'del', ref: { kind: 'gone', name: n } })) }] : []),
        ],
      }],
    },
    derivation: { pane: 'bottom', roots: () => (derived.get('') || []).map(t => templateNode(t, true)), flat: () => [...D.model.templates.map(t => templateNode(t, true)), ...D.model.instances.map(o => instanceNode(o))] },
  };
  const deviceNode = d => ({ id: 'd:' + d.name, icon: 'devices', label: d.name, sub: d.address + (d.enabled === false ? ' · ' + T('ide.off') : ''), state: status('devices', d), ref: { kind: 'devices', name: d.name }, many: onDevice.has(d.name), kids: () => (onDevice.get(d.name) || []).map(o => instanceNode(o)) });
  let docKind = store.get('dockind', '');
  const shownDocs = () => docKind ? D.docs.filter(d => d.kind === docKind) : D.docs;

  // ------------------------------------------------------------------ panes and trees
  const MAX_HITS = 500;
  const panes = {};
  let picked = [], anchor = null, activePane = 'bottom';   // picked: refs of the last used pane
  const same = (a, b) => a && b && a.kind === b.kind && a.name === b.name;
  function makePane(name, tabs) {
    const p = panes[name] = { name, view: store.get('view.' + name, tabs[0][0]), open: new Set(store.get('open.' + name, [])), root: $('#' + name) };
    if (!tabs.some(([v]) => v === p.view)) p.view = tabs[0][0];
    const bar = el('div', { className: 'tabs' }, ...tabs.map(([v, label]) => el('button', { type: 'button', textContent: label, onclick() { p.view = v; store.set('view.' + name, v); p.find.value = ''; pick([]); draw(name); } })));
    p.bar = bar; p.tabs = tabs;
    p.find = el('input', { placeholder: T('ide.search'), autocomplete: 'off', oninput: () => draw(name) });
    p.kind = el('select', { title: T('ide.kind'), onchange() { docKind = p.kind.value; store.set('dockind', docKind); draw(name); } },
      ...['', ...VISUALS].map(k => el('option', { value: k, textContent: T(k ? 'ide.kinds.' + k : 'ide.kinds.all') })));
    p.kind.value = docKind;
    p.folder = el('button', { type: 'button', textContent: '📁+', title: T('ide.new_folder'), onclick: () => newFolder(p.view) });
    p.tree = el('div', { className: 'tree', tabIndex: 0 });
    p.root.append(bar, el('div', { className: 'find' }, p.find, p.kind, p.folder), p.tree);
    p.tree.addEventListener('keydown', ev => treeKey(p, ev));
    p.tree.addEventListener('contextmenu', ev => { if (ev.target === p.tree) { ev.preventDefault(); activePane = name; pick([]); menu(ev.clientX, ev.clientY, actions()); } });
    dropZone(p.tree, () => ({ kind: 'root', tree: p.view }), true);
  }
  function draw(only) {
    for (const p of Object.values(panes)) if (!only || p.name === only) drawPane(p);
    buttons();
  }
  function drawPane(p) {
    const V = VIEWS[p.view], q = p.find.value.trim().toLowerCase(), at = p.tree.scrollTop;
    [...p.bar.children].forEach((b, i) => b.classList.toggle('on', p.tabs[i][0] === p.view));
    p.kind.hidden = !V.filter; p.folder.hidden = p.name !== 'top';
    p.rows = [];
    const out = document.createDocumentFragment();
    const add = (n, depth) => {
      const open = n.many && (p.open.has(p.view + n.id) !== !!n.open);
      const row = el('div', { className: 'row', title: n.state === undefined ? '' : T(n.visual ? { ok: 'ide.state.released', chg: 'ide.state.newer', '': 'ide.state.draft' }[n.state] : STATUS[n.state]) });
      row.style.paddingLeft = 4 + depth * 15 + 'px';
      const toggle = () => { const k = p.view + n.id; p.open.has(k) ? p.open.delete(k) : p.open.add(k); store.set('open.' + p.name, [...p.open].slice(-3000)); drawPane(p); };
      const tw = el('span', { className: 'tw', textContent: n.many ? (open ? '▼' : '▶') : '' });
      if (n.many) tw.onclick = ev => { ev.stopPropagation(); toggle(); };
      row.append(tw);
      if (n.state !== undefined) row.append(el('span', { className: 'dot ' + n.state }));
      row.append(icon(n.icon), el('span', { textContent: n.label }));
      const co = checkout.mark(n.ref); if (co) row.append(co);
      if (n.sub) row.append(el('span', { className: 'sub', textContent: n.sub }));
      const i = p.rows.length; p.rows.push({ n, row, open, toggle });
      row.onclick = ev => { activePane = p.name; choose(p, i, ev); };
      row.ondblclick = () => { if (n.ref && !['folder', 'node', 'gone'].includes(n.ref.kind)) openRef(n.ref); else if (n.many) toggle(); };
      row.oncontextmenu = ev => { ev.preventDefault(); ev.stopPropagation(); activePane = p.name; if (!n.ref || !picked.some(r => same(r, n.ref))) choose(p, i, {}); menu(ev.clientX, ev.clientY, actions()); };
      if (n.ref && !['node', 'gone'].includes(n.ref.kind)) {
        row.draggable = true;
        row.ondragstart = ev => { if (!picked.some(r => same(r, n.ref))) choose(p, i, {}); dragged = [...picked]; ev.dataTransfer.effectAllowed = 'all'; ev.dataTransfer.setData('text/plain', n.ref.name); document.body.classList.add('dragging'); };
        row.ondragend = () => { dragged = null; document.body.classList.remove('dragging'); };
      }
      if (n.ref && ['folder', 'instances'].includes(n.ref.kind)) dropZone(row, () => n.ref);
      out.append(row);
      if (open && !q) for (const k of n.kids()) add(k, depth + 1);
    };
    if (q) {
      const hits = V.flat().filter(n => n.label.toLowerCase().includes(q) || (n.sub || '').toLowerCase().includes(q));
      hits.slice(0, MAX_HITS).forEach(n => add({ ...n, many: false }, 0));
      if (!hits.length) out.append(el('div', { className: 'hint', textContent: T('common.nothing_found') }));
      if (hits.length > MAX_HITS) out.append(el('div', { className: 'hint', textContent: T('ide.more', { count: hits.length - MAX_HITS }) }));
    } else {
      const roots = V.roots(); roots.forEach(n => add(n, 0));
      if (!roots.length) out.append(el('div', { className: 'hint', textContent: T('ide.empty.' + p.view) }));
    }
    p.tree.replaceChildren(out); p.tree.scrollTop = at; mark();
  }
  function mark() { for (const p of Object.values(panes)) p.rows?.forEach(r => r.row.classList.toggle('sel', p.name === activePane && !!r.n.ref && picked.some(x => same(x, r.n.ref)))); }
  function pick(refs) { picked = refs; mark(); buttons(); }
  function choose(p, i, ev) {
    const ref = p.rows[i].n.ref;
    if (ev.shiftKey && anchor?.p === p) {
      const [a, b] = [anchor.i, i].sort((x, y) => x - y);
      return pick(p.rows.slice(a, b + 1).map(r => r.n.ref).filter(r => r && r.kind !== 'node'));
    }
    anchor = { p, i };
    if (!ref) return pick([]);
    if (ev.ctrlKey || ev.metaKey) return pick(picked.some(r => same(r, ref)) ? picked.filter(r => !same(r, ref)) : [...picked, ref]);
    pick([ref]);
  }
  function treeKey(p, ev) {
    const i = p.rows.findIndex(r => r.n.ref && same(r.n.ref, picked[picked.length - 1]));
    const go = j => { if (p.rows[j]) { activePane = p.name; choose(p, j, {}); p.rows[j].row.scrollIntoView({ block: 'nearest' }); } };
    const r = p.rows[i];
    const does = { ArrowDown: () => go(i + 1), ArrowUp: () => go(Math.max(0, i - 1)), ArrowRight: () => r?.n.many && !r.open && r.toggle(), ArrowLeft: () => r?.open && r.toggle(), Enter: () => ACT.open(), Delete: () => ACT.remove(), F2: () => ACT.rename() }[ev.key];
    if (does) { ev.preventDefault(); does(); }
  }

  // Open the way to an object in the model and select it.
  function reveal(ref) {
    const inTop = ref.kind === 'templates' || VISUALS.includes(ref.kind);
    const p = panes[inTop ? 'top' : 'bottom'], view = ref.kind === 'templates' ? 'templates' : inTop ? 'visuals' : ref.kind === 'devices' ? 'deployment' : 'model';
    if (view === 'visuals' && docKind && docKind !== ref.kind) { docKind = ''; p.kind.value = ''; }
    p.view = view; p.find.value = ''; store.set('view.' + p.name, view);
    if (inTop) { let f = D.folders[view].items[itemKey(ref)] || ''; while (f) { p.open.add(view + 'f:' + f); f = f.includes('/') ? f.slice(0, f.lastIndexOf('/')) : ''; } }
    else for (let o = by.instances.get(ref.name), n = 0; o?.parent && n < 50; o = by.instances.get(o.parent), n++) p.open.add('modeli:' + o.parent);
    activePane = p.name; picked = [ref]; draw();
    p.rows.find(r => same(r.n.ref, ref))?.row.scrollIntoView({ block: 'nearest' });
  }

  // ------------------------------------------------------------------ dragging
  let dragged = null;
  function mayDrop(target) {
    if (!dragged?.length) return false;
    const tree = target.tree;
    const fits = r => tree === 'templates' ? r.kind === 'templates' || r.kind === 'folder' && r.tree === tree : tree === 'visuals' ? VISUALS.includes(r.kind) || r.kind === 'folder' && r.tree === tree : false;
    if (target.kind === 'folder' || target.kind === 'root' && ['templates', 'visuals'].includes(tree)) return dragged.every(fits) && !dragged.some(r => same(r, target));
    return (target.kind === 'instances' || tree === 'model') && dragged.length === 1 && dragged[0].kind === 'templates';
  }
  function dropZone(node, target, back) {
    node.addEventListener('dragover', ev => {
      if (back && ev.target !== node || !mayDrop(target())) return;
      ev.preventDefault(); ev.stopPropagation(); if (!back) node.classList.add('drop');
    });
    node.addEventListener('dragleave', () => node.classList.remove('drop'));
    node.addEventListener('drop', ev => {
      node.classList.remove('drop');
      const t = target(), refs = dragged;
      if (back && ev.target !== node || !mayDrop(t)) return;
      ev.preventDefault(); ev.stopPropagation();
      if (t.kind === 'instances' || t.tree === 'model') fails(newObject(refs[0].name, t.kind === 'instances' ? t.name : ''));
      else fails(moveTo(refs, t.tree, t.kind === 'folder' ? t.name : null));
    });
  }
  async function moveTo(refs, tree, path) {
    const items = refs.filter(r => r.kind !== 'folder').map(itemKey);
    if (items.length) D.folders = await api('/api/ide/folders', { tree, op: 'put', items, path });
    for (const f of refs.filter(r => r.kind === 'folder')) {
      const to = (path ? path + '/' : '') + f.name.slice(f.name.lastIndexOf('/') + 1);
      if (to !== f.name) D.folders = await api('/api/ide/folders', { tree, op: 'move', path: f.name, to });
    }
    if (path) panes.top.open.add(tree + 'f:' + path);
    index(); draw();
  }

  // ------------------------------------------------------------------ dialogs and menu
  // Ask for text; `fields` are [key, label, value or [[value, label]…]]. Null = cancelled.
  function ask({ title, text, body, fields = [], ok, danger, check }) {
    return new Promise(done => {
      const f = $('#dlg-form'), err = el('p', { className: 'err' }), inputs = {};
      const rows = fields.flatMap(([key, label, value]) => {
        const i = Array.isArray(value) ? el('select', {}, ...value.map(([v, l]) => el('option', { value: v, textContent: l }))) : el('input', { value: value || '', autocomplete: 'off' });
        inputs[key] = i; return [el('label', { textContent: label }), i];
      });
      const go = el('button', { type: 'submit', className: 'btn' + (danger ? ' danger' : ''), textContent: ok });
      let result = null;
      f.replaceChildren(el('h3', { textContent: title }), ...(text ? [el('p', { textContent: text })] : []), ...(body ? [body] : []), ...rows, err,
        el('div', { className: 'foot' }, el('button', { type: 'button', className: 'btn sec', textContent: T('common.cancel'), onclick: () => $('#dlg').close() }), go));
      f.onsubmit = async ev => {
        ev.preventDefault(); err.textContent = ''; go.disabled = true;
        const v = Object.fromEntries(Object.entries(inputs).map(([k, i]) => [k, i.value.trim()]));
        try { const e = await check?.(v); if (e) { err.textContent = e; return; } result = v; $('#dlg').close(); }
        catch (e) { err.textContent = e.message; } finally { go.disabled = false; }
      };
      $('#dlg').onclose = () => done(result);
      $('#dlg').showModal(); f.querySelector('input:not([type=checkbox])')?.select();
    });
  }
  let menuEl = null;
  const closeMenu = () => { menuEl?.remove(); menuEl = null; };
  function menu(x, y, items) {
    closeMenu(); if (!items.length) return;
    menuEl = el('div', { className: 'menu' }, ...items.map(i => i === '-' ? el('hr') : el('button', { type: 'button', disabled: !!i.off, onclick() { closeMenu(); fails(i.run()); } }, icon(i.icon || ''), i.label)));
    menuEl.querySelectorAll('button').forEach((b, k) => { if (!items.filter(i => i !== '-')[k].icon) b.firstChild.style.visibility = 'hidden'; });
    document.body.append(menuEl);
    const r = menuEl.getBoundingClientRect();
    menuEl.style.left = Math.max(4, Math.min(x, innerWidth - r.width - 8)) + 'px'; menuEl.style.top = Math.max(4, Math.min(y, innerHeight - r.height - 8)) + 'px';
  }
  addEventListener('pointerdown', ev => { if (menuEl && !menuEl.contains(ev.target)) closeMenu(); }, true);
  addEventListener('blur', closeMenu);
  addEventListener('keydown', ev => {
    if (ev.key === 'Escape') closeMenu();
    if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 's') { ev.preventDefault(); send(current, 'save'); }
  });

  // ------------------------------------------------------------------ actions
  const engName = kind => v => !/^[A-Za-z][A-Za-z0-9_-]*$/.test(v.name) ? T('eng.err.name') : by[kind].has(v.name) ? T('eng.err.exists', { name: v.name }) : '';
  const visualName = kind => v => {
    const k = kind || v.kind;
    return !/^[\p{L}\p{N} _\-.+()&/]{1,80}$/u.test(v.name) ? T('hmie.name_rule') : D.docs.some(d => d.kind === k && d.name === v.name) ? T('hmie.name_exists') : '';
  };
  const one = kind => picked.length === 1 && (!kind || picked[0].kind === kind) ? picked[0] : null;
  const pickedFolder = tree => { const r = one(); return r?.kind === 'folder' && r.tree === tree ? r.name : null; };
  let nr = 0;
  function openNew(kind, name, extra, title) {
    const folder = kind === 'templates' ? pickedFolder('templates') : VISUALS.includes(kind) ? pickedFolder('visuals') : null;
    openTab({ id: 'new:' + ++nr, kind, name, fresh: true, folder, title: name || title, url: url(kind, name, { new: '1', ...extra }) });
  }
  async function newTemplate(parent) {
    const v = await ask({ title: T(parent ? 'ide.derive_title' : 'ide.new_template', { name: parent }), fields: [['name', T('eng.f.name'), parent ? parent + '_2' : '']], ok: T('ide.create'), check: engName('templates') });
    if (v) openNew('templates', v.name, parent ? { parent } : {});
  }
  async function newObject(template, parent) {
    const v = await ask({
      title: T('ide.new_object'), text: parent ? T('ide.under', { name: parent }) : '', ok: T('ide.create'), check: engName('instances'),
      fields: [['name', T('eng.f.name'), ''], ...(template ? [] : [['template', T('eng.f.template'), D.model.templates.map(t => [t.name, t.name])]])],
    });
    if (v) openNew('instances', v.name, { template: template || v.template, parent: parent || '' });
  }
  async function newDevice() {
    const v = await ask({ title: T('ide.new_device'), fields: [['name', T('eng.f.name'), '']], ok: T('ide.create'), check: engName('devices') });
    if (v) openNew('devices', v.name, {});
  }
  async function newVisual(kind, applies) {
    const v = await ask({ title: { display: T('hmie.new_display'), faceplate: T('hmie.new_faceplate'), symbol: T('hmie.new_symbol') }[kind], text: applies ? T('ide.for_template', { name: applies }) : '', fields: [['name', T('hmie.new_name'), applies || '']], ok: T('ide.create'), check: visualName(kind) });
    if (v) openNew(kind, v.name, applies ? { applies } : {});
  }
  async function newFolder(tree) {
    const under = pickedFolder(tree);
    const v = await ask({
      title: T('ide.new_folder'), text: under ? T('ide.under', { name: under }) : '', fields: [['name', T('eng.f.name'), '']], ok: T('ide.create'),
      check: async x => { if (!x.name) return T('ide.err.folder_name'); D.folders = await api('/api/ide/folders', { tree, op: 'create', path: (under ? under + '/' : '') + x.name }); },
    });
    if (!v) return;
    if (under) panes.top.open.add(tree + 'f:' + under);
    index(); draw();
  }

  const ACT = {
    open() { for (const r of picked) if (!['folder', 'node', 'gone'].includes(r.kind)) openRef(r); },
    async rename() {
      if (VISUALS.includes(one()?.kind)) return renameVisual(one());
      const f = one('folder'); if (!f) return;
      const up = f.name.includes('/') ? f.name.slice(0, f.name.lastIndexOf('/') + 1) : '';
      const v = await ask({
        title: T('ide.rename_folder'), fields: [['name', T('eng.f.name'), f.name.slice(up.length)]], ok: T('common.save'),
        check: async x => { if (!x.name || x.name.includes('/')) return T('ide.err.folder_name'); D.folders = await api('/api/ide/folders', { tree: f.tree, op: 'move', path: f.name, to: up + x.name }); },
      });
      if (!v) return;
      panes.top.open.add(f.tree + 'f:' + up + v.name); index(); pick([{ ...f, name: up + v.name }]); draw();
    },
    async duplicate() {
      const r = one(); if (!r || ['folder', 'node', 'gone'].includes(r.kind)) return;
      const visual = VISUALS.includes(r.kind);
      let n = 2; while (exists({ kind: r.kind, name: `${r.name}_${n}` })) n++;
      const v = await ask({
        title: T('ide.duplicate_title', { name: r.name }), fields: [['name', T('eng.f.name'), `${r.name}_${n}`]], ok: T('ide.duplicate'),
        check: async x => {
          const e = visual ? visualName(r.kind)(x) : engName(r.kind)(x); if (e || !visual) return e;
          const d = await api(`/api/hmi/doc?kind=${r.kind}&name=${encodeURIComponent(r.name)}&version=latest`);
          if (r.kind === 'display' && d.doc.title === r.name) d.doc.title = x.name;
          // Which faceplate belongs to a template must stay clear: the copy starts without.
          if (r.kind === 'faceplate') d.doc.appliesTo = [];
          await api('/api/hmi/save', { kind: r.kind, name: x.name, doc: d.doc, comment: T('ide.copy_of', { name: r.name, version: d.version }) });
        },
      });
      if (!v) return;
      if (!visual) { openNew(r.kind, v.name, { copy: r.name }); return; }
      const folder = D.folders.visuals.items[itemKey(r)];
      if (folder) await api('/api/ide/folders', { tree: 'visuals', op: 'put', items: [`${r.kind}/${v.name}`], path: folder });
      const ref = { kind: r.kind, name: v.name };
      await load(); reveal(ref); openRef(ref);
    },
    async remove() {
      const folder = one('folder');
      if (folder) {
        if (!await ask({ title: T('ide.remove_folder', { name: folder.name }), text: T('ide.remove_folder_text'), ok: T('ide.remove'), danger: true })) return;
        D.folders = await api('/api/ide/folders', { tree: folder.tree, op: 'remove', path: folder.name });
        index(); pick([]); draw(); return;
      }
      if (picked.length && picked.every(r => VISUALS.includes(r.kind))) return removeVisuals(picked);
      const refs = picked.filter(r => ENG.includes(r.kind)); if (!refs.length || refs.length !== picked.length) return;
      const going = new Set(refs.map(itemKey));
      for (const r of refs) {
        const uses = (r.kind === 'templates' ? [...(derived.get(r.name) || []), ...(made.get(r.name) || [])] : r.kind === 'instances' ? kids.get(r.name) || [] : onDevice.get(r.name) || []).filter(o => !going.has(o.name));
        if (uses.length) throw new Error(T('ide.in_use', { name: r.name, count: uses.length, list: uses.slice(0, 5).map(o => o.name).join(', ') + (uses.length > 5 ? ' …' : '') }));
      }
      const list = refs.slice(0, 15).map(r => r.name).join(', ') + (refs.length > 15 ? ' …' : '');
      const gone = await ask({
        title: T('ide.remove_title', { count: refs.length }), text: `${list}\n\n${T('ide.remove_text')}`, ok: T('ide.remove'), danger: true,
        check: async () => { await api('/api/eng/save', { changes: Object.fromEntries(ENG.map(k => ['delete_' + k, refs.filter(r => r.kind === k).map(r => r.name)])), take: true }); },
      });
      if (!gone) return;
      for (const r of refs) { const t = tabs.find(x => same(x, r)); if (t) close(t, true); }
      picked = []; await load(); send(null, 'reload');
    },
    async export() {
      const refs = picked.flatMap(r => r.kind === 'folder' ? inFolder(r) : [r]).filter(r => !['node', 'gone'].includes(r.kind));
      const out = { skipper: 'export', format: 1 };
      for (const k of ENG) { const l = refs.filter(r => r.kind === k).map(r => { const { version, ...o } = by[k].get(r.name); return o; }); if (l.length) out[k] = l; }
      const visuals = refs.filter(r => VISUALS.includes(r.kind));
      if (visuals.length) out.visuals = [];
      for (const r of visuals) { const d = await api(`/api/hmi/doc?kind=${r.kind}&name=${encodeURIComponent(r.name)}&version=latest`); out.visuals.push({ kind: r.kind, name: r.name, version: d.version, doc: d.doc }); }
      if (!refs.length) return;
      const a = el('a', { href: URL.createObjectURL(new Blob([JSON.stringify(out, null, 2)], { type: 'application/json' })), download: `skipper-${(refs.length === 1 ? refs[0].name : `${refs.length}-items`).replace(/[^\p{L}\p{N}_-]+/gu, '-')}.json` });
      a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    },
    import() { $('#file').click(); },
    bulk() { openTab({ id: 'all', kind: 'all', name: '', title: T('ide.bulk'), url: '/eng?embed=1&kind=all' }); },
    io() { openTab({ id: 'io', kind: 'all', name: '', title: T('io.title'), url: '/io?embed=1' }); },
    deploy: () => putLive('deploy'),
    undeploy: () => putLive('undeploy'),
    deploy_all() { openTab({ id: 'deploy', kind: 'deploy', name: '', title: T('ide.deploy_all'), url: '/eng?embed=1&kind=deploy' }); },
    async refresh() { await load(); send(null, 'reload'); },
    new(ev) { const b = ev.currentTarget.getBoundingClientRect(); menu(b.left, b.bottom + 2, newItems()); },
  };
  const checkout = IdeCheckout({
    api, ask, el, isDirty: r => tabs.some(t => t.dirty && same(t, r)),
    async changed(undone) {
      await load();
      for (const t of tabs) send(t, undone.some(r => same(t, r)) ? 'discard' : 'reload');
    },
  });
  const live = IdeDeploy({ api, ask, el, toast, model: () => D.model, deployed: () => D.deployed, kids: () => kids });
  async function putLive(op) {
    const refs = live.can(picked)[op], unsaved = op === 'deploy' && refs.find(r => tabs.some(t => t.dirty && same(t, r)));
    if (unsaved) throw new Error(T('ide.dep.save_first', { name: unsaved.name }));
    if (await live.run(op, refs)) { await load(); send(null, 'reload'); }
  }
  // Deploy and Undeploy, for the menu of what is selected.
  function liveItems() {
    const can = live.can(picked);
    return ['deploy', 'undeploy'].filter(op => can[op].length).map(op => ({ icon: op === 'deploy' ? 'deploy' : '', label: T('ide.' + op) + '…', run: ACT[op] }));
  }
  async function usedIn(r) {
    const { uses } = await api(`/api/hmi/uses?kind=${r.kind}&name=${encodeURIComponent(r.name)}`);
    return uses.length ? T('ide.used_in', { name: r.name, list: uses.slice(0, 8).map(u => u.name).join(', ') + (uses.length > 8 ? ' …' : '') }) : '';
  }
  async function renameVisual(r) {
    const open = tabs.find(x => same(x, r));
    if (open?.dirty) throw new Error(T('ide.save_tab', { name: r.name }));
    const v = await ask({
      title: T('ide.rename_title', { name: r.name }), text: await usedIn(r), fields: [['name', T('eng.f.name'), r.name]], ok: T('ide.rename'),
      check: async x => visualName(r.kind)(x) || void await api('/api/hmi/rename', { ...r, to: x.name }),
    });
    if (!v) return;
    const to = { kind: r.kind, name: v.name }, folder = D.folders.visuals.items[itemKey(r)];
    if (folder) { await api('/api/ide/folders', { tree: 'visuals', op: 'put', items: [itemKey(to)], path: folder }); await api('/api/ide/folders', { tree: 'visuals', op: 'put', items: [itemKey(r)] }); }
    if (open) close(open, true);
    await load(); reveal(to); if (open) openRef(to);
  }
  async function removeVisuals(refs) {
    const used = (await Promise.all(refs.slice(0, 30).map(usedIn))).filter(Boolean);
    const gone = await ask({
      title: T('ide.remove_title', { count: refs.length }), ok: T('ide.remove'), danger: true,
      text: [refs.slice(0, 15).map(r => r.name).join(', ') + (refs.length > 15 ? ' …' : ''), ...used, T('ide.remove_visual_text')].join('\n\n'),
      check: async () => { for (const r of refs) if (exists(r)) { await api('/api/hmi/remove', r); D.docs = D.docs.filter(d => !(d.kind === r.kind && d.name === r.name)); } },
    });
    if (gone) for (const r of refs) { const t = tabs.find(x => same(x, r)); if (t) close(t, true); }
    if (gone) picked = [];
    await load(); send(null, 'reload');
  }
  // A visual that a template inherits, as a copy of its own.
  async function variant(m) {
    const kind = VISUALS.find(k => k === m.kind), template = String(m.template); if (!kind || !m.doc) return;
    let name = template, n = 2; while (exists({ kind, name })) name = `${template}_${n++}`;
    const v = await ask({
      title: T('ide.variant_title', { name: m.name, template }), fields: [['name', T('eng.f.name'), name]], ok: T('ide.create'),
      check: async x => {
        const e = visualName(kind)(x); if (e) return e;
        const doc = m.doc; delete doc.version;
        if (kind === 'faceplate') doc.appliesTo = [template]; else doc.template = template;
        await api('/api/hmi/save', { kind, name: x.name, doc, comment: T('ide.variant_of', { name: m.name }) });
      },
    });
    if (!v) return;
    await load(); send(null, 'reload'); openRef({ kind, name: v.name });
  }
  function inFolder(f) {
    const F = D.folders[f.tree];
    return Object.entries(F.items).filter(([, p]) => p === f.name || p.startsWith(f.name + '/')).map(([i]) => f.tree === 'templates' ? { kind: 'templates', name: i } : { kind: i.slice(0, i.indexOf('/')), name: i.slice(i.indexOf('/') + 1) }).filter(exists);
  }
  function newItems() {
    const tpl = one('templates')?.name, obj = one('instances')?.name;
    return [
      { icon: 'instances', label: T('ide.new_object'), off: !D.model.templates.length, run: () => newObject(tpl, obj) },
      { icon: 'templates', label: T('ide.new_template'), run: () => newTemplate() },
      ...(tpl ? [{ icon: 'templates', label: T('ide.derive', { name: tpl }), run: () => newTemplate(tpl) }] : []),
      { icon: 'devices', label: T('ide.new_device'), run: newDevice }, '-',
      { icon: 'display', label: T('hmie.new_display'), run: () => newVisual('display') },
      { icon: 'faceplate', label: T('hmie.new_faceplate'), run: () => newVisual('faceplate', tpl) },
      { icon: 'symbol', label: T('hmie.new_symbol'), run: () => newVisual('symbol') }, '-',
      { icon: 'folder', label: T('ide.new_folder'), run: () => newFolder(panes.top.view) }];
  }
  // Menu for what is selected.
  function actions() {
    const r = one(), out = [], tree = activePane === 'top' ? panes.top.view : null;
    const open = { label: T('ide.open'), run: ACT.open }, dup = { label: T('ide.duplicate') + '…', run: ACT.duplicate }, rm = { label: T('ide.remove') + '…', run: ACT.remove }, exp = { label: T('ide.export'), run: ACT.export };
    if (!picked.length) return tree ? [...(tree === 'templates' ? [newItems()[1]] : newItems().filter(i => ['display', 'faceplate', 'symbol'].includes(i.icon))), { icon: 'folder', label: T('ide.new_folder'), run: () => newFolder(tree) }] : newItems().slice(0, 1);
    if (picked.some(x => x.kind === 'gone')) return liveItems();
    if (!r) return [...liveItems(), open, ...checkout.items(picked), exp, ...(picked.every(x => ENG.includes(x.kind)) || picked.every(x => VISUALS.includes(x.kind)) ? ['-', rm] : [])];
    if (r.kind === 'node') return [{ icon: 'deploy', label: T('ide.deploy_all'), run: ACT.deploy_all }, { icon: 'devices', label: T('ide.new_device'), run: newDevice }];
    if (r.kind === 'folder') return [...(r.tree === 'templates' ? [newItems()[1]] : newItems().filter(i => ['display', 'faceplate', 'symbol'].includes(i.icon))), { icon: 'folder', label: T('ide.new_folder'), run: () => newFolder(r.tree) }, '-', { label: T('ide.rename') + '…', run: ACT.rename }, exp, rm];
    out.push(open, ...checkout.items(picked), ...liveItems(), '-');
    if (r.kind === 'templates') out.push({ icon: 'instances', label: T('ide.new_object'), run: () => newObject(r.name) }, { icon: 'templates', label: T('ide.derive', { name: r.name }), run: () => newTemplate(r.name) }, { icon: 'faceplate', label: T('hmie.new_faceplate'), run: () => newVisual('faceplate', r.name) }, { icon: 'display', label: T('hmie.new_display'), run: () => newVisual('display', r.name) }, '-');
    if (r.kind === 'instances') out.push({ icon: 'instances', label: T('ide.new_under'), run: () => newObject('', r.name) }, { icon: 'templates', label: T('ide.open_template'), run: () => { const ref = { kind: 'templates', name: by.instances.get(r.name).template }; reveal(ref); openRef(ref); } }, '-');
    if (r.kind === 'display') out.push({ icon: 'display', label: T('ide.show'), run: () => window.open(`/hmi?d=${encodeURIComponent(r.name)}&version=latest`, '_blank') }, '-');
    out.push(dup); if (VISUALS.includes(r.kind)) out.push({ label: T('ide.rename') + '…', run: ACT.rename }); out.push(exp, rm);
    return out;
  }
  function buttons() {
    const real = picked.filter(r => !['folder', 'node', 'gone'].includes(r.kind)), can = live.can(picked);
    const off = { open: !real.length, duplicate: real.length !== 1 || picked.length !== 1, remove: !picked.length || !(one('folder') || picked.every(r => ENG.includes(r.kind)) || picked.every(r => VISUALS.includes(r.kind))), export: !picked.length || !!one('node') || !real.length && !one('folder'), deploy: !can.deploy.length, undeploy: !can.undeploy.length };
    document.querySelectorAll('#bar [data-do]').forEach(b => { b.disabled = !!off[b.dataset.do]; });
  }
  function describe() {
    let changed = gone.length; for (const o of D.model.instances) if (status('instances', o) !== 'ok') changed++;
    $('#state').textContent = T('ide.summary', { templates: D.model.templates.length, instances: D.model.instances.length, visuals: D.docs.length }) + (changed ? ' · ' + T('ide.to_deploy', { count: changed }) : '');
  }

  // ------------------------------------------------------------------ importing a file
  async function importFiles(files) {
    const all = { templates: [], instances: [], devices: [], visuals: [] }, steps = [];
    for (const f of files) {
      let j; try { j = JSON.parse(await f.text()); } catch { throw new Error(T('ide.imp.bad', { file: f.name })); }
      alarmScale(j);
      let n = 0;
      for (const k in all) if (Array.isArray(j?.[k])) for (const o of j[k]) if (o && typeof o.name === 'string' && (k !== 'visuals' || VISUALS.includes(o.kind) && o.doc)) { all[k].push(o); n++; }
      // Step and condition texts from `skipper step7 --units`.
      if (Array.isArray(j?.step_texts)) for (const s of j.step_texts) if (s?.scope && Number.isInteger(s.step_no) && typeof s.text === 'string') { steps.push(s); n++; }
      if (!n) throw new Error(T('ide.imp.bad', { file: f.name }));
    }
    const rows = Object.entries(all).flatMap(([k, l]) => l.map(o => {
      const kind = k === 'visuals' ? o.kind : k;
      const use = el('input', { type: 'checkbox', checked: true }), name = el('input', { value: o.name });
      name.readOnly = k !== 'visuals';   // objects refer to each other by name
      const state = el('span', { className: 'muted' });
      const show = () => { state.textContent = T(exists({ kind, name: name.value.trim() }) ? 'ide.imp.new_version' : 'ide.imp.new'); };
      name.oninput = show; show();
      return { k, o, kind, use, name, tr: el('tr', {}, el('td', {}, use), el('td', {}, icon(kind)), el('td', {}, name), el('td', {}, state)) };
    }));
    const useSteps = el('input', { type: 'checkbox', checked: true });
    const stepRow = steps.length ? [el('tr', {}, el('td', {}, useSteps), el('td', {}), el('td', { colSpan: 2 }, T('ide.imp.steps', { count: steps.length })))] : [];
    const done = await ask({
      title: T('ide.imp.title'), text: T('ide.imp.text'), ok: T('ide.import'),
      body: el('div', { className: 'scroll' }, el('table', {}, el('tbody', {}, ...stepRow, ...rows.map(r => r.tr)))),
      check: async () => {
        const chosen = rows.filter(r => r.use.checked);
        const changes = Object.fromEntries(ENG.map(k => [k, chosen.filter(r => r.k === k).map(r => r.o)]));
        const visuals = chosen.filter(r => r.k === 'visuals');
        for (const r of visuals) if (!/^[\p{L}\p{N} _\-.+()&/]{1,80}$/u.test(r.name.value.trim())) return `${r.name.value}: ${T('hmie.name_rule')}`;
        if (ENG.some(k => changes[k].length)) await api('/api/eng/save', { changes, comment: T('ide.imp.comment'), take: true });
        for (const r of visuals) {
          const name = r.name.value.trim();
          try { await api('/api/hmi/save', { kind: r.kind, name, doc: r.o.doc, comment: T('ide.imp.comment') }); }
          catch (e) { const now = exists({ kind: r.kind, name }) && await api(`/api/hmi/doc?kind=${r.kind}&name=${encodeURIComponent(name)}&version=latest`); if (!now || canon(now.doc) !== canon(r.o.doc)) throw new Error(`${name}: ${e.message}`); }
          r.use.checked = false; r.use.disabled = true;   // a second try goes on with the rest
        }
        while (useSteps.checked && steps.length) {
          await Promise.all(steps.slice(0, 8).map(s => api('/api/trend/steptext', { scope: s.scope, step_no: s.step_no, lang: '', text: s.text }, 'PUT')));
          steps.splice(0, 8);
        }
      },
    });
    await load();
    if (done) { send(null, 'reload'); toast(T('ide.imp.done')); }
  }

  // ------------------------------------------------------------------ tabs in the middle
  let tabs = [], current = null;
  const url = (kind, name, extra) => {
    const visual = VISUALS.includes(kind), q = new URLSearchParams({ embed: '1', kind, [visual ? 'd' : 'name']: name || '', ...extra });
    return (visual ? '/hmi/edit?' : '/eng?') + q;
  };
  const openRef = r => openTab({ id: `${r.kind}:${r.name}`, kind: r.kind, name: r.name, title: r.name, url: url(r.kind, r.name) });
  function openTab(t) {
    const have = tabs.find(x => x.id === t.id);
    if (!have) tabs.push(t);
    show(have || t);
  }
  function show(t) {
    current = t;
    if (t && !t.frame) { t.frame = el('iframe', { src: t.url, title: t.title }); $('#frames').append(t.frame); }
    for (const x of tabs) if (x.frame) x.frame.style.visibility = x === t ? 'visible' : 'hidden';
    $('#start').hidden = !!t; drawTabs();
  }
  function drawTabs() {
    $('#tabs').replaceChildren(...tabs.map(t => {
      const n = el('div', { className: 'tab' + (t === current ? ' on' : '') + (t.dirty ? ' dirty' : ''), title: t.title }, icon(t.kind), el('span', { className: 'name', textContent: t.title }),
        el('button', { type: 'button', className: 'x', textContent: '×', title: T('common.close'), onclick(ev) { ev.stopPropagation(); close(t); } }));
      n.onclick = () => { show(t); const ref = { kind: t.kind, name: t.name }; if (!t.fresh && exists(ref)) reveal(ref); };
      n.onauxclick = ev => { if (ev.button === 1) close(t); };
      return n;
    }));
    $('#tabs .on')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    store.set('tabs', { open: tabs.filter(t => !t.fresh).map(({ id, kind, name }) => ({ id, kind, name })), current: current?.id });
  }
  function close(t, sure) {
    if (t.dirty && !sure && !confirm(T('ide.close_confirm', { name: t.title }))) return;
    const i = tabs.indexOf(t); if (i < 0) return;
    tabs.splice(i, 1); t.frame?.remove();
    if (current === t) show(tabs[Math.min(i, tabs.length - 1)] || null); else drawTabs();
    if (!sure && !t.fresh) fails(checkout.closed(t).then(done => { if (done) { draw(); toast(T('checkout.closed', { name: t.title })); } }));
  }
  const send = (t, what) => { for (const x of t ? [t] : tabs) x.frame?.contentWindow.postMessage({ skipper: what }, location.origin); };
  addEventListener('message', async ev => {
    if (ev.origin !== location.origin) return;
    const t = tabs.find(x => x.frame?.contentWindow === ev.source), m = ev.data; if (!t || !m) return;
    if (m.skipper === 'dirty') { t.dirty = !!m.dirty; drawTabs(); }
    if (m.skipper === 'open') openRef({ kind: String(m.kind), name: String(m.name) });
    if (m.skipper === 'new-visual' && VISUALS.includes(m.kind)) fails(newVisual(m.kind, String(m.template)));
    if (m.skipper === 'variant') fails(variant(m));
    if (m.skipper === 'saved' || m.skipper === 'changed') fails((async () => {
      const ref = m.skipper === 'saved' ? { kind: String(m.kind), name: String(m.name) } : null;
      if (t.fresh && ref) {
        if (t.folder) await api('/api/ide/folders', { tree: ref.kind === 'templates' ? 'templates' : 'visuals', op: 'put', items: [itemKey(ref)], path: t.folder });
        Object.assign(t, { fresh: false, id: `${ref.kind}:${ref.name}`, kind: ref.kind, name: ref.name, title: ref.name, isNew: true });
      }
      await load();
      if (t.isNew) { t.isNew = false; reveal(ref); drawTabs(); }
      for (const x of tabs) if (x !== t) send(x, 'reload');
    })());
  });
  addEventListener('beforeunload', ev => { if (tabs.some(t => t.dirty)) { ev.preventDefault(); ev.returnValue = ''; } });

  function splitter(bar, prop, min, max, of) {
    const set = v => $('#main').style.setProperty(prop, v);
    const kept = store.get('size' + prop); if (kept) set(kept);
    bar.onpointerdown = ev => {
      bar.setPointerCapture(ev.pointerId); document.body.classList.add('dragging');
      bar.onpointermove = e => { const v = of(e, $('#left').getBoundingClientRect()); set(v); store.set('size' + prop, v); };
      bar.onpointerup = () => { bar.onpointermove = null; document.body.classList.remove('dragging'); };
    };
    const clamp = v => Math.min(max, Math.max(min, v));
    return clamp;
  }

  async function start() {
    await I18n.init();
    document.title = `Skipper · ${T('ide.title')}`;
    $('#lang').append(I18n.picker());
    const width = splitter($('#split-v'), '--left', 180, 800, (e, r) => width(e.clientX - r.left) + 'px');
    const height = splitter($('#split-h'), '--top', 15, 85, (e, r) => height((e.clientY - r.top) / r.height * 100) + '%');
    makePane('top', [['templates', T('ide.view.templates')], ['visuals', T('ide.view.visuals')]]);
    makePane('bottom', [['model', T('ide.view.model')], ['deployment', T('ide.view.deployment')], ['derivation', T('ide.view.derivation')]]);
    document.querySelectorAll('#bar [data-do]').forEach(b => { b.onclick = ev => fails(ACT[b.dataset.do](ev)); });
    $('#file').onchange = ev => { const files = [...ev.target.files]; ev.target.value = ''; if (files.length) fails(importFiles(files)); };
    $('#start').append(el('h2', { textContent: T('ide.start.title') }), ...['open', 'folders', 'drag', 'state'].map(k => el('p', { textContent: T('ide.start.' + k) })));
    try {
      $('#who').textContent = (await api('/api/info')).user;
      await load();
    } catch (e) { $('#start').replaceChildren(el('p', { className: 'err', textContent: e.message })); return; }
    const kept = store.get('tabs', { open: [] });
    for (const t of kept.open || []) {
      if (t.id === 'io') ACT.io(); else if (t.id === 'deploy' || t.id === 'all') ACT[t.id === 'all' ? 'bulk' : 'deploy_all'](); else if (exists(t)) tabs.push({ ...t, title: t.name, url: url(t.kind, t.name) });
    }
    show(tabs.find(t => t.id === kept.current) || null);
  }
  start();
})();
