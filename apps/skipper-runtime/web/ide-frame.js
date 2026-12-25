// Fits /eng and /hmi/edit in a tab of the development environment (/ide). Loaded at the end
// of both pages and does nothing unless the address has `embed=1`.
//
//   /eng?embed=1&kind=templates|instances|devices&name=X     one object
//        ...&new=1[&copy=Y][&parent=P][&template=T][&device=D]   a new one
//   /eng?embed=1&kind=deploy                                 deploying
//   /eng?embed=1&kind=all                                    all objects, bulk import
//   /hmi/edit?embed=1&kind=display|symbol|faceplate&d=X      one visual
//        ...&new=1[&applies=T]                               a new one, for template T
//
// The tab tells the development environment what happens in it with messages
// { skipper: 'dirty' | 'saved' | 'changed' | 'open' | 'new-visual' | 'variant', ... } and listens to
// { skipper: 'save' | 'reload' | 'discard' }.
'use strict';
(() => {
  const q = new URLSearchParams(location.search);
  if (!q.has('embed')) return;
  const tell = (skipper, data) => { if (parent !== window) parent.postMessage({ skipper, ...data }, location.origin); };
  const listen = on => addEventListener('message', ev => { if (ev.origin === location.origin && ev.source === parent) on[ev.data?.skipper]?.(); });
  const css = text => document.head.append(Object.assign(document.createElement('style'), { textContent: text }));
  // Same content, same text, whatever the order of the fields.
  const canon = v => JSON.stringify(v, (_, x) => x && typeof x === 'object' && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort(([a], [b]) => a < b ? -1 : 1)) : x);
  const want = q.get('kind'), isNew = q.has('new');
  let isDirty = false;
  const dirtyIs = d => { if (d !== isDirty) { isDirty = d; tell('dirty', { dirty: d }); } };

  if (document.getElementById('ed-body') || document.getElementById('editor')) engineering(); else visuals();

  // ------------------------------------------------------------------ /eng
  function engineering() {
    const all = want === 'all', deploy = want === 'deploy', one = !all && !deploy;
    css(`header h1, header a, header .meta, header #lang, header #logout, header .spacer { display:none; }
      ${all ? 'header { padding:4px 10px; }' : 'header, #side { display:none; } main { display:block; padding:0; } section { border:0; border-radius:0; }'}
      ${one ? `body { background:var(--panel); } #pending, #raw, #copy, #del, #undo { display:none !important; }
        #editor { height:100svh; display:flex; flex-direction:column; } .ed-body, body.has-pending .ed-body { flex:1; max-height:none; } body.has-pending { padding:0; }
        .ed-foot #ed-err { white-space:pre-line; max-height:120px; overflow:auto; }
        .ide-tabs { display:flex; gap:2px; align-items:end; border-bottom:1px solid var(--line); padding:6px 12px 0; }
        .ide-tabs button { background:none; border:1px solid transparent; border-bottom:0; border-radius:6px 6px 0 0; padding:5px 12px; font:inherit; color:var(--muted); cursor:pointer; }
        .ide-tabs button.on { background:var(--bg); border-color:var(--line); color:var(--text); }
        .ide-tabs input { margin:0 0 4px auto; width:200px; }
        .ide-off { display:none !important; }` : ''}`);

    let base = null, part = null, filter = '', comment = '', first = true, timer = null;
    const pristine = () => { base = null; if (S.draft && !S.isNew) { readForm(S.tab); base = canon(S.draft); } dirtyIs(S.isNew); };
    const check = () => { clearTimeout(timer); timer = setTimeout(() => { if (!S.draft || S.isNew) return; readForm(S.tab); dirtyIs(canon(S.draft) !== base); }, 150); };

    // The headings of the form become tabs.
    function split() {
      const body = $('#ed-body'); if (!body) return;
      const parts = [{ title: T('ide.part.general'), nodes: [] }];
      for (const n of body.children) {
        if (n.tagName === 'H3') parts.push({ title: n.firstChild.textContent.trim(), nodes: [] });
        parts[parts.length - 1].nodes.push(n);
      }
      if (S.tab !== 'devices') { body.append(gallery); parts.splice(S.tab === 'templates' ? parts.length - 1 : 2, 0, { title: T('ide.view.visuals'), nodes: [gallery] }); }
      const bar = document.createElement('div'); bar.className = 'ide-tabs';
      const find = document.createElement('input');
      const rows = () => document.querySelectorAll('#attrs tbody tr[data-i], #ovs tbody tr[data-a]');
      const narrow = () => rows().forEach(tr => {
        const text = (tr.dataset.a || '') + ' ' + [...tr.querySelectorAll('input')].map(i => i.value).join(' ');
        tr.hidden = !!filter && !text.toLowerCase().includes(filter.toLowerCase());
      });
      const show = title => {
        part = parts.some(p => p.title === title) ? title : parts[0].title;
        parts.forEach((p, i) => { bar.children[i].classList.toggle('on', p.title === part); p.nodes.forEach(n => n.classList.toggle('ide-off', p.title !== part)); });
        find.hidden = !parts.find(p => p.title === part).nodes.some(n => n.querySelector?.('#attrs, #ovs'));
      };
      parts.forEach(p => { const b = document.createElement('button'); b.type = 'button'; b.textContent = p.title; b.onclick = () => show(p.title); bar.append(b); });
      find.placeholder = T('ide.filter_attrs'); find.value = filter; find.oninput = () => { filter = find.value; narrow(); };
      bar.append(find); body.before(bar); show(part); narrow();
    }

    // True when nothing is left to save.
    async function save() {
      const kind = S.tab, fresh = S.isNew, err = $('#ed-err');
      if (!S.draft) return;
      if (SkipperCheckout.locked()) { toast(T('checkout.first')); return; }
      readForm(kind);
      if (!fresh && canon(S.draft) === base) { toast(T('ide.no_changes')); dirtyIs(false); return true; }
      err.textContent = '';
      apply(kind);
      if (err.isConnected && err.textContent) return;   // the form is not complete
      clearTimeout(previewTimer);
      const mine = S.draft, name = mine.name;
      const clear = () => { for (const k in KINDS) { S.pending[k].clear(); S.deleted[k].clear(); } };
      try {
        $('#apply').disabled = true;
        const r = await post('/api/eng/save', { changes: changes(), comment });
        clear(); comment = '';
        if (fresh) await SkipperCheckout.out(kind, name).catch(() => {});   // to go on with it
        await reload();
        tell('saved', { kind, name });
        toast(T('eng.saved_toast', { count: r.saved.length }));
        return true;
      } catch (e) {
        clear(); S.draft = mine; S.isNew = fresh; if (fresh) S.sel = null;
        renderEditor(); $('#ed-err').textContent = e.message; dirtyIs(true);
      }
    }

    const load0 = load, render0 = renderEditor;
    async function reload() { await load0(); pristine(); SkipperCheckout.show(); pictures(); }
    if (one) Object.assign(SkipperCheckout.hooks, {
      save, dirty: () => isDirty, done: async () => { await reload(); tell('changed'); },
      // Now, not after the short wait of `check`.
      unsaved: () => { if (!S.isNew) { readForm(S.tab); dirtyIs(canon(S.draft) !== base); } return isDirty; },
    });
    // Own and inherited visuals; the box outlives a redraw of the form.
    const gallery = document.createElement('div'); gallery.className = 'ide-visuals';
    let shown = '';
    async function pictures(again) {
      if (!one || S.tab === 'devices' || !S.draft) return;
      const own = S.tab === 'templates';
      if (S.isNew) { gallery.textContent = T('eng.save_first'); return; }
      const tpls = chain(own ? S.draft.name : S.draft.template).map(t => t.name).reverse();
      if (again && shown === tpls.join('/')) return;
      shown = tpls.join('/');
      try {
        if (!window.IdeVisuals) await new Promise((ok, no) => document.head.append(Object.assign(document.createElement('script'), { src: '/ide/visuals.js', onload: ok, onerror: no })));
        await IdeVisuals.fill(gallery, tpls, own, tell);
      } catch (e) { gallery.textContent = e.message || T('common.nothing_found'); }
    }
    window.renderEditor = function () {
      render0();
      if (!one || !S.draft) return;
      split();
      const b = $('#apply'); b.textContent = T('common.save'); b.onclick = save;
      const c = document.createElement('input');
      c.placeholder = T('eng.comment_ph'); c.value = comment; c.style.width = '260px'; c.oninput = () => { comment = c.value; };
      b.after(c);
      check();
    };
    window.load = async function () {
      await load0();
      if (!first) { tell('changed'); return; }
      first = false;
      if (all) return;
      S.tab = want;
      if (deploy) { renderEditor(); return; }
      if (!isNew) { select(q.get('name')); pristine(); pictures(); return; }
      const copy = q.get('copy') && saved(want, q.get('copy'));
      if (copy) { S.draft = clone(copy); delete S.draft.version; S.isNew = true; S.sel = null; } else $('#new').onclick();
      if (q.get('name')) S.draft.name = q.get('name');
      if (want === 'templates' && q.get('parent')) { S.draft.parent = q.get('parent'); S.draft.level = saved('templates', S.draft.parent)?.level || S.draft.level; }
      if (want === 'instances' && !copy) {
        S.draft.parent = q.get('parent') || null;
        S.draft.template = q.get('template') || '';
        S.draft.device = q.get('device') || saved('instances', S.draft.parent)?.device || S.draft.device;
      }
      renderEditor(); dirtyIs(true); pictures();
    };
    for (const e of ['input', 'change', 'click']) document.addEventListener(e, check);
    document.addEventListener('keydown', ev => { if (one && (ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 's') { ev.preventDefault(); save(); } });
    if (one) window.addEventListener('beforeunload', e => { if (isDirty) { e.preventDefault(); e.returnValue = ''; } });
    listen({ save: () => one && save(), reload: () => { if (!isDirty && !pendingCount() && !S.isNew) reload().catch(() => {}); else if (one) SkipperCheckout.refresh().then(SkipperCheckout.show).catch(() => {}); }, discard: () => { if (one) reload().catch(() => {}); } });
  }

  // ------------------------------------------------------------------ /hmi/edit
  function visuals() {
    css('body > header, #kinds, #doc-sel, #b-new { display:none !important; }');
    const open0 = openDoc, state0 = updateState;
    let known = null;
    window.updateState = function () {
      state0();
      dirtyIs(!!dirty());
      const now = `${version}/${released}`;
      if (known !== null && known !== now && version) tell('saved', { kind, name });
      known = now;
    };
    window.openDoc = async function () {   // the first visual that the editor opens is ours
      window.openDoc = open0;
      kind = ['display', 'symbol', 'faceplate'].includes(want) ? want : 'display';
      if (!isNew) {   // what the editor itself fills in is not a change
        await open0(q.get('d') || ''); savedJson = JSON.stringify(doc); updateState(); return;
      }
      const toast0 = toast;   // no hint that there are no displays yet: this is one
      window.toast = () => {}; setTimeout(() => { window.toast = toast0; }, 0);
      name = q.get('d'); doc = emptyDoc(kind); version = null; released = null; savedJson = null;
      if (kind === 'display') doc.title = name;
      if (q.get('applies')) { if (kind === 'faceplate') doc.appliesTo = [q.get('applies')]; else doc.template = q.get('applies'); }
      activeLayer = doc.layers?.[1]?.id || doc.layers?.[0]?.id || null;
      showKind(); fit(); fillDocSel(); updateState();
    };
    listen({
      save: () => openSave(),
      reload: async () => { try { await refreshList(); await loadLib(); if (kind === 'faceplate') return; renderTools(); draw(); } catch { /* the next save tells */ } },
    });
  }
})();
