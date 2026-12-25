// Trend tool: formulas. A pen whose name starts with `= ` is a formula over stored tags,
// calculated by the server for the window on screen (POST /api/trend/calc). The window here
// tries one, and lets an engineer keep it as a calculated tag.
(function () {
  'use strict';
  const PREFIX = '= ';
  const $ = s => document.querySelector(s);
  const esc = v => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  const is = tag => tag.startsWith(PREFIX);
  // A name with other characters goes between braces, as the server writes it.
  const quote = tag => /^[A-Za-z_][\w.]*$/.test(tag) ? tag : `{${tag}}`;

  async function post(path, body) {
    const r = await fetch(path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    const text = await r.text(); let j = null; try { j = JSON.parse(text); } catch { /* plain text */ }
    if (!r.ok) throw new Error(j?.errors?.join('\n') || text || r.status);
    return j;
  }

  // One pen, in the shape of /api/trend/data.
  async function series(tag, from, to, width) {
    const d = await post('/api/trend/calc', { formula: tag.slice(PREFIX.length), from: new Date(from).toISOString(), to: new Date(to).toISOString(), width });
    return { ...d.series, tag };
  }

  // Tags and formulas together. A formula that cannot be calculated leaves the others alone.
  async function data(tags, from, to, width) {
    const iso = t => new Date(t).toISOString();
    const errors = [];
    const [plain, ...calc] = await Promise.all([
      fetch(`/api/trend/data?tags=${encodeURIComponent(tags.filter(t => !is(t)).join(','))}&from=${iso(from)}&to=${iso(to)}&width=${width}`)
        .then(async r => { if (!r.ok) throw new Error((await r.text()) || r.status); return r.json(); }),
      ...tags.filter(is).map(t => series(t, from, to, width).catch(e => { errors.push(`${t}: ${e.message}`); return { tag: t, mode: 'raw', text: false, count: 0, before: null, points: [] }; })),
    ]);
    return { ...plain, series: [...plain.series, ...calc], errors };
  }

  const FUNCTIONS = ['avg(', 'min(', 'max(', 'total(', 'hours(', 'count(', 'increase(', 'ago(', 'if(', 'round('];
  let o = null, dlg = null, timer = null, seq = 0;

  function build() {
    dlg = document.createElement('dialog'); dlg.id = 'calc-dlg'; dlg.style.cssText = 'width:min(760px,95vw)';
    dlg.innerHTML = `<form method="dialog">
      <strong>${esc(T('trend.calc.title'))}</strong>
      <p class="small muted" style="margin:4px 0 8px">${esc(T('trend.calc.help'))}</p>
      <textarea id="calc-text" rows="3" spellcheck="false" style="width:100%;font:13px var(--mono)" aria-label="${esc(T('trend.calc.title'))}" placeholder="TA100100.Energy / TA100100.Volume"></textarea>
      <div id="calc-result" class="small" role="status" style="min-height:2.6em;white-space:pre-wrap;margin:4px 0"></div>
      <div class="small muted">${esc(T('trend.calc.insert'))}</div>
      <div id="calc-tags" style="display:flex;flex-wrap:wrap;gap:4px;margin:4px 0"></div>
      <span class="picker" style="display:block"><input id="calc-search" list="calc-list" autocomplete="off" style="width:100%" placeholder="${esc(T('trend.tag_search'))}"><datalist id="calc-list"></datalist></span>
      <div id="calc-fns" style="display:flex;flex-wrap:wrap;gap:4px;margin:6px 0">${FUNCTIONS.map(f => `<button type="button" class="btn small" data-fn="${f}" title="${esc(T('trend.calc.fn.' + f.slice(0, -1)))}">${f.slice(0, -1)}</button>`).join('')}</div>
      <p class="small muted" id="calc-hint" style="min-height:1.4em;margin:0">${esc(T('trend.calc.periods'))}</p>
      <details id="calc-keep" style="margin-top:8px"><summary>${esc(T('trend.calc.keep'))}</summary>
        <p class="small muted">${esc(T('trend.calc.keep_help'))} <a href="/calc">${esc(T('trend.calc.all'))}</a></p>
        <div style="display:flex;flex-wrap:wrap;gap:8px">
          <label class="small muted">${esc(T('trend.calc.name'))}<br><input id="calc-name" maxlength="60" style="width:180px"></label>
          <label class="small muted">${esc(T('trend.col.eu'))}<br><input id="calc-unit" maxlength="20" style="width:80px"></label>
          <label class="small muted">${esc(T('trend.calc.every'))}<br><input id="calc-every" type="number" min="1" max="86400" value="10" style="width:90px"></label>
          <label class="small muted" style="flex:1">${esc(T('trend.calc.description'))}<br><input id="calc-desc" maxlength="200" style="width:100%"></label>
        </div>
        <div style="display:flex;flex-wrap:wrap;gap:8px;align-items:end;margin-top:8px">
          <label class="small" style="flex:1 1 100%"><input type="checkbox" id="calc-event"> ${esc(T('trend.calc.event'))}</label>
          <span id="calc-event-more"><label class="small muted">${esc(T('trend.calc.event_min'))}<br><input id="calc-min" type="number" min="0" max="86400" value="60" style="width:90px"></label>
          <label class="small muted">${esc(T('trend.calc.event_list'))}<br><input id="calc-reasons" maxlength="60" style="width:180px"></label></span>
        </div>
        <div style="display:flex;gap:8px;align-items:center;margin-top:8px"><button class="btn" type="button" id="calc-save">${esc(T('trend.calc.save'))}</button><span class="small" id="calc-saved" role="status" style="white-space:pre-wrap"></span></div>
      </details>
      <div style="display:flex;gap:8px;justify-content:flex-end;margin-top:12px"><button class="btn" value="cancel">${esc(T('common.close'))}</button><button class="btn on" type="button" id="calc-show">${esc(T('trend.calc.show'))}</button></div>
    </form>`;
    document.body.appendChild(dlg);
    $('#calc-text').oninput = check;
    $('#calc-text').onkeydown = e => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); show(); } };
    $('#calc-show').onclick = show;
    $('#calc-save').onclick = save;
    $('#calc-event').onchange = events; events();
    $('#calc-fns').onclick = e => { const f = e.target.dataset.fn; if (f) insert(f); };
    $('#calc-fns').onmouseover = $('#calc-fns').onfocusin = e => { const f = e.target.dataset.fn; if (f) $('#calc-hint').textContent = T('trend.calc.fn.' + f.slice(0, -1)); };
    $('#calc-fns').onmouseout = () => { $('#calc-hint').textContent = T('trend.calc.periods'); };
    $('#calc-tags').onclick = e => { const t = e.target.dataset.tag; if (t) insert(quote(t)); };
    $('#calc-search').oninput = e => {
      const v = e.target.value;
      if (o.catalog.some(t => t.name === v)) { insert(quote(v)); e.target.value = ''; $('#calc-list').textContent = ''; return; }
      const w = v.toLowerCase().split(/\s+/).filter(Boolean);
      $('#calc-list').innerHTML = w.length ? o.catalog.filter(t => t.kind !== 'identity' && w.every(x => `${t.name} ${t.description || ''}`.toLowerCase().includes(x))).slice(0, 40).map(t => `<option value="${esc(t.name)}">${esc(I18n.text(t, 'description') || '')}</option>`).join('') : '';
    };
    $('#calc-search').onkeydown = e => { if (e.key === 'Enter') e.preventDefault(); };
  }

  function events() { const on = $('#calc-event').checked; $('#calc-event-more').style.display = on ? 'contents' : 'none'; $('#calc-unit').disabled = on; }

  function insert(text) {
    const el = $('#calc-text'); const [a, b] = [el.selectionStart, el.selectionEnd];
    el.setRangeText(text, a, b, 'end'); el.focus(); check();
  }
  const formula = () => $('#calc-text').value.trim().replace(/^=\s*/, '').replace(/\s+/g, ' ');

  // What the formula gives at the end of the window, or what is wrong with it.
  function check() {
    clearTimeout(timer); const f = formula(), el = $('#calc-result'), n = ++seq;
    if (!f) { el.textContent = ''; return; }
    timer = setTimeout(async () => {
      try {
        const [from, to] = o.window(); const s = await series(PREFIX + f, from, to, 200);
        if (n !== seq) return;
        const good = s.points.filter(p => p.v !== null), last = s.points[s.points.length - 1];
        el.style.color = good.length ? 'var(--good, inherit)' : 'var(--bad)';
        el.textContent = !good.length ? T('trend.calc.nothing')
          : T('trend.calc.result', { value: last.v === null ? '–' : I18n.num(last.v, 3), min: I18n.num(Math.min(...good.map(p => p.v)), 3), max: I18n.num(Math.max(...good.map(p => p.v)), 3) });
      } catch (e) { if (n === seq) { el.style.color = 'var(--bad)'; el.textContent = e.message; } }
    }, 350);
  }

  function show() {
    const f = formula(); if (!f) return;
    o.show(PREFIX + f, o.tag); dlg.close();
  }

  async function save() {
    const out = $('#calc-saved'), name = $('#calc-name').value.trim(); out.style.color = 'var(--bad)';
    if (!formula()) { out.textContent = T('trend.calc.no_formula'); return; }
    if (!name) { out.textContent = T('trend.calc.no_name'); $('#calc-name').focus(); return; }
    $('#calc-save').disabled = true;
    try {
      const r = await post('/api/trend/calc/save', { name, formula: formula(), every_s: +$('#calc-every').value || 10, event: $('#calc-event').checked ? { min_s: +$('#calc-min').value || 0, reasons: $('#calc-reasons').value.trim() } : undefined, unit: $('#calc-event').checked ? '' : $('#calc-unit').value, description: $('#calc-desc').value });
      out.style.color = ''; out.innerHTML = `${esc(T('trend.calc.saved', { tag: r.tag }))} <a href="/eng">${esc(T('nav.engineering'))}</a>`;
    } catch (e) { out.textContent = e.message; }
    finally { $('#calc-save').disabled = false; }
  }

  // {catalog, tags: names of the pens, tag: formula pen to change, engineer, window(), show(tag, old)}
  function open(options) {
    o = options; if (!dlg) build();
    $('#calc-text').value = o.tag ? o.tag.slice(PREFIX.length) : '';
    $('#calc-tags').innerHTML = o.tags.filter(t => !is(t)).map(t => `<button type="button" class="btn small" data-tag="${esc(t)}">${esc(t)}</button>`).join('');
    $('#calc-keep').hidden = !o.engineer || !!window.SKIPPER_ENGINEERING; $('#calc-saved').textContent = ''; $('#calc-name').value = ''; $('#calc-result').textContent = '';
    dlg.showModal(); $('#calc-text').focus(); check();
  }

  window.TrendCalc = { is, data, open };
})();
