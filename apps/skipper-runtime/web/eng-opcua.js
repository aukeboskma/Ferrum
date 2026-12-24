// Engineering screen: test the connection with an OPC UA server, approve its certificate,
// and pick tags from it for the I/O list. The form itself is in device-opcua.js. Uses the
// globals of eng.html (S, esc, readForm, saved).
(() => {
  'use strict';
  const t = (key, args) => I18n.t('devices.opcua.' + key, args);
  const has = key => I18n.has('devices.opcua.' + key);

  async function ask(path, data) {
    const r = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
    const text = await r.text();
    let body; try { body = JSON.parse(text); } catch { body = {}; }
    if (!r.ok) throw new Error(explain(body.code, body.errors?.join('\n') || text || r.status));
    return body;
  }
  // The server explains in English; for what an engineer meets most there is a translation.
  const explain = (code, text) => code && has('error.' + code) ? t('error.' + code) : String(text);

  function settings() {
    readForm('devices');
    const { address, security, user, password, server_certificate } = S.draft;
    return { address, security, user, password, server_certificate };
  }

  // ---------- test ----------
  async function test() {
    const out = document.querySelector('#ua-result'), s = settings();
    if (!s.address) { out.innerHTML = `<span class="err">${esc(T('eng.err.ip'))}</span>`; return; }
    out.innerHTML = `<span class="muted">${esc(t('testing'))}</span>`;
    let r; try { r = await ask('/api/eng/opcua/test', s); } catch (e) { out.innerHTML = `<span class="err">${esc(e.message)}</span>`; return; }
    if (!out.isConnected) return;
    const c = r.offer?.certificate, line = r.ok ? `<b class="ok">${esc(t('works', { ms: r.ms }))}</b>` : `<b class="err">${esc(explain(r.code, r.error))}</b>`;
    const detail = !r.ok && has('error.' + r.code) && ['unreachable', 'refused', 'endpoint', 'settings', 'identity'].includes(r.code) ? `<div class="muted">${esc(r.error)}</div>` : '';
    const approve = c && s.security !== 'none' && c.thumbprint !== s.server_certificate;
    const offers = (r.offer?.endpoints || []).filter(e => e.usable).map(e => `${t('level.' + e.security)} (${e.policy}): ${[e.anonymous && t('anonymous'), e.user_name && t('with_user')].filter(Boolean).join(', ')}`);
    out.innerHTML = `<div class="script">${line}${detail}
      ${r.ok && s.user && r.key === false ? `<div class="err">${esc(t('no_key'))}</div>` : ''}
      ${r.offer?.server ? `<div>${esc(t('server', { name: r.offer.server }))}</div>` : ''}
      ${approve ? `<div style="margin:8px 0"><b>${esc(t(s.server_certificate ? 'approve_changed' : 'approve_new'))}</b>
        <div>${esc(c.subject)}${c.not_after ? ` · ${esc(t('valid_until', { date: new Date(c.not_after).toLocaleDateString(I18n.locale) }))}` : ''}</div>
        <div><code style="overflow-wrap:anywhere">${esc(c.thumbprint)}</code></div>
        <p class="muted" style="margin:4px 0">${esc(t('approve_help'))}</p>
        <button type="button" class="btn small" id="ua-approve">${esc(t('approve'))}</button></div>` : ''}
      ${offers.length ? `<details><summary>${esc(t('offers'))}</summary><ul style="margin:4px 0">${[...new Set(offers)].map(o => `<li>${esc(o)}</li>`).join('')}</ul></details>` : ''}</div>`;
    const b = out.querySelector('#ua-approve');
    if (b) b.onclick = () => {
      document.querySelector('#f-ua-certificate').value = c.thumbprint;
      document.querySelector('#ua-certificate').textContent = c.thumbprint;
      test();
    };
  }

  // ---------- pick tags ----------
  const dlg = document.createElement('dialog');
  dlg.style.cssText = 'width:min(1150px,95vw)';
  document.body.append(dlg);

  // "DB_Motor"."Speed" becomes DB_Motor.Speed; a node without a readable name gets the path.
  function tagName(node, path) {
    const id = /(?:^|;)(?:s=)?(".*)$/.exec(node.address);
    const name = id ? id[1].replace(/"/g, '') : [...path.slice(-1), node.name].join('.');
    return name.replace(/[{}]/g, '_').replace(/^@+/, '');
  }

  function browse() {
    const s = settings(), device = S.draft.name, picked = new Map(), known = !S.isNew && saved('devices', device);
    if (!s.address) return test();
    dlg.innerHTML = `<h3 style="margin:0 0 4px">${esc(t('browse_title', { plc: device || s.address }))}</h3>
      <p class="muted" style="margin:0 0 8px">${esc(t('browse_help'))}</p>
      <div style="display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:12px">
        <div class="tree wide" id="ua-tree" style="height:55vh;overflow:auto"></div>
        <div class="wide" id="ua-picked" style="height:55vh;overflow:auto"></div></div>
      <div class="err" id="ua-err" style="min-height:1.4em;margin-top:6px;white-space:pre-wrap">${known ? '' : esc(t('save_first'))}</div>
      <div style="display:flex;gap:8px;justify-content:flex-end"><button type="button" class="btn sec" id="ua-close">${esc(T('common.close'))}</button><button type="button" class="btn" id="ua-add" disabled></button></div>`;
    const q = x => dlg.querySelector(x), err = q('#ua-err');

    const drawPicked = () => {
      q('#ua-picked').innerHTML = `<table><thead><tr><th>${esc(t('tag'))}</th><th>${esc(T('eng.col.type'))}</th><th>${esc(T('eng.col.address'))}</th><th></th></tr></thead><tbody>${[...picked].map(([a, p]) => `<tr data-a="${esc(a)}"><td><input value="${esc(p.name)}" style="min-width:150px"></td><td>${esc(p.data_type)}</td><td><code>${esc(a)}</code></td><td><button type="button" class="btn small danger">✕</button></td></tr>`).join('')}</tbody></table>`;
      q('#ua-picked').querySelectorAll('tr[data-a]').forEach(tr => {
        const a = tr.dataset.a;
        tr.querySelector('input').oninput = e => { picked.get(a).name = e.target.value.trim(); };
        tr.querySelector('button').onclick = () => { picked.delete(a); const b = [...q('#ua-tree').querySelectorAll('input[data-a]')].find(i => i.dataset.a === a); if (b) b.checked = false; drawPicked(); };
      });
      q('#ua-add').textContent = t('add', { count: picked.size });
      q('#ua-add').disabled = !known || !picked.size;
    };
    const pick = (node, path, on) => {
      if (on) { if (!picked.has(node.address)) picked.set(node.address, { name: tagName(node, path), data_type: node.data_type }); }
      else picked.delete(node.address);
    };

    async function open(ul, at, path) {
      ul.innerHTML = `<li class="muted">${esc(T('common.loading'))}</li>`;
      let r; try { r = await ask('/api/eng/opcua/browse', { settings: s, at }); } catch (e) { ul.innerHTML = `<li class="err">${esc(e.message)}</li>`; return false; }
      ul.innerHTML = '';
      const usable = r.children.filter(c => c.data_type), boxes = [];
      if (usable.length > 1) {
        const li = document.createElement('li');
        li.innerHTML = `<div class="muted"><input type="checkbox" style="width:auto"> ${esc(t('all', { count: usable.length }))}</div>`;
        const all = li.querySelector('input');
        all.onchange = () => { usable.forEach((c, i) => { pick(c, path, all.checked); boxes[i].checked = all.checked; }); drawPicked(); };
        ul.append(li);
      }
      for (const c of r.children) {
        const li = document.createElement('li'), row = document.createElement('div');
        row.innerHTML = `${c.data_type ? `<input type="checkbox" style="width:auto" data-a="${esc(c.address)}">` : ''}<span data-open style="width:1em">▸</span><span>${esc(c.name)}</span>${c.data_type ? `<span class="lvl">${esc(c.data_type)}</span>` : ''}<span class="sub">${esc(c.value ?? '')}${c.data_type && !c.writable ? ` · ${esc(t('read_only'))}` : ''}</span>`;
        li.append(row); ul.append(li);
        const box = row.querySelector('input'), arrow = row.querySelector('[data-open]');
        if (box) { boxes.push(box); box.checked = picked.has(c.address); box.onchange = () => { pick(c, path, box.checked); drawPicked(); }; }
        // A plain value has nothing below it.
        if (c.data_type) { arrow.remove(); row.onclick = e => { if (e.target !== box) box.click(); }; continue; }
        let sub = null;
        row.onclick = async () => {
          if (sub) { sub.hidden = !sub.hidden; arrow.textContent = sub.hidden ? '▸' : '▾'; return; }
          sub = document.createElement('ul'); li.append(sub); arrow.textContent = '▾';
          if (!await open(sub, c.address, [...path, c.name])) { const bad = sub; sub = null; setTimeout(() => { bad.remove(); arrow.textContent = '▸'; }, 5000); }
          else if (!sub.children.length) sub.innerHTML = `<li class="muted">${esc(t('empty'))}</li>`;
        };
      }
      if (r.more) ul.insertAdjacentHTML('beforeend', `<li class="muted">${esc(t('more'))}</li>`);
      return true;
    }

    q('#ua-close').onclick = () => dlg.close();
    q('#ua-add').onclick = async () => {
      err.textContent = '';
      const upsert = [...picked].map(([address, p]) => ({ name: p.name, device, address, type: p.data_type, description: '' }));
      const names = upsert.map(p => p.name), twice = names.filter((n, i) => names.indexOf(n) !== i);
      if (names.includes('')) { err.textContent = t('name_missing'); return; }
      if (twice.length) { err.textContent = t('name_twice', { names: [...new Set(twice)].join(', ') }); return; }
      q('#ua-add').disabled = true;
      try {
        // Never silently point a tag that is in use at something else.
        const there = (await ask('/api/eng/io/lookup', { names })).filter(p => { const n = upsert.find(u => u.name === p.name); return p.device !== device || p.address !== n.address; });
        if (there.length) { err.textContent = t('name_taken', { names: there.map(p => p.name).join(', ') }); return; }
        const r = await ask('/api/eng/io/save', { upsert, comment: t('comment', { plc: device }) });
        picked.clear(); q('#ua-tree').querySelectorAll('input').forEach(i => { i.checked = false; }); drawPicked();
        err.innerHTML = `<span class="ok">${esc(t('added', { count: r.tags }))}</span>`;
      } catch (e) { err.textContent = e.message; } finally { q('#ua-add').disabled = !known || !picked.size; }
    };
    drawPicked(); dlg.showModal();
    const top = document.createElement('ul'); q('#ua-tree').append(top); open(top, null, []);
  }

  document.addEventListener('click', ev => {
    const b = ev.target.closest?.('[data-ua]'); if (!b) return;
    if (b.dataset.ua === 'test') test(); else browse();
  });
})();
