// The theme colours of the process displays (web/hmi-theme.js), without a browser.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const web = path.join(__dirname, '../../apps/skipper-runtime/web');
const S = require(path.join(web, 'hmi-theme.js'));

test('a name gives a CSS variable, a fixed colour stays', () => {
  assert.equal(S.css('@active'), 'var(--hmi-active, var(--hmi-bad))');
  assert.equal(S.css('#123456'), '#123456');
  assert.equal(S.css('none'), 'none');
  assert.equal(S.css(5), 5);
});

test('own colours replace and add, wrong ones are left out', () => {
  S.set({ active: '#00aa00', milk: '#ffeecc', 'x;}': '#000000', line: 'red' });
  assert.equal(S.hex('@active'), '#00aa00');
  assert.equal(S.hex('@milk'), '#ffeecc');
  assert.equal(S.hex('@line'), S.DEFAULTS.line);
  assert.equal(S.hex('@gone'), S.DEFAULTS.bad);
  S.set({});
  assert.equal(S.hex('@active'), S.DEFAULTS.active);
});

test('every green in use so far becomes one of two', () => {
  for (const c of ['#00ff00', '#5cb85c', '#3f9a3f', '#2f8f3f', '#1f7a3d']) assert.equal(S.suggest(c, 'fill'), 'active', c);
  for (const c of ['#cfe8cf']) assert.equal(S.suggest(c, 'fill'), 'requested', c);
  for (const c of ['#e8780c', '#e6c700', '#123456', '@active']) assert.equal(S.suggest(c, 'fill'), undefined, c);
});

test('white is a field as a fill, not as a text', () => {
  assert.equal(S.suggest('#ffffff', 'fill'), 'field');
  assert.equal(S.suggest('#ffffff', 'color'), undefined);
});

test('walk finds colours, not texts', () => {
  const doc = { background: '#ffffff', title: '#ffffff', elements: [{ fill: '@active', text: '#5cb85c', anim: [{ rules: [{ color: '#5cb85c' }] }] }] };
  const seen = [];
  S.walk(doc, (v, key, put) => { seen.push([v, key]); if (v === '#5cb85c') put('@active'); });
  assert.deepEqual(seen, [['#ffffff', 'background'], ['@active', 'fill'], ['#5cb85c', 'color']]);
  assert.equal(doc.elements[0].anim[0].rules[0].color, '@active');
  assert.equal(doc.elements[0].text, '#5cb85c');
});

test('every name used in the code and the demo exists, and has a text', () => {
  const files = fs.readdirSync(web).filter(f => /^hmi.*\.(js|html)$/.test(f)).map(f => path.join(web, f));
  files.push(path.join(__dirname, '../../deploy/examples/demo-plant/demo-displays.json'));
  for (const f of files) {
    const s = fs.readFileSync(f, 'utf8');
    for (const [, n] of s.matchAll(/["']@([a-z_]+)["']/g)) assert.ok(n in S.DEFAULTS, `${f}: @${n}`);
    for (const [, n] of s.matchAll(/var\(--hmi-([a-z_]+)[,)]/g)) assert.ok(n in S.DEFAULTS, `${f}: --hmi-${n}`);
  }
  for (const l of ['en', 'nl']) {
    const t = JSON.parse(fs.readFileSync(path.join(web, `locales/${l}.json`), 'utf8')).hmie.theme;
    assert.deepEqual(Object.keys(t.names), Object.keys(S.DEFAULTS));
  }
});

test('text and lines are readable on the surfaces', () => {
  const lum = c => { const [r, g, b] = [1, 3, 5].map(i => parseInt(c.slice(i, i + 2), 16) / 255).map(x => x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  const D = S.DEFAULTS;
  for (const on of ['background', 'sheet', 'field', 'equipment']) {
    for (const t of ['text', 'muted']) assert.ok(ratio(D[t], D[on]) >= 4.5, `${t} on ${on}`);
  }
  for (const p of ['product', 'product_done', 'cip', 'water', 'hot_water', 'steam', 'signal']) assert.ok(ratio(D[p], D.sheet) >= 2.8, p);
  for (const c of ['active', 'fault', 'paused']) assert.ok(ratio(S.ink('@' + c), D[c]) >= 4.5, 'text on ' + c);
});
