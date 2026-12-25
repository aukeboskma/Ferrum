// Display editor: theme colours (docs/theme-colours.md): window.HmiEditTheme.
//
//   control(value, placeholder, commit)   colour field: a button with the colours, and the text
//   pick(anchor, value, choose)           the list of colours below `anchor`
//   edit()                                dialog with the colours of the theme
//   convert()                             replace the fixed colours of the open document
//
// Loaded after the editor script; uses its globals (doc, h, api, checkpoint, draw, toast).
'use strict';
window.HmiEditTheme = (() => {
  const S = window.SkipperTheme;
  document.head.append(h('style', {}, `
  .th-sw { display:inline-block; width:36px; height:24px; flex:none; padding:0; border:1px solid var(--line); border-radius:5px; }
  .th-none { background:linear-gradient(to top right, transparent 47%, var(--bad) 47% 53%, transparent 53%); }
  .th-pop { position:fixed; z-index:60; width:min(400px, 96vw); max-height:min(560px, 90svh); overflow:auto; padding:8px; background:var(--panel); color:var(--text); border:1px solid var(--line); border-radius:8px; box-shadow:0 8px 24px rgb(var(--shade) / .3); }
  .th-pop h5 { margin:8px 2px 4px; font-size:12px; font-weight:600; color:var(--muted); } .th-pop h5:first-child { margin-top:0; }
  .th-pop .g { display:grid; grid-template-columns:1fr 1fr; gap:2px; }
  .th-pop .g button { display:flex; gap:7px; align-items:center; padding:3px 5px; border-color:transparent; text-align:left; min-width:0; }
  .th-pop .g button:hover { border-color:var(--line); } .th-pop .g button.on { border-color:var(--accent); font-weight:600; }
  .th-pop .g span:last-child { overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .th-pop .g .th-sw { width:20px; height:18px; }
  .th-foot { display:flex; gap:6px; align-items:center; margin-top:8px; padding-top:8px; border-top:1px solid var(--line); }
  .th-dlg { width:min(680px, 95vw); } .th-dlg .scroll { max-height:60svh; overflow:auto; } .th-dlg .cols { columns:2; column-gap:22px; } .th-dlg section { break-inside:avoid; margin-bottom:10px; }
  .th-dlg h5 { margin:4px 0; font-size:13px; } .th-row { display:flex; gap:8px; align-items:center; padding:2px 0; } .th-row .n { flex:1; } .th-row input[type=color], .th-foot input[type=color] { width:40px; height:26px; flex:none; padding:1px; }
  .th-dlg table { width:100%; border-collapse:collapse; } .th-dlg td, .th-dlg th { padding:3px 8px 3px 0; text-align:left; }
  @media (max-width:600px) { .th-dlg .cols { columns:1; } }`));

  const label = n => n in S.DEFAULTS ? T('hmie.theme.names.' + n) : n.replaceAll('_', ' ');
  const groups = () => {
    const own = Object.keys(S.own()).filter(n => !(n in S.DEFAULTS));
    return [...S.GROUPS.map(([g, c]) => [T('hmie.theme.groups.' + g), Object.keys(c)]), ...(own.length ? [[T('hmie.theme.groups.own'), own]] : [])];
  };
  const swatch = (v, name = 'span') => h(name, { class: 'th-sw' + (v ? '' : ' th-none'), style: v ? `background:${/^(@|#)/.test(v) ? S.css(v) : 'none'}` : undefined });

  let pop = null;
  function close() { pop?.box.remove(); pop = null; }
  addEventListener('pointerdown', ev => { if (pop && !pop.box.contains(ev.target) && !pop.anchor.contains(ev.target)) close(); });
  addEventListener('keydown', ev => { if (pop && ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); const a = pop.anchor; close(); a.focus(); } }, true);

  function pick(anchor, value, choose) {
    if (pop?.anchor === anchor) return close();
    close();
    const take = v => { close(); choose(v); };
    const fixed = h('input', { type: 'color', value: S.HEX.test(value || '') ? value : S.HEX.test(S.hex(value) || '') ? S.hex(value) : '#000000', onchange: () => take(fixed.value) });
    const box = h('div', { class: 'th-pop', role: 'dialog', 'aria-label': T('hmie.theme.title') },
      groups().flatMap(([title, names]) => [h('h5', {}, title), h('div', { class: 'g' }, names.map(n =>
        h('button', { type: 'button', class: value === '@' + n ? 'on' : '', title: `@${n}  ${S.hex('@' + n)}`, onclick: () => take('@' + n) }, swatch('@' + n), h('span', {}, label(n)))))]),
      h('div', { class: 'th-foot' }, fixed, h('span', { style: 'flex:1' }, T('hmie.theme.fixed')), h('button', { type: 'button', onclick: () => { close(); edit(); } }, T('hmie.theme.edit'))));
    (anchor.closest('dialog') || document.body).append(box);
    const r = anchor.getBoundingClientRect(), b = box.getBoundingClientRect();
    box.style.left = Math.max(4, Math.min(r.left, innerWidth - b.width - 4)) + 'px';
    box.style.top = Math.max(4, r.bottom + 4 + b.height > innerHeight ? Math.max(4, Math.min(r.top - b.height - 4, innerHeight - b.height - 4)) : r.bottom + 4) + 'px';
    pop = { box, anchor };
    (box.querySelector('.on') || box.querySelector('button')).focus();
  }

  function control(value, placeholder, commit) {
    const text = h('input', { value: value ?? '', placeholder: placeholder || T('hmie.default'), title: S.isRef(value) ? label(S.nameOf(value)) : '', style: 'flex:2' });
    const b = swatch(value || (/^[@#]/.test(placeholder || '') ? placeholder : ''), 'button');
    b.type = 'button'; b.title = T('hmie.theme.pick'); b.setAttribute('aria-label', b.title);
    const take = v => { text.value = v || ''; b.className = 'th-sw' + (v ? '' : ' th-none'); b.style.background = v ? S.css(v) : ''; commit(v || undefined); };
    b.onclick = () => pick(b, text.value.trim(), take);
    text.onchange = () => take(text.value.trim());
    return h('div', { class: 'pair' }, b, text);
  }

  function dialog(title, help, ...body) {
    const err = h('div', { class: 'err', role: 'alert' });
    const dlg = h('dialog', { class: 'th-dlg' }, h('strong', {}, title), h('div', { style: 'color:var(--muted);margin:4px 0 10px' }, help), ...body, err);
    dlg.addEventListener('close', () => dlg.remove());
    document.body.append(dlg); dlg.showModal(); body.at(-1).querySelector('button').focus();
    return { dlg, err };
  }
  const foot = (...b) => h('div', { style: 'display:flex;gap:8px;justify-content:flex-end;margin-top:10px' }, ...b);

  function edit() {
    const now = S.all(), list = h('div', { class: 'cols' });
    const row = (n, own) => {
      const c = h('input', { type: 'color', value: now[n], 'aria-label': label(n), onchange: () => { now[n] = c.value; back.hidden = own || c.value === S.DEFAULTS[n]; } });
      const back = h('button', { type: 'button', class: 'icon', title: T(own ? 'eng.delete' : 'hmie.theme.reset'), onclick: () => { if (own) { delete now[n]; fill(); } else { c.value = now[n] = S.DEFAULTS[n]; back.hidden = true; } } }, own ? '✕' : '↺');
      back.hidden = !own && now[n] === S.DEFAULTS[n];
      return h('div', { class: 'th-row' }, c, h('span', { class: 'n', title: '@' + n }, label(n)), back);
    };
    const name = h('input', { placeholder: T('hmie.theme.own_name'), maxlength: 30, style: 'flex:1' });
    const add = () => {
      const n = name.value.trim().toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '');
      if (!S.NAME.test(n) || n in now) { d.err.textContent = T('hmie.theme.bad_name'); return; }
      d.err.textContent = ''; now[n] = '#8a929a'; name.value = ''; fill();
    };
    const fill = () => list.replaceChildren(...S.GROUPS.map(([g, c]) => h('section', {}, h('h5', {}, T('hmie.theme.groups.' + g)), Object.keys(c).map(n => row(n)))),
      h('section', {}, h('h5', {}, T('hmie.theme.groups.own')), Object.keys(now).filter(n => !(n in S.DEFAULTS)).map(n => row(n, true)),
        h('div', { class: 'th-row' }, name, h('button', { type: 'button', onclick: add }, T('hmie.add')))));
    fill();
    const save = async () => {
      const changed = Object.fromEntries(Object.entries(now).filter(([n, c]) => c !== S.DEFAULTS[n]));
      const r = await fetch('/api/theme', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(changed) }).catch(e => ({ ok: false, text: async () => e.message }));
      if (!r.ok) { d.err.textContent = await r.text(); return; }
      S.set(changed); d.dlg.close(); toast(T('hmie.theme.saved'));
    };
    const d = dialog(T('hmie.theme.title'), T('hmie.theme.help'), h('div', { class: 'scroll' }, list),
      foot(h('button', { type: 'button', onclick: () => d.dlg.close() }, T('common.cancel')), h('button', { type: 'button', class: 'pri', onclick: save }, T('common.save'))));
  }

  function convert() {
    if (!doc) return;
    // Per fixed colour and per kind of use: white is a field or a text.
    const found = new Map();
    S.walk(doc, (v, key) => {
      if (S.isRef(v)) return;
      const use = key === 'stroke' ? 'stroke' : key === 'color' && !doc.states ? 'color' : 'fill', id = v.toLowerCase() + ' ' + use;
      const f = found.get(id) || { color: v.toLowerCase(), use, count: 0, to: S.suggest(v, key) || '' };
      f.count++; if (!f.to) f.to = S.suggest(v, key) || ''; found.set(id, f);
    });
    if (!found.size) { toast(T('hmie.theme.none_fixed')); return; }
    const rows = [...found.values()].sort((a, b) => b.count - a.count).map(f => {
      const to = swatch(f.to && '@' + f.to);
      const s = h('select', { 'aria-label': `${f.color} ${T('hmie.theme.use.' + f.use)}`, onchange: () => { f.to = s.value; to.className = 'th-sw' + (f.to ? '' : ' th-none'); to.style.background = f.to ? S.css('@' + f.to) : ''; } },
        h('option', { value: '' }, T('hmie.theme.keep')), groups().map(([g, names]) => h('optgroup', { label: g }, names.map(n => h('option', { value: n }, label(n))))));
      s.value = f.to;
      return h('tr', {}, h('td', {}, h('div', { class: 'th-row' }, swatch(f.color), h('code', {}, f.color))), h('td', {}, T('hmie.theme.use.' + f.use)), h('td', {}, f.count), h('td', {}, h('div', { class: 'th-row' }, to, s)));
    });
    const apply = () => {
      checkpoint(); let n = 0;
      S.walk(doc, (v, key, put) => {
        if (S.isRef(v)) return;
        const use = key === 'stroke' ? 'stroke' : key === 'color' && !doc.states ? 'color' : 'fill', to = found.get(v.toLowerCase() + ' ' + use)?.to;
        if (to) { put('@' + to); n++; }
      });
      if (!n) undo.pop();
      d.dlg.close(); if (kind === 'faceplate') renderFpEditor(); else { draw(); renderProps(); } updateState();
      toast(T('hmie.theme.converted', { count: n }));
    };
    const d = dialog(T('hmie.theme.convert'), T('hmie.theme.convert_help'),
      h('div', { class: 'scroll' }, h('table', {}, h('tr', {}, ...['fixed_col', 'use_col', 'count', 'becomes'].map(k => h('th', {}, T('hmie.theme.' + k)))), rows)),
      foot(h('button', { type: 'button', onclick: () => d.dlg.close() }, T('common.cancel')), h('button', { type: 'button', class: 'pri', onclick: apply }, T('hmie.theme.replace'))));
  }
  return { control, pick, edit, convert, swatch };
})();
