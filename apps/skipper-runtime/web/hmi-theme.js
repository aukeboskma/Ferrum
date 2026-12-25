// Theme colours of the process displays: window.SkipperTheme. Load before hmi-render.js.
//
// Every meaning has one colour, and a display refers to it by name: '@active' instead of a
// green of its own. The names and defaults are below; what an engineer changed or added
// comes from the server (see src/theme.rs). A colour is a CSS variable (--hmi-active), so a
// change shows at once on every open display without drawing it again.
(root => {
  'use strict';
  const GROUPS = [
    ['states', { active: '#52a56d', requested: '#c2dfca', inactive: '#f7f8f9', paused: '#6b86b0', fault: '#d4202a', manual: '#2f6fb5', bad: '#c040c0' }],
    ['surfaces', { background: '#d9dde0', sheet: '#e8eaec', field: '#f5f6f7', border: '#aab1b7' }],
    ['equipment', { equipment: '#dfe2e5', shade: '#b3bac0', level: '#8f99a3', line: '#444b53', text: '#1d2329', muted: '#4d5761' }],
    ['media', { product: '#357884', product_done: '#3f649c', cip: '#8f5f93', water: '#5b84bd', hot_water: '#a86a35', steam: '#7f8890', signal: '#5c6670' }],
  ];
  const DEFAULTS = Object.assign({}, ...GROUPS.map(g => g[1]));
  const NAME = /^[a-z][a-z0-9_]{0,29}$/, REF = /^@([a-z][a-z0-9_]{0,29})$/, HEX = /^#[0-9a-f]{6}$/i;
  let own = {}, sheet = null;

  const isRef = v => REF.test(v || '');
  const nameOf = v => (REF.exec(v || '') || [])[1];
  const all = () => ({ ...DEFAULTS, ...own });
  // A name that is not in the theme (any more) shows in the colour of bad quality.
  const hex = v => isRef(v) ? all()[nameOf(v)] || all().bad : v;
  const css = v => isRef(v) ? `var(--hmi-${nameOf(v)}, var(--hmi-bad))` : v;

  const rgb = c => [1, 3, 5].map(i => parseInt(c.slice(i, i + 2), 16));
  const light = c => { const [r, g, b] = rgb(c).map(x => (x /= 255) <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  // Black or white text, whichever is easier to read on the colour.
  const ink = v => { const c = hex(v); return !HEX.test(c || '') || 1.05 / (light(c) + 0.05) >= (light(c) + 0.05) / 0.05 ? '#ffffff' : '#000000'; };

  // The theme colour for a fixed colour in an existing display, or undefined. `key` is the
  // property it is in: white is a field as a fill, but not as the colour of a text.
  const KNOWN = {
    '#d4202a': 'fault', '#c040c0': 'bad', '#2f6fb5': 'manual', '#ff00ff': 'cip', '#7f7fff': 'water', '#2f7d8c': 'product', '#2b5fa8': 'product_done',
    '#b5651d': 'hot_water', '#8a929a': 'steam', '#4a5058': 'line', '#46525f': 'muted', '#5c6670': 'muted', '#9aa3ad': 'border', '#c4c9ce': 'border',
    '#d6d9dc': 'background', '#eef0f2': 'background', '#f8f9fa': 'sheet', '#eceef0': 'equipment', '#e6e6e6': 'equipment', '#b8bec4': 'shade',
  };
  function suggest(color, key) {
    const c = String(color).toLowerCase();
    if (!HEX.test(c)) return undefined;
    if (['#ffffff', '#f4f5f6', '#f2f3f4'].includes(c)) return ['fill', 'bg', 'background', 'labelBg'].includes(key) ? 'field' : undefined;
    if (['#000000', '#1d2329', '#30353b'].includes(c)) return key === 'stroke' ? 'line' : key === 'color' ? 'text' : undefined;
    if (KNOWN[c]) return KNOWN[c];
    const [r, g, b] = rgb(c), max = Math.max(r, g, b), min = Math.min(r, g, b);
    // Every green means the same.
    if (g === max && g - Math.max(r, b) > 20 && (max - min) / max > 0.08) return min > 170 ? 'requested' : 'active';
    return undefined;
  }
  // Calls fn(value, key, put) for every colour in a document, fixed or from the theme.
  function walk(o, fn, key = '') {
    for (const [k, v] of Object.entries(o || {})) {
      const name = Array.isArray(o) ? key : k;
      if (v && typeof v === 'object') walk(v, fn, name);
      else if (typeof v === 'string' && (HEX.test(v) || isRef(v)) && !/^(text|title|description|name|value|nl|en)$/.test(name)) fn(v, name, x => { o[k] = x; });
    }
  }

  function set(colors) {
    own = Object.fromEntries(Object.entries(colors || {}).filter(([n, c]) => NAME.test(n) && HEX.test(c)));
    if (!root.document) return;
    if (!sheet) { sheet = document.createElement('style'); document.head.append(sheet); }
    sheet.textContent = `:root { ${Object.entries(all()).map(([n, c]) => `--hmi-${n}:${c};`).join(' ')} }`;
  }

  const api = { GROUPS, DEFAULTS, NAME, HEX, isRef, nameOf, all, own: () => ({ ...own }), hex, css, ink, suggest, walk, set };
  if (typeof module !== 'undefined') module.exports = api;
  else root.SkipperTheme = api;
})(typeof window !== 'undefined' ? window : globalThis);
