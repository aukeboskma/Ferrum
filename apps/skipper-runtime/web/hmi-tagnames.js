// Operator screen: "Tags" button that shows the object or tag name on every element of the
// display, e.g. to say on the phone which valve you mean. Click a name to copy it.
// Remembered per browser. Shortcut: Alt+T. Loaded after hmi.html's own script; wraps draw().
'use strict';
(() => {
  const KEY = 'skipper.hmi.tagnames';
  let on = localStorage.getItem(KEY) === '1';
  document.head.append(Object.assign(document.createElement('style'), { textContent: `
    .tagname rect { fill:#1d2733; fill-opacity:.88; stroke:#fff; stroke-opacity:.6; stroke-width:.6; }
    .tagname text { fill:#fff; font:600 11px ui-monospace, Consolas, monospace; dominant-baseline:central; }
    .tagname { cursor:copy; }
    .tagname:hover rect { fill:#2f6fd0; fill-opacity:1; }
    .zoom button.on { background:var(--accent-fill, var(--accent)); border-color:var(--accent-fill, var(--accent)); color:#fff; }
  ` }));

  const btn = document.createElement('button');
  btn.id = 'z-tags'; btn.textContent = 'Tags';
  // data-i18n: the texts are loaded after this script runs.
  btn.dataset.i18n = 'hmi.tagnames.button'; btn.dataset.i18nTitle = 'hmi.tagnames.tip';
  $('#z-out').before(btn);

  const NS = 'http://www.w3.org/2000/svg';
  const mk = (n, a) => { const x = document.createElementNS(NS, n); for (const k in a) x.setAttribute(k, a[k]); return x; };
  function nameOf(e) { return e.object || e.tag || e.action?.object || e.action?.tag || ''; }

  function paint() {
    const svg = $('#svg');
    svg.querySelector(':scope > g.tagnames')?.remove();
    btn.classList.toggle('on', on);
    if (!on || !doc) return;
    const g = mk('g', { class: 'tagnames' });
    const seen = new Set();
    for (const e of doc.elements) {
      const n = nameOf(e);
      if (!n || n.includes('{') || !ctx.layerVisible(doc.layers.find(l => l.id === e.layer) || {})) continue;
      const b = H.bbox(e), key = `${n}@${Math.round(b.x)},${Math.round(b.y)}`;
      if (seen.has(key)) continue; seen.add(key);
      const w = n.length * 6.8 + 8, x = b.x, y = Math.max(0, b.y - 15);
      const t = mk('g', { class: 'tagname', transform: `translate(${x} ${y})` });
      const title = mk('title', {}); title.textContent = T('hmi.tagnames.copy', { name: n });
      t.append(title, mk('rect', { width: w, height: 14, rx: 3 }), Object.assign(mk('text', { x: 4, y: 7 }), { textContent: n }));
      t.addEventListener('click', ev => {
        ev.stopPropagation();
        navigator.clipboard?.writeText(n).then(() => toast(T('hmi.tagnames.copied', { name: n })), () => toast(n));
      });
      t.addEventListener('pointerdown', ev => ev.stopPropagation());
      g.append(t);
    }
    svg.append(g);
  }
  function toggle() { on = !on; localStorage.setItem(KEY, on ? '1' : '0'); paint(); }
  btn.onclick = toggle;
  addEventListener('keydown', ev => { if (ev.altKey && !ev.ctrlKey && ev.key.toLowerCase() === 't' && !ev.target.closest?.('input, textarea, select')) { ev.preventDefault(); toggle(); } });

  const origDraw = window.draw;
  window.draw = function (...a) { const r = origDraw.apply(this, a); paint(); return r; };
  // Layer switches redraw only their layer; repaint so hidden layers lose their names.
  $('#layers')?.addEventListener('change', () => setTimeout(paint, 0));
})();
