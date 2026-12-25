// The workspaces in the header (apps/skipper-runtime/web/workspaces.js), without a browser.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const web = path.join(__dirname, '../../apps/skipper-runtime/web');
const { WORKSPACES, withoutEngineering, itemsOf, find, allowed, start } = require(path.join(web, 'workspaces.js'));
const operator = { can_engineer: false, can_audit: false }, engineer = { can_engineer: true, can_audit: true };
const visible = (w, info, packages) => itemsOf(w).filter(i => allowed(w, i, info, packages)).map(i => i[0]);
const workspace = id => WORKSPACES.find(w => w.id === id);

test('every address belongs to one workspace', () => {
  const all = WORKSPACES.flatMap(w => itemsOf(w).flatMap(i => [i[0], ...i[2]?.also || []]));
  assert.equal(new Set(all).size, all.length);
  assert.equal(find('/trend', '#{"pens":[]}').w.id, 'analysis');
  assert.equal(find('/hmi/edit', '').item[0], '/ide');
  assert.equal(find('/', '#audit').w.id, 'analysis');
  assert.equal(find('/', ''), null);
});

test('every screen with a header has the bar and a workspace', () => {
  for (const f of fs.readdirSync(web).filter(f => f.endsWith('.html') && !['login.html', 'closed.html', 'server.html', 'station.html', 'help.html'].includes(f))) {
    const html = fs.readFileSync(path.join(web, f), 'utf8');
    assert.match(html, /<\/header>\n<script src="\/workspaces\.js"><\/script>/, f);
    const at = { 'hmi-edit.html': '/hmi/edit', 'hmi-layout.html': '/hmi/layout', 'index.html': '/' }[f] || '/' + f.replace('.html', '');
    assert.ok(find(at, '#live'), f + ' has no workspace');
  }
});

test('the names of workspaces and items are in both catalogues', () => {
  for (const lang of ['en', 'nl']) {
    const texts = JSON.parse(fs.readFileSync(path.join(web, `locales/${lang}.json`), 'utf8'));
    const has = k => assert.equal(typeof k.split('.').reduce((o, p) => o?.[p], texts), 'string', `${lang}: ${k}`);
    for (const w of WORKSPACES) {
      has('workspace.' + w.id); has(`workspace.${w.id}_about`);
      for (const i of itemsOf(w)) has(i[1]);
      for (const g of w.groups || []) has(g[0]);
    }
  }
});

test('an operator does not get the screens of an engineer', () => {
  assert.deepEqual(visible(workspace('analysis'), operator), ['/trend', '/batches', '/events', '/screenshots']);
  assert.deepEqual(visible(workspace('engineering'), operator), []);
  assert.deepEqual(visible(workspace('engineering'), operator, true), ['/packages']);
  assert.deepEqual(visible(workspace('administration'), operator), ['/dashboard', '/system', '/environments']);
  for (const w of WORKSPACES) assert.equal(visible(w, engineer).length, itemsOf(w).length);
});

test('the start is the last workspace, if the user may be there', () => {
  assert.equal(start('engineering', engineer), '/ide');
  assert.equal(start('engineering', operator), '/hmi');
  assert.equal(start('analysis', operator), '/trend');
  assert.equal(start(null, engineer), '/hmi');
});

test('a screen server without engineering shows nothing of it', () => {
  const left = withoutEngineering(WORKSPACES), at = left.flatMap(w => itemsOf(w).map(i => i[0]));
  assert.deepEqual(left.map(w => w.id), ['operation', 'analysis', 'recipes', 'administration']);
  assert.ok(!at.includes('/nodes') && at.includes('/environments') && at.includes('/users'));
  assert.deepEqual(left[0].items.find(i => i[0] === '/#objects')[2].also, ['/#live']);
  assert.equal(find('/nodes', '').w.id, 'administration', 'the list itself is not changed');
});

test('every screen has a page in the help', () => {
  const help = path.join(__dirname, '../../docs/help/en');
  const screens = fs.readdirSync(help).flatMap(f => /<!-- screens:([^>]*)-->/.exec(fs.readFileSync(path.join(help, f), 'utf8'))?.[1].trim().split(/\s+/) || []);
  assert.equal(new Set(screens).size, screens.length, 'a screen has more than one page');
  for (const w of WORKSPACES) for (const i of itemsOf(w)) for (const at of [i[0], ...i[2]?.also || []]) assert.ok(screens.includes(at), at + ' has no page in docs/help/en');
});
