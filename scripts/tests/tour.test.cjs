// The steps of the tour (apps/skipper-runtime/web/tour-steps.js), without a browser.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const web = path.join(__dirname, '../../apps/skipper-runtime/web');
const { TOURS, general, of } = require(path.join(web, 'tour-steps.js'));
const { WORKSPACES, itemsOf } = require(path.join(web, 'workspaces.js'));
const read = f => fs.readFileSync(path.join(web, f), 'utf8');

test('every screen has a tour', () => {
  for (const w of WORKSPACES) for (const i of itemsOf(w)) for (const at of [i[0], ...i[2]?.also || []]) {
    const [p, hash] = at.split('#');
    assert.ok(of(p, hash ? '#' + hash : ''), at + ' has no steps in tour-steps.js');
  }
  assert.equal(new Set(TOURS.map(t => t.id)).size, TOURS.length);
  assert.equal(general.screen, undefined);
});

test('every step has its texts, and no text is left over', () => {
  for (const lang of ['en', 'nl']) {
    const texts = JSON.parse(read(`locales/${lang}.json`));
    const text = k => k.split('.').reduce((o, p) => o?.[p], texts);
    for (const t of TOURS) {
      if (t.name) assert.equal(typeof text(t.name), 'string', `${lang}: ${t.name}`);
      assert.deepEqual(Object.keys(texts.tour.on[t.id] || {}).sort(), t.steps.map(s => s[0]).sort(), `${lang}: ${t.id}`);
      for (const [step] of t.steps) for (const k of ['title', 'text']) assert.ok(text(`tour.on.${t.id}.${step}.${k}`), `${lang}: ${t.id}.${step}.${k}`);
    }
    assert.deepEqual(Object.keys(texts.tour.on).sort(), TOURS.map(t => t.id).sort());
  }
});

test('what a step points at is still in the screen', () => {
  // Every id, class and data attribute of a selector is a word somewhere in the page or, for
  // what a script adds, in one of the scripts.
  const scripts = fs.readdirSync(web).filter(f => f.endsWith('.js') && !f.startsWith('tour')).map(read).join('\n');
  const page = t => ({ '/': 'index.html', '/hmi/edit': 'hmi-edit.html', '/hmi/layout': 'hmi-layout.html' })[t.screen.split('#')[0]] || t.screen.slice(1) + '.html';
  for (const t of TOURS) {
    const source = t.screen ? read(page(t)) : read('station.html') + read('hmi.html') + scripts;
    for (const [step, selectors] of t.steps) for (const s of selectors) {
      for (const [, id] of s.matchAll(/#([a-z][\w-]*)/gi)) assert.ok(source.includes(`id="${id}"`) || scripts.includes(`'${id}'`) || scripts.includes(`id="${id}"`), `${t.id}.${step}: #${id}`);
      for (const [, name] of s.matchAll(/\.([a-z][\w-]*)/gi)) assert.ok(new RegExp(`[\\s"'.]${name}[\\s"'.]`).test(source) || new RegExp(`[\\s"'.]${name}[\\s"'.]`).test(scripts) || name.startsWith('hmi-'), `${t.id}.${step}: .${name}`);
      for (const [attr] of s.matchAll(/data-[a-z]+="[^"]*"/g)) assert.ok(source.includes(attr), `${t.id}.${step}: ${attr}`);
    }
  }
});
