// Development environment: deploy or undeploy what is selected. The server says what goes
// along; nothing happens before the engineer has seen that list and agreed.
'use strict';
window.IdeDeploy = ({ api, ask, el, toast, model, deployed, kids }) => {
  const MAX = 200;
  const LISTS = { instances: 'instances', gone: 'instances', templates: 'templates', devices: 'devices' };
  const url = '/api/eng/deploy/objects';

  // What can be done with a selection: the refs for each operation.
  function can(picked) {
    const known = picked.length > 0 && picked.every(r => LISTS[r.kind]);
    const runs = r => r.kind === 'gone' || r.kind === 'instances' && !!deployed().instances[r.name] || r.kind === 'devices' && deployed().devices.some(d => d.name === r.name);
    return { deploy: known ? picked.filter(r => r.kind !== 'gone') : [], undeploy: known ? picked.filter(runs) : [] };
  }

  function countBelow(names) {
    const seen = new Set(names), todo = [...names];
    while (todo.length) for (const k of kids().get(todo.pop()) || []) if (!seen.has(k.name)) { seen.add(k.name); todo.push(k.name); }
    return seen.size - names.length;
  }

  function table(plan, chosen) {
    const s = plan.plan.steps.map(x => ({ ...x, name: x.instance || x.template }));
    const listed = new Set(s.map(x => x.name));
    const { taken, removed } = plan;
    for (const name of taken.devices) s.push({ op: 'device', name, from: deployed().devices.some(d => d.name === name) });
    for (const name of removed.devices) s.push({ op: 'remove', name });
    // A new version of a template without other tags, for instance only another script.
    for (const name of taken.templates) if (!listed.has(name)) s.push({ op: 'template', name, to: model().templates.find(t => t.name === name)?.version });
    s.sort((a, b) => chosen.has(b.name) - chosen.has(a.name));
    const rows = s.slice(0, MAX).map(x => {
      const what = x.op === 'device' ? (x.from ? 'change' : 'add') : x.op === 'template' ? (x.from ? 'change' : 'add') : x.op;
      const version = x.from && x.to ? `${x.from} → ${x.to}` : x.to || x.version || '';
      const why = [...(x.details || []).slice(0, 4), ...(x.op === 'template' && x.from ? [T('ide.dep.template')] : []), ...(x.op === 'device' && x.from ? [T('ide.dep.device')] : [])];
      if (x.details?.length > 4) why.push('…');
      return el('tr', {}, el('td', { textContent: T('ide.dep.op.' + what) }),
        el('td', {}, el('b', { textContent: x.name }), ...(chosen.has(x.name) ? [] : [el('span', { className: 'meta', textContent: ' · ' + T('ide.dep.along') })])),
        el('td', { textContent: version }), el('td', { className: 'meta', textContent: why.join('; ') }));
    });
    if (s.length > MAX) rows.push(el('tr', {}, el('td', { colSpan: 4, className: 'meta', textContent: T('ide.dep.more', { count: s.length - MAX }) })));
    return { count: s.length, node: el('table', {}, el('tbody', {}, ...rows)) };
  }

  // True when something was deployed or undeployed.
  async function run(op, refs) {
    if (!refs.length) return false;
    const names = [...new Set(refs.map(r => r.name))], chosen = new Set(names);
    const sel = { op, instances: [], templates: [], devices: [], below: true };
    for (const r of refs) sel[LISTS[r.kind]].push(r.name);
    const list = el('div', { className: 'scroll' }), where = el('p', { className: 'meta' });
    const below = op === 'deploy' ? countBelow(sel.instances) : 0;
    const box = el('input', { type: 'checkbox', checked: true });
    let plan = null, nr = 0;
    async function look() {
      const mine = ++nr; plan = null; sel.below = box.checked;
      list.replaceChildren(T('common.loading')); where.textContent = '';
      try {
        const p = await api(url, sel); if (mine !== nr) return;
        const t = table(p, chosen);
        plan = t.count ? p : null;
        list.replaceChildren(t.count ? t.node : T('ide.dep.nothing'));
        if (t.count && p.nodes.length > 1) where.textContent = T('ide.dep.nodes', { list: p.nodes.join(', ') });
      } catch (e) { if (mine === nr) list.replaceChildren(el('p', { className: 'err', textContent: e.message })); }
    }
    box.onchange = look;
    const body = el('div', {}, ...(below ? [el('label', { className: 'check' }, box, ' ' + T('ide.dep.below', { count: below }))] : []), list, where);
    look();
    let changed = false;
    const v = await ask({
      title: names.length === 1 ? T(`ide.dep.${op}_one`, { name: names[0] }) : T(`ide.dep.${op}_title`, { count: names.length }),
      text: T(`ide.dep.${op}_text`), body, fields: [['comment', T('ide.dep.comment'), '']], ok: T(`ide.${op}`), danger: op === 'undeploy',
      check: async x => {
        if (!plan) return T('ide.dep.not_yet');
        const agreed = plan;
        try { await api(url, { ...sel, comment: x.comment, agreed }); changed = true; }
        catch (e) { await look(); throw e; }
      },
    });
    if (!v || !changed) return false;
    toast(T(`ide.dep.${op}_done`));
    return true;
  }
  return { can, run };
};
