// Display editor: save into a package (docs/packages.md), next to "release right away".
// Loaded after the editor script; uses its globals (kind, name, api, h, toast).
'use strict';
(() => {
  const pick = h('select', { id: 'save-package', style: 'width:100%' });
  const line = h('div', {}, h('label', { 'data-i18n': 'packages.save_in' }, 'Package'), pick, h('div', { class: 'help', id: 'save-package-help' }));
  const release = $('#save-release'), form = $('#f-save');
  release.closest('label').after(line);
  let inside = null;   // the package that has this visual already

  const update = () => {
    release.disabled = !!pick.value; if (pick.value) release.checked = false;
    $('#save-package-help').textContent = inside ? T('packages.already_in') : pick.value ? T('packages.save_help') : '';
  };
  pick.onchange = update;
  // The dialog opens from several places: fill the list whenever it does.
  new MutationObserver(async () => {
    if (!$('#d-save').open) return;
    inside = null; line.hidden = true; pick.replaceChildren(new Option('', '')); update();
    try {
      const d = await api('/api/packages'); if (!d.can.edit) return;
      const active = d.packages.filter(p => ['open', 'in_review', 'approved'].includes(p.status));
      const all = await Promise.all(active.map(p => api('/api/packages/' + p.id)));
      inside = all.find(p => p.items.some(i => i.kind === kind && i.name === name))?.package || null;
      pick.replaceChildren(...(inside ? [new Option(inside.title, inside.id)] : [new Option(T('packages.none'), ''), ...active.filter(p => p.status === 'open').map(p => new Option(p.title, p.id)), new Option(T('packages.new') + '…', 'new')]));
      const last = sessionStorage.getItem('skipper.package.last');
      if (!inside && active.some(p => String(p.id) === last && p.status === 'open')) pick.value = last;
      line.hidden = false; update();
    } catch { /* no right, or no packages: save as always */ }
  }).observe($('#d-save'), { attributes: true, attributeFilter: ['open'] });

  const save = form.onsubmit;
  form.onsubmit = async ev => {
    const to = pick.value, what = { kind, name };
    let title = null;
    if (ev.submitter?.value === 'ok' && to === 'new') {
      title = prompt(T('packages.col.title'), ''); if (!title?.trim()) { ev.preventDefault(); return; }
    }
    await save(ev);
    if (ev.submitter?.value !== 'ok' || !to || inside || $('#d-save').open) return;
    const post = (path, body) => api(path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    try {
      const id = title ? (await post('/api/packages', { title })).id : to;
      await post(`/api/packages/${id}/items`, what);
      sessionStorage.setItem('skipper.package.last', id);
      toast(T('packages.added'));
    } catch (e) { toast(e.message, true); }
  };
})();
