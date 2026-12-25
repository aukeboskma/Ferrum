// Choosing a tag of the central I/O list in an address field, and showing the address
// behind it. Load after /i18n.js.
//
//   SkipperIo.attach(input, { name, params, inherited })
//     The field takes an address, or `@TAG` for a tag from the list. Typing a name offers
//     matching tags. Below the field: the PLC and address of the tag.
//     name/params: object name and its parameters, for links like `@{name}.PV`
//     inherited:   the template's io, used when the field is empty
//   SkipperIo.suggest(input, { search(q) -> [tag], pick(tag) })
//     Only the drop-down list.
(function () {
  'use strict';
  const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  // An address or an address pattern, so not a tag name being typed.
  const ADDRESS = /^(-|DB(\d|\{)|[MIQEA][XBWD]?\d|P[IQEA][BWD]|[TCZ]\d+$|\{)/i;

  const css = document.createElement('style');
  css.textContent = `
    .fio-list { position:fixed; z-index:1000; background:var(--panel,#fff); color:var(--text,#111); border:1px solid var(--line,#ccc); border-radius:6px; box-shadow:0 6px 24px rgb(var(--shade, 0 0 0) / .2); max-height:280px; overflow:auto; min-width:320px; font-size:13px; }
    .fio-list div { padding:4px 10px; cursor:pointer; white-space:nowrap; }
    .fio-list div.on { background:color-mix(in srgb, var(--accent,#2457c5) 16%, transparent); }
    .fio-list small { color:var(--muted,#666); margin-left:8px; }
    .fio-at { display:block; font-size:12px; color:var(--muted,#666); white-space:nowrap; }
    .fio-at.bad { color:var(--bad,#b42318); }`;
  document.head.appendChild(css);

  function suggest(inp, o) {
    let box = null, items = [], at = -1, run = 0, timer = null;
    const close = () => { run++; clearTimeout(timer); box?.remove(); box = null; at = -1; };
    const mark = i => { at = i; [...box.children].forEach((d, k) => d.classList.toggle('on', k === i)); box.children[i]?.scrollIntoView({ block: 'nearest' }); };
    const show = async () => {
      const me = ++run, q = inp.value.trim().replace(/^@/, '');
      if (o.skip?.(inp.value.trim())) return close();
      let list; try { list = await o.search(q); } catch { return; }
      if (me !== run || document.activeElement !== inp) return;
      items = list; at = -1;
      if (!items.length) { box?.remove(); box = null; return; }
      if (!box) { box = document.createElement('div'); box.className = 'fio-list'; (inp.closest('dialog') || document.body).appendChild(box); }
      box.innerHTML = items.map(p => `<div>${esc(p.name)}<small>${esc(p.device)} ${esc(p.address)} ${esc(p.type)}${p.description ? ' · ' + esc(p.description) : ''}</small></div>`).join('');
      [...box.children].forEach((d, i) => d.onmousedown = e => { e.preventDefault(); const p = items[i]; close(); o.pick(p); });
      const r = inp.getBoundingClientRect(), below = innerHeight - r.bottom;
      box.style.left = Math.max(4, Math.min(r.left, innerWidth - box.offsetWidth - 8)) + 'px';
      if (below < box.offsetHeight + 8 && r.top > below) box.style.top = r.top - box.offsetHeight - 2 + 'px'; else box.style.top = r.bottom + 2 + 'px';
    };
    inp.addEventListener('input', () => { clearTimeout(timer); timer = setTimeout(show, 120); });
    inp.addEventListener('blur', close);
    inp.addEventListener('keydown', e => {
      if (!box) { if (e.key === 'ArrowDown') { show(); e.preventDefault(); } return; }
      if (e.key === 'ArrowDown') { mark(Math.min(items.length - 1, at + 1)); e.preventDefault(); }
      else if (e.key === 'ArrowUp') { mark(Math.max(0, at - 1)); e.preventDefault(); }
      else if (e.key === 'Enter' && at >= 0) { const p = items[at]; close(); e.preventDefault(); e.stopPropagation(); o.pick(p); }
      else if (e.key === 'Escape') { close(); e.preventDefault(); e.stopPropagation(); }
    });
    document.addEventListener('scroll', e => { if (box && !box.contains(e.target)) close(); }, true);
  }

  // Same rules as `expand` on the server; null when a parameter is unknown.
  function expand(pattern, params) {
    let ok = true;
    const s = pattern.replace(/\{([^}]*)\}/g, (_, x) => {
      const m = /^\s*([^+\-\s]+)\s*(?:([+-])\s*(\d+))?\s*$/.exec(x), v = m && params[m[1]];
      if (v === undefined || v === null || v === false) { ok = false; return ''; }
      return m[2] ? String(Number(v) + (m[2] === '-' ? -1 : 1) * Number(m[3])) : v;
    });
    return ok ? s : null;
  }

  // Questions of all fields on the screen go in one request.
  let waiting = new Map(), timer = null;
  function lookup(name) {
    return new Promise((ok, fail) => {
      if (!waiting.has(name)) waiting.set(name, []);
      waiting.get(name).push([ok, fail]);
      clearTimeout(timer);
      timer = setTimeout(async () => {
        const w = waiting; waiting = new Map();
        try {
          const r = await fetch('/api/eng/io/lookup', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ names: [...w.keys()] }) });
          if (!r.ok) throw new Error(r.status);
          const found = new Map((await r.json()).map(p => [p.name, p]));
          for (const [n, l] of w) l.forEach(x => x[0](found.get(n) || null));
        } catch (e) { for (const l of w.values()) l.forEach(x => x[1](e)); }
      }, 30);
    });
  }

  function attach(inp, o = {}) {
    const at = document.createElement('span'); at.className = 'fio-at'; inp.after(at);
    let run = 0;
    const show = async () => {
      const me = ++run, io = inp.value.trim() || o.inherited || '';
      at.textContent = ''; at.classList.remove('bad');
      if (!io.startsWith('@')) return;
      const tag = expand(io.slice(1).trim(), { name: o.name, ...o.params });
      if (tag === null) return; // a pattern on a template, or a parameter still to fill in
      let p; try { p = await lookup(tag); } catch { return; }
      if (me !== run) return;
      at.textContent = p ? `${p.device} ${p.address} ${p.type}` : T('io.not_in_list', { tag });
      at.title = p ? `${p.name}${p.description ? ' · ' + p.description : ''}` : '';
      at.classList.toggle('bad', !p);
    };
    suggest(inp, {
      skip: v => ADDRESS.test(v) || window.SkipperDevices?.ofAddress(v) || v.includes('{'),
      search: async q => { const r = await fetch('/api/eng/io/search?limit=30&q=' + encodeURIComponent(q)); return r.ok ? r.json() : []; },
      pick: p => { inp.value = '@' + p.name; inp.dispatchEvent(new Event('change', { bubbles: true })); show(); },
    });
    inp.addEventListener('change', show);
    show();
  }

  window.SkipperIo = { attach, suggest };
})();
