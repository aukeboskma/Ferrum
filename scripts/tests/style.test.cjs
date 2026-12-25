// The rules of docs/ui-style.md that a machine can check, for every screen.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const web = path.join(__dirname, '../../apps/skipper-runtime/web');
const read = f => fs.readFileSync(path.join(web, f), 'utf8');
const files = fs.readdirSync(web).filter(f => /\.(html|js|css)$/.test(f));
const pages = files.filter(f => f.endsWith('.html'));
/** Every line of the screens with `wrong` in it, as file:line. */
const found = (wrong, but = () => false) => files.flatMap(f => read(f).split('\n')
  .flatMap((l, i) => wrong.test(l) && !but(f, l) ? [`${f}:${i + 1}`] : []));

const shared = read('style.css');
const tokens = css => [...css.matchAll(/(--[a-z-]+):/g)].map(m => m[1]);
const block = start => shared.slice(shared.indexOf(start)).split('}')[0];

test('every page loads the shared style before its own', () => {
  for (const f of pages) assert.match(read(f), /<link rel="stylesheet" href="\/style\.css">\n<style>/, f);
});

test('no page has its own version of a shared colour', () => {
  const names = tokens(block(':root {'));
  assert.ok(names.length > 10);
  for (const f of pages) {
    const css = read(f).split('</style>')[0];
    assert.deepEqual(tokens(css).filter(t => names.includes(t)), [], f);
  }
});

test('a colour for light has one for dark, and one for on a display', () => {
  const light = tokens(block(':root {')).filter(t => t !== '--mono');
  assert.deepEqual(tokens(block('  :root {')), light);
  assert.deepEqual(tokens(block('.on-display {')), light.filter(t => t !== '--sim'));
});

test('text is 12px or more', () => {
  // hmi-tagnames.js: labels in the drawing itself, they scale with it.
  assert.deepEqual(found(/font(-size)?: ?([a-z0-9]+ )?([0-9]|1[01])(\.\d+)?px/, f => f === 'hmi-tagnames.js'), []);
});

test('the focus ring stays', () => {
  // The script editor puts it around the whole editor, the help on what you jump to.
  assert.deepEqual(found(/outline: ?(none|0)\b/, (f, l) => f === 'script-editor.js' || l.includes('tabindex="-1"')), []);
});

test('full height in svh, shadows in the shared tint, one font for code', () => {
  assert.deepEqual(found(/100vh\b/), []);
  assert.deepEqual(found(/box-shadow:[^;}]*rgba?\(0, ?0, ?0/), []);
  assert.deepEqual(found(/ui-monospace|font-family: ?monospace/, f => f === 'style.css'), []);
});
