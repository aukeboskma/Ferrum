// The tab "Visuals" of a template or object in the development environment: its own
// visuals and those it inherits, with a small picture. Loaded by ide-frame.js.
'use strict';
(() => {
  const el = (tag, props, ...kids) => { const n = Object.assign(document.createElement(tag), props); n.append(...kids); return n; };
  document.head.append(el('style', { textContent: `
    .vis-grid { display:grid; grid-template-columns:repeat(auto-fill, minmax(210px, 1fr)); gap:12px; margin:8px 0 18px; }
    .vis { border:1px solid var(--line); border-radius:8px; overflow:hidden; background:var(--bg); display:flex; flex-direction:column; }
    .vis .pic { height:130px; background:#bfc4c9; display:flex; align-items:center; justify-content:center; cursor:pointer; overflow:hidden; border:0; padding:6px; width:100%; }
    .vis .pic svg { max-width:100%; max-height:100%; width:100%; height:100%; }
    .vis .txt { padding:7px 9px; display:flex; gap:6px; align-items:center; flex-wrap:wrap; } .vis b { flex:1 0 100%; overflow:hidden; text-overflow:ellipsis; }
    .vis.off { opacity:.55; } .vis-new { display:flex; gap:6px; flex-wrap:wrap; }` }));
  const script = src => new Promise((ok, no) => document.head.append(el('script', { src, async: false, onload: ok, onerror: no })));
  let ready = null, H = null;
  const drawing = () => ready ||= (async () => { for (const s of ['render', 'pipes', 'symbols', 'symbols-pm', 'valve']) await script(`/hmi/${s}.js`); H = window.SkipperHMI; })();
  const kindName = k => T('ide.kind_one.' + k);

  // A faceplate as a sketch: its tabs and the labels of its controls.
  function sketch(fp) {
    const s = (n, a, text) => { const x = document.createElementNS('http://www.w3.org/2000/svg', n); for (const k in a) x.setAttribute(k, a[k]); if (text !== undefined) x.textContent = text; return x; };
    const svg = s('svg', { viewBox: '0 0 200 170' });
    svg.append(s('rect', { x: 1, y: 1, width: 198, height: 168, rx: 5, fill: '#fff', stroke: '#66707a' }), s('rect', { x: 1, y: 1, width: 198, height: 22, rx: 5, fill: '#39424c' }), s('text', { x: 9, y: 16, fill: '#fff', 'font-size': 11 }, H.L(fp, 'title') || '{object}'));
    let y = 38; const secs = fp.sections || [];
    if (fp.tabs && secs.length > 1) { let x = 6; for (const c of secs) { const t = H.L(c, 'title') || '·', w = t.length * 5 + 10; if (x + w > 196) break; svg.append(s('rect', { x, y: 27, width: w, height: 15, rx: 2, fill: x === 6 ? '#dde6f5' : '#eef0f2' }), s('text', { x: x + 5, y: 38, 'font-size': 9, fill: '#1d2329' }, t)); x += w + 3; } y = 57; }
    for (const sec of fp.tabs ? secs.slice(0, 1) : secs) for (const c of sec.controls || []) {
      if (y > 160) break;
      svg.append(s('text', { x: 9, y, 'font-size': 10, fill: '#444' }, (H.L(c, 'label') || H.L(c, 'text') || c.attr || c.type).slice(0, 20)), s('rect', { x: 120, y: y - 9, width: 70, height: 12, rx: 2, fill: c.type === 'buttons' || c.type === 'phase' ? '#8fb0e8' : '#e8ebee' }));
      y += 17;
    }
    return svg;
  }
  function picture(kind, doc, lib) {
    if (kind === 'faceplate') return sketch(doc);
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    if (kind === 'symbol') H.renderSymbolPreview(svg, doc, 0);
    else H.renderDisplay(svg, doc, { editor: true, lib, value: () => null, tags: new Map(), objects: new Map() });
    return svg;
  }

  // `templates`: own template first, then the ones it is derived from.
  async function fill(box, templates, own, tell) {
    const doc = (kind, name) => fetch(`/api/hmi/doc?kind=${kind}&name=${encodeURIComponent(name)}&version=latest`).then(r => r.json()).then(r => r.doc);
    const [list, lib] = await Promise.all([api('/api/hmi/list'), api('/api/hmi/library?drafts=1'), drawing()]);
    const groups = templates.map(t => [t, list.docs.filter(d => (d.templates || []).includes(t))]);
    // The faceplate that opens: the nearest one, and an own one before a standard one.
    let used = null; const standard = [];
    for (const [t, docs] of groups) {
      const own1 = docs.find(d => d.kind === 'faceplate'), std = Object.entries(H.BUILTIN_FACEPLATES).find(([, f]) => (f.appliesTo || []).includes(t));
      if (std) standard.push([t, std]);
      used ||= own1 ? 'faceplate/' + own1.name : std ? 'standard/' + std[0] : null;
    }
    const card = (kind, name, key, load, from) => {
      const pic = el('button', { type: 'button', className: 'pic', title: T('ide.open') });
      const text = el('div', { className: 'txt' }, el('b', { textContent: name, title: name }), el('span', { className: 'pill', textContent: kindName(kind) }));
      if (kind === 'faceplate') text.append(el('span', { className: 'pill' + (key === used ? ' new' : ''), textContent: T(key === used ? 'ide.visuals.used' : 'ide.visuals.replaced') }));
      const open = () => tell('open', { kind, name });
      if (!key.startsWith('standard/')) pic.onclick = open; else { pic.style.cursor = 'default'; pic.title = ''; }
      if (own && from !== templates[0] || own && key.startsWith('standard/')) text.append(el('button', { type: 'button', className: 'btn small sec', textContent: T('ide.visuals.variant'), title: T('ide.visuals.variant_tip', { name: templates[0] }), onclick: async () => tell('variant', { kind, name, template: templates[0], doc: await load() }) }));
      load().then(d => pic.append(picture(kind, d, lib))).catch(() => { pic.textContent = '–'; });
      return el('div', { className: 'vis' + (kind === 'faceplate' && key !== used ? ' off' : '') }, pic, text);
    };
    const out = [];
    if (own) out.push(el('div', { className: 'vis-new' }, ...['faceplate', 'display', 'symbol'].map(kind => el('button', { type: 'button', className: 'btn small sec', textContent: '+ ' + kindName(kind), onclick: () => tell('new-visual', { kind, template: templates[0] }) }))));
    for (const [t, docs] of groups) {
      const cards = docs.map(d => card(d.kind, d.name, `${d.kind}/${d.name}`, () => doc(d.kind, d.name), t));
      for (const [st, [n, f]] of standard) if (st === t) cards.push(card('faceplate', n, 'standard/' + n, async () => { const c = JSON.parse(JSON.stringify(f)); delete c.builtin; return c; }, t));
      if (!cards.length && !(own && t === templates[0])) continue;
      out.push(el('h3', { textContent: own && t === templates[0] ? T('ide.visuals.own') : T('ide.visuals.from', { name: t }) }),
        cards.length ? el('div', { className: 'vis-grid' }, ...cards) : el('p', { className: 'muted', textContent: T('ide.visuals.none') }));
    }
    if (!out.length) out.push(el('p', { className: 'muted', textContent: T('ide.visuals.none') }));
    box.replaceChildren(...out);
  }
  window.IdeVisuals = { fill };
})();
