// Dialog for the priority classes on the alarm page: SkipperAlarmClasses.edit(). For
// engineers. Saved with PUT /api/alarms/classes; open screens follow within seconds.
window.SkipperAlarmClasses = (() => {
  'use strict';
  const A = window.SkipperAlarms, mk = A.mk, MAX = 8;
  function edit() {
    let rows = A.classes.map(c => ({ ...c }));
    const body = mk('tbody'), err = mk('div', { class: 'fa-err', role: 'alert' });
    const dlg = mk('dialog', { class: 'fa-dlg', style: 'width:520px' });
    const input = (r, k, attrs) => { const n = mk('input', { value: r[k], ...attrs, onchange: () => { r[k] = attrs.type === 'number' ? Math.round(+n.value) : n.value; draw(); } }); return mk('td', {}, n); };
    function draw() {
      rows.at(-1).to = 999;
      body.replaceChildren(...rows.map((r, i) => mk('tr', {},
        mk('td', { style: 'white-space:nowrap;padding-right:6px' }, `${i ? rows[i - 1].to + 1 : 1} –`),
        input(r, 'to', { type: 'number', min: 1, max: 999, disabled: i === rows.length - 1, style: 'width:80px' }),
        input(r, 'color', { type: 'color', style: 'width:52px;height:32px;padding:2px' }),
        input(r, 'name', { maxlength: 40, placeholder: T('alarm.classes.name') }),
        mk('td', {}, rows.length > 1 ? mk('button', { type: 'button', class: 'fa-btn', title: T('alarm.classes.remove'), onclick: () => { rows.splice(i, 1); draw(); } }, '✕') : null))));
      add.disabled = rows.length >= MAX;
    }
    const add = mk('button', { type: 'button', class: 'fa-btn', onclick: () => {
      // Split the widest class in two.
      const width = i => rows[i].to - (i ? rows[i - 1].to : 0);
      const i = rows.reduce((m, r, k) => width(k) > width(m) ? k : m, 0);
      rows.splice(i, 0, { ...rows[i], to: rows[i].to - Math.floor(width(i) / 2), name: '' }); draw();
    } }, T('alarm.classes.add'));
    const save = async () => {
      err.textContent = '';
      if (rows.some((r, i) => !(r.to > (i ? rows[i - 1].to : 0)))) { err.textContent = T('alarm.classes.order'); return; }
      const r = await fetch('/api/alarms/classes', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(rows) }).catch(e => ({ ok: false, text: async () => e.message }));
      if (r.ok) dlg.close(); else err.textContent = await r.text();
    };
    dlg.append(mk('b', {}, T('alarm.classes.title')), mk('div', { class: 'fa-muted', style: 'margin:6px 0' }, T('alarm.classes.help')),
      mk('table', { style: 'width:100%' }, body), add, err,
      mk('div', { class: 'fa-foot' }, mk('button', { type: 'button', class: 'fa-btn', onclick: () => dlg.close() }, T('common.cancel')), mk('button', { type: 'button', class: 'fa-btn pri', onclick: save }, T('common.save'))));
    dlg.addEventListener('close', () => dlg.remove());
    draw(); document.body.append(dlg); dlg.showModal();
  }
  return { edit };
})();
