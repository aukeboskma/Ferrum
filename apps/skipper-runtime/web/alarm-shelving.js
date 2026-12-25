// Dialog for the switch "operators can shelve alarms" on the alarm page:
// SkipperAlarmShelving.edit(). For engineers. Saved with PUT /api/alarms/shelving; open
// screens follow within seconds.
window.SkipperAlarmShelving = (() => {
  'use strict';
  const A = window.SkipperAlarms, mk = A.mk;
  function edit() {
    const err = mk('div', { class: 'fa-err', role: 'alert' }), back = mk('div', { style: 'font-weight:600;margin-top:8px' });
    const on = mk('input', { type: 'checkbox', checked: A.shelving, style: 'width:auto;margin:0', onchange: () => draw() });
    // Switching it off puts these back in the list: say so before it happens.
    const draw = () => { const n = A.shelved().length; back.hidden = on.checked || !n; back.textContent = T('alarm.shelving.back', { count: n }); };
    const dlg = mk('dialog', { class: 'fa-dlg' });
    const save = async () => {
      err.textContent = '';
      const r = await fetch('/api/alarms/shelving', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ on: on.checked }) }).catch(e => ({ ok: false, text: async () => e.message }));
      if (r.ok) dlg.close(); else err.textContent = await r.text();
    };
    dlg.append(mk('b', {}, T('alarm.shelving.title')),
      mk('label', { style: 'display:flex;gap:8px;align-items:center;font-size:14px;color:inherit' }, on, T('alarm.shelving.on')),
      mk('div', { class: 'fa-muted', style: 'margin:6px 0' }, T('alarm.shelving.help')), back, err,
      mk('div', { class: 'fa-foot' }, mk('button', { type: 'button', class: 'fa-btn', onclick: () => dlg.close() }, T('common.cancel')), mk('button', { type: 'button', class: 'fa-btn pri', onclick: save }, T('common.save'))));
    const stop = A.onChange(draw);
    dlg.addEventListener('close', () => { stop(); dlg.remove(); });
    draw(); document.body.append(dlg); dlg.showModal();
  }
  return { edit };
})();
