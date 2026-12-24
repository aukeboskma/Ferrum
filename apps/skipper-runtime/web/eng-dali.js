// Engineering screen: ask a lighting router for its groups and scenes, and make an object of
// each group you choose. They become unsaved changes, like everything else on the screen. The
// form itself is in device-dali.js. Uses the globals of eng.html.
(() => {
  'use strict';
  const t = (key, args) => I18n.t('devices.dali.' + key, args);
  const TEMPLATE = 'LightGroup';
  // Lamps answer one by one, so failures are asked for less often than levels.
  const SCAN = { light: 5000, light_slow: 60000 };

  function template() {
    const attr = (name, data_type, io, more) => ({ name, data_type, description: t('attr.' + name.toLowerCase()), io: 'dali:G{group}.' + io, access: 'read', historize: false, scan_group: 'light', alarms: [], ...more });
    const write = { access: 'read_write', operate: { function: 'light.operate', confirm: 'none' } };
    const slow = { scan_group: 'light_slow' };
    return {
      name: TEMPLATE, description: t('attr.template'), level: 'control_module', parent: null, parameters: ['group', 'block'], scripts: [],
      attributes: [
        attr('On', 'BOOL', 'on', { ...write, historize: true, role: 'digital' }),
        attr('Level', 'REAL', 'level', { ...write, unit: '%', historize: true, role: 'analog', log_deadband: 1 }),
        attr('Scene', 'INT', 'B{block}.scene', { ...write, historize: true, role: 'state' }),
        attr('Fault', 'BOOL', 'fault', { ...slow, historize: true, role: 'digital', alarms: [{ name: 'FAULT', condition: { op: 'equals', value: true }, priority: 900, deadband: 0, message: t('attr.alarm') }] }),
        attr('Faults', 'INT', 'faults', slow),
        attr('FaultList', { STRING: 200 }, 'faultlist', slow),
        attr('Power', 'REAL', 'power', { unit: 'W', historize: true, role: 'analog', log_deadband: 5 }),
      ],
    };
  }

  // The object looks at one block: the one with the most named scenes.
  function block(scenes) {
    const n = {}; for (const s of scenes) n[s.block] = (n[s.block] || 0) + 1;
    return +(Object.keys(n).sort((a, b) => n[b] - n[a] || a - b)[0] ?? 1);
  }

  const dlg = document.createElement('dialog');
  dlg.style.cssText = 'width:min(1000px,96vw)';
  document.body.append(dlg);

  function open() {
    readForm('devices');
    const { address, fade_ms, timeout_ms } = S.draft, router = S.draft.name || address;
    // Groups that already have an object.
    const there = new Map(list('instances').filter(i => i.template === TEMPLATE && i.device === S.draft.name).map(i => [+i.parameters?.group, i.name]));
    const parents = list('instances').filter(i => LEVELS.indexOf(find('templates', i.template)?.level) < LEVELS.indexOf('control_module'));
    const picked = new Map();
    let groups = [];
    dlg.innerHTML = `<h3 style="margin:0 0 4px">${esc(t('title', { router }))}</h3>
      <p class="muted" style="margin:0 0 8px">${esc(t('help', { template: TEMPLATE }))}</p>
      <div style="display:flex;gap:12px;align-items:end;flex-wrap:wrap;margin-bottom:8px">
        <label>${esc(t('search'))}<br><input id="da-search" type="search"></label>
        <label>${esc(t('parent'))}<br><select id="da-parent"><option value="">${esc(t('top'))}</option>${parents.map(p => `<option>${esc(p.name)}</option>`).join('')}</select></label>
        <span class="muted" id="da-state"></span></div>
      <div class="wide" id="da-groups" style="height:50vh;overflow:auto"></div>
      <div class="err" id="da-err" style="min-height:1.4em;margin-top:6px;white-space:pre-wrap"></div>
      <div style="display:flex;gap:8px;justify-content:flex-end"><button type="button" class="btn sec" id="da-close">${esc(T('common.close'))}</button><button type="button" class="btn" id="da-add" disabled></button></div>`;
    const q = x => dlg.querySelector(x), err = q('#da-err');

    const count = () => { q('#da-add').textContent = t('add', { count: picked.size }); q('#da-add').disabled = !picked.size; };
    const draw = () => {
      const search = q('#da-search').value.trim().toLowerCase();
      const rows = groups.filter(g => `${g.group} ${g.name}`.toLowerCase().includes(search));
      q('#da-groups').innerHTML = `<table><thead><tr><th style="width:1%"><input type="checkbox" style="width:auto" id="da-all" title="${esc(t('all'))}"></th><th>${esc(t('group'))}</th><th>${esc(t('name'))}</th><th>${esc(t('scenes'))}</th><th>${esc(t('object'))}</th></tr></thead><tbody>${rows.map(g => { const has = there.get(g.group);
        return `<tr data-g="${g.group}"><td>${has ? '' : `<input type="checkbox" style="width:auto" ${picked.has(g.group) ? 'checked' : ''}>`}</td><td>${g.group}</td><td>${esc(g.name)}</td><td style="white-space:normal">${esc(g.scenes.map(s => `${s.block}.${s.scene} ${s.name}`).join(', '))}</td><td>${has ? `<span class="muted">${esc(t('exists', { name: has }))}</span>` : `<input data-name value="${esc(picked.get(g.group) ?? 'Light_G' + g.group)}" style="min-width:160px">`}</td></tr>`; }).join('')}</tbody></table>`;
      q('#da-groups').querySelectorAll('tr[data-g]').forEach(tr => {
        const g = +tr.dataset.g, box = tr.querySelector('[type=checkbox]'), name = tr.querySelector('[data-name]');
        if (!box) return;
        box.onchange = () => { if (box.checked) picked.set(g, name.value.trim()); else picked.delete(g); count(); };
        name.oninput = () => { if (picked.has(g)) picked.set(g, name.value.trim()); };
      });
      q('#da-all').onchange = e => { q('#da-groups').querySelectorAll('tbody [type=checkbox]').forEach(b => { b.checked = e.target.checked; b.onchange(); }); };
      count();
    };

    const ask = async () => {
      q('#da-state').textContent = t('asking');
      const r = await fetch('/api/eng/dali/browse', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ address, fade_ms, timeout_ms }) });
      const text = await r.text();
      let body; try { body = JSON.parse(text); } catch { body = {}; }
      if (!q('#da-state')) return;
      q('#da-state').textContent = '';
      if (r.ok) {
        groups = body.groups;
        q('#da-state').textContent = groups.length ? t('found', { count: groups.length }) : t('nothing');
        return draw();
      }
      // The server explains in English; the two common reasons have a translation.
      const said = body.errors?.join('\n') || text || String(r.status);
      err.textContent = body.code === 'simulation' ? t('error.simulation') : body.code === 'router' ? `${t('error.router')}\n${said}` : said;
    };

    q('#da-search').oninput = draw;
    q('#da-close').onclick = () => dlg.close();
    q('#da-add').onclick = () => {
      const names = [...picked.values()], wrong = names.find(n => !/^[A-Za-z][A-Za-z0-9_-]*$/.test(n));
      const taken = names.find((n, i) => names.indexOf(n) !== i || find('instances', n));
      if (wrong !== undefined) { err.textContent = T('eng.err.name'); return; }
      if (taken) { err.textContent = T('eng.err.exists', { name: taken }); return; }
      S.draft.scan_groups = { ...SCAN, ...S.draft.scan_groups };
      renderEditor(); apply('devices');
      const problem = $('#ed-err')?.textContent;
      if (problem) { err.textContent = problem; return; }
      if (!find('templates', TEMPLATE)) { S.deleted.templates.delete(TEMPLATE); S.pending.templates.set(TEMPLATE, template()); }
      for (const [group, name] of picked) {
        const g = groups.find(x => x.group === group), b = block(g.scenes);
        const scenes = g.scenes.filter(s => s.block === b).map(s => `${s.scene} = ${s.name}`).join(', ');
        S.deleted.instances.delete(name);
        S.pending.instances.set(name, {
          name, template: TEMPLATE, description: g.name, parent: q('#da-parent').value || null, device: S.draft.name,
          parameters: { group: String(group), block: String(b) }, overrides: scenes ? { Scene: { description: scenes } } : {},
        });
      }
      afterChange(); renderList(); dlg.close();
    };
    draw(); dlg.showModal();
    ask().catch(e => { err.textContent = e.message; });
  }

  document.addEventListener('click', ev => { if (ev.target.closest?.('#da-pick')) open(); });
})();
