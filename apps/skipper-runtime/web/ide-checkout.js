// Development environment: check out, check in, undo and take over from the menu of the
// trees, and the marks there. The editor has the same buttons (eng-checkout.js).
'use strict';
window.IdeCheckout = ({ api, ask, el, isDirty, changed }) => {
  const KIND = { templates: 'template', instances: 'instance', devices: 'device' };
  const key = r => `${KIND[r.kind]}/${r.name}`;
  let me = '', all = new Map(), seen = '';
  function take(r) { me = r.user; seen = JSON.stringify(r.checkouts); all = new Map(r.checkouts.map(c => [`${c.kind}/${c.name}`, c])); }
  const load = async () => take(await api('/api/eng/checkouts'));
  const holder = r => KIND[r.kind] && all.get(key(r));
  const mine = r => holder(r)?.user === me;
  const change = async (op, refs) => take(await api('/api/eng/checkout', { op, objects: refs.map(r => ({ kind: KIND[r.kind], name: r.name })), ...(op === 'undo' ? { comment: T('checkout.undone') } : {}) }));

  // For which of the selected objects each operation makes sense.
  const fits = { out: r => !holder(r), in: mine, undo: mine, override: r => !!holder(r) && !mine(r) };
  const list = refs => refs.slice(0, 15).map(r => fits.override(r) ? `${r.name} (${holder(r).user})` : r.name).join(', ') + (refs.length > 15 ? ' …' : '');
  async function run(op, refs) {
    if (op === 'in') { const r = refs.find(isDirty); if (r) throw new Error(T('checkout.save_first', { name: r.name })); }
    if (op === 'undo' || op === 'override') {
      const text = [list(refs), T(`checkout.${op}_text`), ...(op === 'undo' && refs.some(isDirty) ? [T('checkout.undo_unsaved')] : []), ...(op === 'undo' && refs.some(r => holder(r).changed) ? [T('checkout.undo_saved')] : [])];
      if (!await ask({ title: T('checkout.' + op), text: text.join('\n\n'), ok: T('checkout.' + op), danger: true, check: () => change(op, refs) })) return;
    } else await change(op, refs);
    await changed(op === 'undo' ? refs : []);
  }
  // Greyed when it does not fit, so that the menu always looks the same.
  function items(picked) {
    if (!picked.length || !picked.every(r => KIND[r.kind])) return [];
    return ['-', ...['out', 'in', 'undo', 'override'].map(op => { const refs = picked.filter(fits[op]); return { label: T('checkout.' + op), off: !refs.length, run: () => run(op, refs) }; }), '-'];
  }
  function mark(ref) {
    const h = ref && holder(ref); if (!h) return null;
    return el('span', { className: 'co' + (mine(ref) ? ' me' : ''), textContent: mine(ref) ? '✎' : '🔒 ' + h.user, title: T(mine(ref) ? 'checkout.by_me' : 'checkout.by', { user: h.user, since: I18n.dateTime(h.since) }) });
  }
  // Closing the tab of an object gives it back. True when it did.
  async function closed(ref) {
    if (!mine(ref)) return false;
    await change('in', [ref]); return true;
  }
  // What others check out or in shows without refreshing.
  setInterval(async () => {
    if (document.hidden || !me) return;
    try { const before = seen; await load(); if (seen !== before) await changed([]); } catch { /* the next time */ }
  }, 10000);
  return { load, items, mark, closed };
};
