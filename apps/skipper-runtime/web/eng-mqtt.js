// Engineering screen: listen to an MQTT broker and pick tags for the I/O list from what
// arrives. The form itself is in device-mqtt.js. Uses the globals of eng.html (S, T, esc,
// readForm, saved).
(() => {
  'use strict';
  const t = (key, args) => I18n.t('devices.mqtt.' + key, args);
  const TYPES = ['BOOL', 'INT', 'DINT', 'REAL', 'STRING[80]', 'STRING[254]'];

  async function ask(path, data) {
    const r = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
    const text = await r.text();
    let body; try { body = JSON.parse(text); } catch { body = {}; }
    if (r.ok) return body;
    // The server explains in English; for what an engineer meets most there is a translation.
    const said = body.errors?.join('\n') || text || String(r.status), key = 'error.' + body.code;
    if (!body.code || !I18n.has('devices.mqtt.' + key)) throw new Error(said);
    throw new Error(['login', 'filter', 'simulation'].includes(body.code) ? t(key) : `${t(key)}\n${said}`);
  }

  const dlg = document.createElement('dialog');
  dlg.style.cssText = 'width:min(1250px,96vw)';
  document.body.append(dlg);

  // hall1/sensor3 with field temp becomes sensor3.temp, as does hall1/sensor3/temp.
  function tagName(topic, field) {
    const levels = topic.split('/').filter(Boolean);
    return [...levels.slice(field ? -1 : -2), field].filter(Boolean).join('.').replace(/[{}]/g, '_').replace(/^@+/, '');
  }

  function open() {
    readForm('devices');
    const { address, tls, ca, user, password, silence_s } = S.draft, settings = { address, tls, ca, user, password, silence_s };
    const device = S.draft.name, broker = device || address, known = !S.isNew && saved('devices', device);
    const topics = new Map(), picked = new Map();
    dlg.innerHTML = `<h3 style="margin:0 0 4px">${esc(t('title', { broker }))}</h3>
      <p class="muted" style="margin:0 0 8px">${esc(t('help'))}</p>
      <div style="display:flex;gap:12px;align-items:end;flex-wrap:wrap;margin-bottom:8px">
        <label>${esc(t('filter'))}<br><input id="mq-filter" value="#" title="${esc(t('filter_hint'))}" style="width:260px"></label>
        <label>${esc(t('seconds'))}<br><input id="mq-seconds" type="number" class="num" min="1" max="60" value="5"></label>
        <button type="button" class="btn" id="mq-listen">${esc(t('listen'))}</button>
        <label>${esc(t('search'))}<br><input id="mq-search" type="search"></label>
        <span class="muted" id="mq-state"></span></div>
      <div style="display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:12px">
        <div class="wide" id="mq-seen" style="height:52vh;overflow:auto"></div>
        <div class="wide" id="mq-picked" style="height:52vh;overflow:auto"></div></div>
      <div class="err" id="mq-err" style="min-height:1.4em;margin-top:6px;white-space:pre-wrap"></div>
      <div style="display:flex;gap:8px;justify-content:flex-end"><button type="button" class="btn sec" id="mq-close">${esc(T('common.close'))}</button><button type="button" class="btn" id="mq-add" disabled></button></div>`;
    const q = x => dlg.querySelector(x), err = q('#mq-err');
    if (!known) err.textContent = t('save_first');

    const drawSeen = () => {
      const search = q('#mq-search').value.trim().toLowerCase(), rows = [];
      for (const { topic, values } of [...topics.values()].sort((a, b) => a.topic.localeCompare(b.topic))) for (const s of values) {
        const a = `mqtt:${topic}${s.field ? '#' + s.field : ''}`;
        if (a.toLowerCase().includes(search)) rows.push({ a, topic, s });
      }
      q('#mq-seen').innerHTML = `<table><thead><tr><th style="width:1%"></th><th>${esc(t('topic'))}</th><th>${esc(t('field'))}</th><th>${esc(t('value'))}</th></tr></thead><tbody>${rows.map((r, i) => `<tr><td>${r.s.data_type ? `<input type="checkbox" style="width:auto" data-i="${i}" ${picked.has(r.a) ? 'checked' : ''}>` : ''}</td><td>${i && rows[i - 1].topic === r.topic ? '' : `<code>${esc(r.topic)}</code>`}</td><td>${r.s.field ? `<code>${esc(r.s.field)}</code>` : `<span class="muted">${esc(t('whole'))}</span>`}</td><td>${esc(r.s.value)}</td></tr>`).join('')}</tbody></table>`;
      q('#mq-seen').querySelectorAll('input').forEach(box => {
        const { a, topic, s } = rows[+box.dataset.i];
        box.onchange = () => { if (box.checked) picked.set(a, { name: tagName(topic, s.field), data_type: s.data_type }); else picked.delete(a); drawPicked(); };
      });
    };
    const drawPicked = () => {
      q('#mq-picked').innerHTML = `<table><thead><tr><th>${esc(t('tag'))}</th><th>${esc(T('eng.col.type'))}</th><th>${esc(T('eng.col.address'))}</th><th></th></tr></thead><tbody>${[...picked].map(([a, p]) => `<tr data-a="${esc(a)}"><td><input value="${esc(p.name)}" style="min-width:140px"></td><td><select style="min-width:120px">${TYPES.map(x => `<option ${x === p.data_type ? 'selected' : ''}>${x}</option>`).join('')}</select></td><td><code style="white-space:normal;overflow-wrap:anywhere">${esc(a)}</code></td><td><button type="button" class="btn small danger">✕</button></td></tr>`).join('')}</tbody></table>`;
      q('#mq-picked').querySelectorAll('tr[data-a]').forEach(tr => {
        const a = tr.dataset.a;
        tr.querySelector('input').oninput = e => { picked.get(a).name = e.target.value.trim(); };
        tr.querySelector('select').onchange = e => { picked.get(a).data_type = e.target.value; };
        tr.querySelector('button').onclick = () => { picked.delete(a); drawPicked(); drawSeen(); };
      });
      q('#mq-add').textContent = t('add', { count: picked.size });
      q('#mq-add').disabled = !known || !picked.size;
    };

    q('#mq-search').oninput = drawSeen;
    q('#mq-listen').onclick = async () => {
      const seconds = Math.min(60, Math.max(1, Math.round(+q('#mq-seconds').value) || 5)), button = q('#mq-listen'), state = q('#mq-state');
      button.disabled = true; err.textContent = known ? '' : t('save_first'); state.textContent = t('listening', { n: seconds });
      try {
        const r = await ask('/api/eng/mqtt/listen', { settings, filter: q('#mq-filter').value, seconds });
        if (!button.isConnected) return;
        // What was heard before stays: a sensor may send once a minute.
        for (const x of r.topics) {
          const old = topics.get(x.topic)?.values.filter(o => !x.values.some(n => n.field === o.field)) || [];
          topics.set(x.topic, { topic: x.topic, values: [...x.values, ...old] });
        }
        state.textContent = topics.size ? t('heard', { count: topics.size }) + (r.more ? ' · ' + t('more') : '') : t('nothing');
        if (user && r.key === false) err.textContent = t('no_key');
        drawSeen();
      } catch (e) { if (button.isConnected) { state.textContent = ''; err.textContent = e.message; } } finally { button.disabled = false; }
    };
    q('#mq-close').onclick = () => dlg.close();
    q('#mq-add').onclick = async () => {
      err.textContent = '';
      const upsert = [...picked].map(([address, p]) => ({ name: p.name, device, address, type: p.data_type, description: '' }));
      const names = upsert.map(p => p.name), twice = names.filter((n, i) => names.indexOf(n) !== i);
      if (names.includes('')) { err.textContent = t('name_missing'); return; }
      if (twice.length) { err.textContent = t('name_twice', { names: [...new Set(twice)].join(', ') }); return; }
      q('#mq-add').disabled = true;
      try {
        // Never silently point a tag that is in use at something else.
        const there = (await ask('/api/eng/io/lookup', { names })).filter(p => { const n = upsert.find(u => u.name === p.name); return p.device !== device || p.address !== n.address; });
        if (there.length) { err.textContent = t('name_taken', { names: there.map(p => p.name).join(', ') }); return; }
        const r = await ask('/api/eng/io/save', { upsert, comment: t('comment', { broker }) });
        picked.clear(); drawPicked(); drawSeen();
        err.innerHTML = `<span class="ok">${esc(t('added', { count: r.tags }))}</span>`;
      } catch (e) { err.textContent = e.message; } finally { q('#mq-add').disabled = !known || !picked.size; }
    };
    drawSeen(); drawPicked(); dlg.showModal();
    q('#mq-listen').click();
  }

  document.addEventListener('click', ev => { if (ev.target.closest?.('#mq-pick')) open(); });
})();
