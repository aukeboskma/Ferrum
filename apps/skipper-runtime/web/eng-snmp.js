// Engineering screen: look into a switch or a UPS over SNMP. What the device is and which
// of its ports must be up, and picking tags for the I/O list from everything it offers. The
// form itself is in device-snmp.js. Uses the globals of eng.html (S, T, esc, readForm, saved).
(() => {
  'use strict';
  const t = (key, args) => I18n.t('devices.snmp.' + key, args);
  const net = key => T('system.net.' + key);
  const FIELDS = ['address', 'version', 'community', 'user', 'login', 'password', 'privacy', 'privacy_password', 'role', 'ports', 'health_s', 'timeout_ms'];
  const TYPES = ['BOOL', 'INT', 'DINT', 'REAL', 'STRING[80]', 'STRING[254]'];
  // What there is to look through: the standard tables, and what only this make has.
  const ROOTS = [['1.3.6.1.2.1.1', 'root_device'], ['1.3.6.1.2.1.2.2', 'root_ports'], ['1.3.6.1.2.1.31.1.1', 'root_ports_more'], ['1.3.6.1.2.1.33', 'root_ups'], ['1.3.6.1.2.1.99', 'root_sensors'], ['1.3.6.1.4.1', 'root_make']];

  async function ask(path, data) {
    const r = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
    const text = await r.text();
    let body; try { body = JSON.parse(text); } catch { body = {}; }
    if (r.ok) return body;
    // The server explains in English; for what an engineer meets most there is a translation.
    const said = body.errors?.join('\n') || text || String(r.status), key = 'system.net.why.' + body.code;
    throw new Error(body.code && I18n.has(key) ? `${T(key)}\n${said}` : said);
  }

  const dlg = document.createElement('dialog');
  dlg.style.cssText = 'width:min(1250px,96vw)';
  document.body.append(dlg);
  const q = x => dlg.querySelector(x);

  function start() {
    readForm('devices');
    const d = S.draft;
    return { settings: Object.fromEntries(FIELDS.filter(k => d[k] !== undefined).map(k => [k, d[k]])), title: d.name || d.address };
  }
  const table = (heads, rows) => `<table><thead><tr>${heads.map(h => `<th>${esc(h)}</th>`).join('')}</tr></thead><tbody>${rows.join('')}</tbody></table>`;
  const unknown = v => v == null || v === '' ? '–' : v;
  const mbit = v => v == null ? '–' : I18n.num(v, 0, 1);

  // --- what the device is, and its ports --------------------------------------------------
  async function read() {
    const { settings, title } = start();
    dlg.innerHTML = `<h3 style="margin:0 0 8px">${esc(title)}</h3><div id="sn-body" class="muted">${esc(t('reading'))}</div>
      <div class="err" id="sn-err" style="min-height:1.4em;margin-top:6px;white-space:pre-wrap"></div>
      <div style="display:flex;gap:8px;justify-content:flex-end"><button type="button" class="btn sec" id="sn-close">${esc(T('common.close'))}</button><button type="button" class="btn" id="sn-use" hidden>${esc(t('use_ports'))}</button></div>`;
    const body = q('#sn-body');
    q('#sn-close').onclick = () => dlg.close();
    dlg.showModal();
    let r;
    try { r = await ask('/api/eng/snmp/read', { settings }); } catch (e) {
      if (body.isConnected) { body.textContent = ''; q('#sn-err').textContent = e.message; }
      return;
    }
    if (!body.isConnected) return;
    const h = r.health, u = h.ups;
    const facts = [[net('role'), net('role_' + (h.role || 'other'))], [net('name'), h.name], [net('description'), h.description], [net('location'), h.location]];
    if (u) facts.push([net('source'), net('source_' + u.source)], [net('battery'), net('battery_' + u.battery)], [net('charge'), u.charge_pct == null ? '' : I18n.num(u.charge_pct, 0, 0) + ' %'], [net('load'), u.load_pct == null ? '' : I18n.num(u.load_pct, 0, 0) + ' %']);
    body.className = '';
    body.innerHTML = `<table style="margin-bottom:10px"><tbody>${facts.map(([k, v]) => `<tr><th style="width:1%;white-space:nowrap">${esc(k)}</th><td>${esc(unknown(v))}</td></tr>`).join('')}</tbody></table>
      ${h.ports.length ? `<p class="muted" style="margin:0 0 6px">${esc(t('ports_help'))} <button type="button" class="btn small sec" id="sn-all">${esc(t('all_up'))}</button></p>
      <div class="wide" style="max-height:48vh;overflow:auto">${table([t('must_be_up'), net('port'), net('state'), net('speed'), net('connected_to')], h.ports.map((p, i) =>
        `<tr><td><input type="checkbox" style="width:auto" data-i="${i}" ${p.watched ? 'checked' : ''}></td><td>${esc(p.name)}</td><td class="${p.up ? 'ok' : 'muted'}">${esc(net(p.up ? 'up' : p.enabled ? 'down' : 'disabled'))}</td><td>${p.up && p.mbit ? esc(mbit(p.mbit)) + ' Mbit/s' : '–'}</td><td>${esc(p.alias)}</td></tr>`))}</div>` : ''}`;
    if (h.unknown_ports.length) q('#sn-err').textContent = t('unknown_ports', { ports: h.unknown_ports.join(', ') });
    else if (h.no_ups_data) q('#sn-err').textContent = net('no_ups_data');
    else if (r.key === false) q('#sn-err').textContent = t('no_key');
    const boxes = [...dlg.querySelectorAll('input[data-i]')];
    if (!boxes.length) return;
    q('#sn-all').onclick = () => boxes.forEach(b => { if (h.ports[+b.dataset.i].up) b.checked = true; });
    q('#sn-use').hidden = false;
    q('#sn-use').onclick = () => {
      // By name where that says which one it is: numbers can move after a new module.
      const names = h.ports.map(p => p.name), once = n => n && !n.includes(',') && names.filter(x => x === n).length === 1;
      const ports = boxes.filter(b => b.checked).map(b => h.ports[+b.dataset.i]).map(p => once(p.name) ? p.name : String(p.index)).join(', ');
      const input = document.querySelector('#f-sn-ports');
      if (input) { input.value = ports; input.dispatchEvent(new Event('input', { bubbles: true })); input.dispatchEvent(new Event('change', { bubbles: true })); }
      dlg.close();
    };
  }

  // --- tags for the I/O list ----------------------------------------------------------------
  // SW1 with ifOperStatus.3 becomes SW1.ifOperStatus_3, and upsOutputSource.0 without the 0.
  const tagName = (device, object) => `${device}.${object.replace(/^([a-z]\w*)\.0$/i, '$1').replace(/^(?=\d)/, 'oid_').replace(/\./g, '_')}`;

  function pick() {
    const { settings, title } = start(), device = S.draft.name, known = !S.isNew && saved('devices', device);
    const picked = new Map();
    let seen = [];
    dlg.innerHTML = `<h3 style="margin:0 0 4px">${esc(t('pick_title', { device: title }))}</h3>
      <p class="muted" style="margin:0 0 8px">${esc(t('pick_help'))}</p>
      <div style="display:flex;gap:12px;align-items:end;flex-wrap:wrap;margin-bottom:8px">
        <label>${esc(t('look_in'))}<br><select id="sn-root" style="width:300px">${ROOTS.map(([oid, key]) => `<option value="${oid}">${esc(t(key))}</option>`).join('')}<option value="">${esc(t('root_other'))}</option></select></label>
        <label id="sn-oid-row" hidden>${esc(t('number'))}<br><input id="sn-oid" placeholder="1.3.6.1.4.1" style="width:220px"></label>
        <button type="button" class="btn" id="sn-walk">${esc(t('look'))}</button>
        <label>${esc(t('search'))}<br><input id="sn-search" type="search"></label>
        <span class="muted" id="sn-state"></span></div>
      <div style="display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:12px">
        <div class="wide" id="sn-seen" style="height:50vh;overflow:auto"></div>
        <div class="wide" id="sn-picked" style="height:50vh;overflow:auto"></div></div>
      <div class="err" id="sn-err" style="min-height:1.4em;margin-top:6px;white-space:pre-wrap"></div>
      <div style="display:flex;gap:8px;justify-content:flex-end"><button type="button" class="btn sec" id="sn-close">${esc(T('common.close'))}</button><button type="button" class="btn" id="sn-add" disabled></button></div>`;
    const err = q('#sn-err');
    if (!known) err.textContent = t('save_first');

    const drawSeen = () => {
      const search = q('#sn-search').value.trim().toLowerCase();
      const rows = seen.filter(o => `${o.object} ${o.value}`.toLowerCase().includes(search));
      q('#sn-seen').innerHTML = table(['', t('object'), t('value')], rows.map((o, i) => `<tr><td style="width:1%"><input type="checkbox" style="width:auto" data-i="${i}" ${picked.has(o.object) ? 'checked' : ''}></td><td><code style="overflow-wrap:anywhere">${esc(o.object)}</code></td><td style="overflow-wrap:anywhere">${esc(o.value)}</td></tr>`));
      q('#sn-seen').querySelectorAll('input').forEach(box => {
        const o = rows[+box.dataset.i];
        box.onchange = () => {
          // Up or down is what a person wants to know of a port, not 1 or 2.
          const type = /^if(Oper|Admin)Status\./.test(o.object) ? 'BOOL' : o.data_type;
          if (box.checked) picked.set(o.object, { name: tagName(device, o.object), address: 'snmp:' + o.object, data_type: type }); else picked.delete(o.object);
          drawPicked();
        };
      });
    };
    const drawPicked = () => {
      q('#sn-picked').innerHTML = table([t('tag'), T('eng.col.type'), T('eng.col.address'), ''], [...picked].map(([key, p]) => `<tr data-key="${esc(key)}"><td><input value="${esc(p.name)}" style="min-width:150px"></td><td><select style="min-width:110px">${TYPES.map(x => `<option ${x === p.data_type ? 'selected' : ''}>${x}</option>`).join('')}</select></td><td><input value="${esc(p.address)}" style="min-width:190px"></td><td><button type="button" class="btn small danger">✕</button></td></tr>`));
      q('#sn-picked').querySelectorAll('tr[data-key]').forEach(tr => {
        const p = picked.get(tr.dataset.key), [name, address] = tr.querySelectorAll('input');
        name.oninput = () => { p.name = name.value.trim(); };
        address.oninput = () => { p.address = address.value.trim(); };
        tr.querySelector('select').onchange = e => { p.data_type = e.target.value; };
        tr.querySelector('button').onclick = () => { picked.delete(tr.dataset.key); drawPicked(); drawSeen(); };
      });
      q('#sn-add').textContent = t('add', { count: picked.size });
      q('#sn-add').disabled = !known || !picked.size;
    };

    q('#sn-search').oninput = drawSeen;
    q('#sn-root').onchange = e => { q('#sn-oid-row').hidden = e.target.value !== ''; };
    q('#sn-walk').onclick = async () => {
      const button = q('#sn-walk'), state = q('#sn-state');
      button.disabled = true; err.textContent = known ? '' : t('save_first'); state.textContent = t('reading');
      try {
        const r = await ask('/api/eng/snmp/walk', { settings, root: q('#sn-root').value || q('#sn-oid').value });
        if (!button.isConnected) return;
        seen = r.objects;
        state.textContent = seen.length ? t('found', { count: seen.length }) + (r.more ? ' · ' + t('more') : '') : t('nothing');
        drawSeen();
      } catch (e) { if (button.isConnected) { state.textContent = ''; err.textContent = e.message; } } finally { button.disabled = false; }
    };
    q('#sn-close').onclick = () => dlg.close();
    q('#sn-add').onclick = async () => {
      err.textContent = '';
      const upsert = [...picked.values()].map(p => ({ name: p.name, device, address: p.address, type: p.data_type, description: '' }));
      const names = upsert.map(p => p.name), twice = names.filter((n, i) => names.indexOf(n) !== i);
      const wrong = upsert.filter(p => !SkipperDevices.get('snmp').canon(p.address));
      if (names.includes('')) { err.textContent = t('name_missing'); return; }
      if (twice.length) { err.textContent = t('name_twice', { names: [...new Set(twice)].join(', ') }); return; }
      if (wrong.length) { err.textContent = t('address_wrong', { names: wrong.map(p => p.name).join(', ') }); return; }
      q('#sn-add').disabled = true;
      try {
        // Never silently point a tag that is in use at something else.
        const there = (await ask('/api/eng/io/lookup', { names })).filter(p => { const n = upsert.find(u => u.name === p.name); return p.device !== device || p.address !== n.address; });
        if (there.length) { err.textContent = t('name_taken', { names: there.map(p => p.name).join(', ') }); return; }
        const r = await ask('/api/eng/io/save', { upsert, comment: t('comment', { device }) });
        picked.clear(); drawPicked(); drawSeen();
        err.innerHTML = `<span class="ok">${esc(t('added', { count: r.tags }))}</span>`;
      } catch (e) { err.textContent = e.message; } finally { q('#sn-add').disabled = !known || !picked.size; }
    };
    drawSeen(); drawPicked(); dlg.showModal();
    q('#sn-walk').click();
  }

  document.addEventListener('click', ev => {
    if (ev.target.closest?.('#sn-read')) read();
    if (ev.target.closest?.('#sn-pick')) pick();
  });
})();
