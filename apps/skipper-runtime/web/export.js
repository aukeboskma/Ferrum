// Export to Excel: `SkipperExport.get(url, button)` downloads a file, `SkipperExport.trend()`
// and `SkipperExport.period()` ask first what to put in it.
(function () {
  'use strict';
  const zone = () => Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
  const el = (tag, props, ...kids) => { const n = Object.assign(document.createElement(tag), props); n.append(...kids); return n; };

  /** @param params URLSearchParams or object; @param button shows that it is busy, and an error. */
  async function get(name, params, button) {
    const p = new URLSearchParams(params), old = button.textContent;
    p.set('lang', I18n.lang); p.set('tz', zone());
    button.disabled = true; button.textContent = T('export.making'); button.title = '';
    try {
      const r = await fetch(`/api/export/${name}.xlsx?${p}`);
      if (!r.ok) throw new Error((await r.text()) || r.status);
      const file = /filename="([^"]+)"/.exec(r.headers.get('content-disposition') || '')?.[1] || name + '.xlsx';
      const a = el('a', { href: URL.createObjectURL(await r.blob()), download: file });
      document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(a.href), 60e3);
      return true;
    } catch (e) {
      const note = el('span', { textContent: ' ' + T('export.failed', { msg: e.message }) });
      note.setAttribute('role', 'alert'); note.style.color = 'var(--bad, #b42318)';
      button.after(note); setTimeout(() => note.remove(), 10e3);
      return false;
    } finally { button.disabled = false; button.textContent = old; }
  }

  function dialog(fields, go) {
    const ok = el('button', { type: 'submit', className: 'btn on', textContent: T('export.download') });
    const cancel = el('button', { type: 'button', className: 'btn sec', textContent: T('common.cancel') });
    const foot = el('div', {}, cancel, ok); foot.style.cssText = 'display:flex;gap:8px;justify-content:flex-end;margin-top:16px';
    const form = el('form', { method: 'dialog' }, el('h3', { textContent: T('export.title') }), ...fields, foot);
    const d = el('dialog', { id: 'export-dlg' }, form); d.style.minWidth = '320px';
    cancel.onclick = () => d.close();
    form.onsubmit = async ev => { ev.preventDefault(); if (await go(ok)) d.close(); };
    d.onclose = () => d.remove();
    document.body.append(d); d.showModal();
  }
  function field(label, input) {
    const l = el('label', {}, el('span', { textContent: label }), input);
    l.style.cssText = 'display:block;margin:10px 0'; l.firstChild.style.cssText = 'display:block;font-size:12px;opacity:.7;margin-bottom:3px'; input.style.width = '100%';
    return l;
  }
  const options = (list, chosen) => { const s = el('select', {}); for (const [v, t] of list) s.add(new Option(t, v, false, v === chosen)); return s; };

  /** Tags of a trend, from and to in ms. */
  function trend(tags, from, to) {
    const steps = [1, 10, 60, 300, 900, 3600, 86400], span = (to - from) / 1000;
    const text = s => s < 60 ? T('export.sec', { n: s }) : s < 3600 ? T('export.min', { n: s / 60 }) : T('export.hour', { n: s / 3600 });
    const how = options([['changes', T('export.trend_changes')], ['last', T('export.trend_last')], ['average', T('export.trend_avg')]], 'changes');
    // About a thousand rows to begin with.
    const every = options(steps.map(s => [String(s), text(s)]), String(steps.find(s => span / s <= 1500) || 86400));
    const step = field(T('export.every'), every); step.style.display = 'none';
    how.onchange = () => { step.style.display = how.value === 'changes' ? 'none' : 'block'; };
    dialog([field(T('export.trend_how'), how), step], b =>
      get('trend', { tags: [...new Set(tags)].join(), from: new Date(from).toISOString(), to: new Date(to).toISOString(), how: how.value, every: every.value }, b));
  }

  /** Ask for a period; the last day to begin with. */
  function period(name) {
    const local = t => new Date(t - new Date(t).getTimezoneOffset() * 60e3).toISOString().slice(0, 16), now = Date.now();
    const from = el('input', { type: 'datetime-local', required: true, value: local(now - 86400e3) }), to = el('input', { type: 'datetime-local', required: true, value: local(now + 60e3) });
    dialog([field(T('export.from'), from), field(T('export.to'), to)], b => get(name, { from: new Date(from.value).toISOString(), to: new Date(to.value).toISOString() }, b));
  }

  window.SkipperExport = { get, trend, period };
})();
