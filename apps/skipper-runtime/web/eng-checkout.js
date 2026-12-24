// Checking out in the editor of eng.html: an object that you have not checked out is
// read-only. The server refuses the save too (src/checkout.rs). Uses the globals of eng.html
// (S, KINDS, api, post, saved, load, apply, renderEditor, stage, toast) and is loaded before
// ide-frame.js, which fills in `hooks` for a tab of the development environment.
'use strict';
window.SkipperCheckout = (() => {
  const url = '/api/eng/checkout';
  let me = '', all = new Map(), touched = false;
  // embedded: dirty() the form had unsaved changes when last checked, unsaved() checks now; save() true when that worked; done() after a change.
  const hooks = {};
  const key = (kind, name) => `${KINDS[kind] || kind}/${name}`;
  const take = r => { me = r.user; all = new Map(r.checkouts.map(c => [key(c.kind, c.name), c])); };
  const refresh = async () => take(await api('/api/eng/checkouts'));
  const change = async (op, kind, name) => take(await post(url, { op, objects: [{ kind: KINDS[kind], name }], ...(op === 'undo' ? { comment: T('checkout.undone') } : {}) }));

  const existing = () => S.tab !== 'deploy' && !!S.draft && !S.isNew && !!saved(S.tab, S.draft.name);
  const holder = () => all.get(key(S.tab, S.draft.name));
  const mine = () => holder()?.user === me;
  // Changes that were being made when somebody took the object over stay visible.
  const lost = () => existing() && !mine() && !!hooks.dirty?.();
  const locked = () => existing() && !mine() && !lost();

  async function run(op) {
    const kind = S.tab, name = S.draft.name, h = holder();
    const unsaved = hooks.unsaved ? hooks.unsaved() : touched || S.pending[kind].has(name) || S.deleted[kind].has(name);
    try {
      if (op === 'in' && unsaved) {
        if (!hooks.save) { toast(T('checkout.save_first', { name })); return; }
        if (!await hooks.save()) return;
      }
      if (op === 'undo' && !confirm([T('checkout.undo_confirm', { name }), ...(unsaved ? [T('checkout.undo_unsaved')] : []), ...(h?.changed ? [T('checkout.undo_saved')] : [])].join('\n\n'))) return;
      if (op === 'override' && !confirm(T('checkout.override_confirm', { name, user: h.user }))) return;
      await change(op, kind, name);
      if (op === 'undo') { S.pending[kind].delete(name); S.deleted[kind].delete(name); }
      touched = false;
      await (hooks.done || load)();
      if (!hooks.done) afterChange();
    } catch (e) {
      const err = $('#ed-err');
      await refresh().catch(() => {});
      if (err) err.textContent = e.message;
      if (!hooks.dirty?.()) { renderEditor(); if ($('#ed-err')) $('#ed-err').textContent = e.message; }
    }
  }

  // Who has the object, and what you can do.
  function bar() {
    const head = document.querySelector('#editor .ed-head'); if (!head) return;
    head.querySelectorAll('.co').forEach(n => n.remove());
    if (!existing()) return;
    const h = holder(), raw = $('#raw'), space = raw.previousElementSibling;
    const pill = document.createElement('span'); pill.className = 'co pill ' + (!h ? '' : mine() ? 'new' : 'chg');
    pill.textContent = !h ? T('checkout.read_only') : T(mine() ? 'checkout.by_me' : 'checkout.by', { user: h.user, since: I18n.dateTime(h.since) });
    space.before(pill);
    if (lost()) {
      const p = document.createElement('span'); p.className = 'co err'; p.textContent = T(h ? 'checkout.lost' : 'checkout.lost_free', { user: h?.user });
      space.before(p); return;
    }
    const ops = !h ? ['out'] : mine() ? ['in', 'undo'] : ['override'];
    for (const op of ops) {
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'co btn small' + (op === 'out' || op === 'in' ? '' : ' sec');
      b.textContent = T('checkout.' + op); b.title = T('checkout.' + op + '_tip');
      b.onclick = async () => { b.disabled = true; await run(op); b.disabled = false; };
      raw.before(b);
    }
  }

  // Look, but do not touch. The visuals of a template are objects of their own, and the
  // alarms open in a window.
  const FREE = '.ide-visuals *, [data-alarms], [data-ova]';
  function lock() {
    const is = locked(); $('#editor').classList.toggle('locked', is);
    if (!is) return;
    document.querySelectorAll('#ed-body :is(input, select, button, textarea)').forEach(n => {
      if (n.matches(FREE)) return;
      if (n.tagName === 'TEXTAREA') n.readOnly = true; else n.disabled = true;
    });
  }
  document.head.append(Object.assign(document.createElement('style'), { textContent: '#editor.locked :is(#apply, #del, #apply + input) { display:none; }' }));
  new MutationObserver(lock).observe($('#editor'), { childList: true, subtree: true });
  document.addEventListener('click', ev => {
    if (!ev.target.closest('#ed-body [data-alarms], #ed-body [data-ova]')) return;
    const is = locked();
    $('#alarm-ok').hidden = $('#alarm-add').hidden = is;
    if (is) { $('#alarm-reset').hidden = true; document.querySelectorAll('#alarm-rows :is(input, select, button)').forEach(n => { n.disabled = true; }); }
  });
  $('#editor').addEventListener('input', ev => { if (ev.target.closest('#ed-body')) touched = true; });

  const render0 = renderEditor, load0 = load, apply0 = apply, stage0 = stage, select0 = select;
  const show = () => { bar(); lock(); };
  window.renderEditor = function () { render0(); show(); };
  window.apply = function (kind) { if (locked()) return; touched = false; apply0(kind); };
  window.select = function (name) { touched = false; select0(name); };
  window.load = async function () { await refresh(); touched = false; await load0(); };
  // An import checks nothing out: it only needs that nobody else has the objects.
  window.stage = function (j) { const n = stage0(j); if (n) S.imported = true; return n; };

  // Somebody else checked out or in while this page was open.
  if (!new URLSearchParams(location.search).has('embed')) addEventListener('focus', () => {
    if (!me || !existing() || touched) return;
    const before = JSON.stringify(holder());
    refresh().then(() => { if (existing() && JSON.stringify(holder()) !== before) renderEditor(); }).catch(() => {});
  });

  return { hooks, refresh, show, locked, out: (kind, name) => change('out', kind, name) };
})();
