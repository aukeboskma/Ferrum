// The menu of the operator screens (apps/skipper-runtime/web/hmi-menu.js), without a browser.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const src = fs.readFileSync(path.join(__dirname, '../../apps/skipper-runtime/web/hmi-menu.js'), 'utf8');
const document = { head: { append() {} }, createElement: () => ({}) };
const sandbox = { window: {}, document };
vm.runInNewContext(src, sandbox);
const M = sandbox.window.SkipperMenu.logic;
const plain = v => JSON.parse(JSON.stringify(v));

const items = [
  { id: 'a', text: 'Area 1', items: [
    { id: 'b', text: 'Line 1', target: 'Line1', items: [
      { id: 'c', text: 'Step 1', target: 'Step1' },
      { id: 'd', text: 'Step 2', target: 'Step2', objects: ['U200'] }] },
    { id: 'e', text: 'Line 2', target: 'Line2' }] },
  { id: 'f', text: 'Service', items: [{ id: 'g', text: 'System', target: 'Sys', for: 'engineer' }] },
  { id: 'h', text: 'Alarms', target: '/alarms' },
  { id: 'i', text: 'History', target: '/alarms?view=history' },
];
const area = new Map([['Line1', 'A1'], ['Step1', 'A1'], ['Step2', 'A1'], ['Line2', 'A1'], ['Loose', 'A1'], ['Sys', ''], ['Other', 'A9']]);
const own = M.cover(items, area);
const all = () => true;

test('finds the button of what is open', () => {
  assert.deepEqual(plain(M.locate(items, own, { display: 'Step2' })), [0, 0, 1]);
  assert.deepEqual(plain(M.locate(items, own, { display: 'Line1' })), [0, 0]);
  assert.deepEqual(plain(M.locate(items, own, { page: '/alarms?view=history' })), [3]);
  assert.deepEqual(plain(M.locate(items, own, { page: '/alarms?object=TA100100' })), [2]);
  assert.equal(M.locate(items, own, { page: '/trend' }), null);
  assert.equal(M.depth(items), 3);
});

test('a display without a button counts for the buttons of its process area', () => {
  assert.deepEqual(plain(M.locate(items, own, { display: 'Loose' })), [0]);
  assert.equal(M.locate(items, own, { display: 'Other' }), null);
});

test('a group opens where the operator was last, else its first button', () => {
  const last = new Map([['0', [0, 0, 1]]]);
  assert.deepEqual(plain(M.choose(items, [0], null, new Map(), all)), [0, 0]);
  assert.deepEqual(plain(M.choose(items, [0], [2], last, all)), [0, 0, 1]);
  assert.deepEqual(plain(M.choose(items, [0], [0, 0, 1], last, all)), [0, 0], 'already in it: to the top of the group');
  assert.deepEqual(plain(M.choose(items, [0, 0], [0, 1], new Map([['0.0', [0, 0, 1]]]), all)), [0, 0, 1]);
});

test('a group without an allowed button opens nothing', () => {
  assert.equal(M.choose(items, [1], null, new Map(), it => it.for !== 'engineer'), null);
  assert.deepEqual(plain(M.choose(items, [1], null, new Map(), all)), [1, 0]);
  const inner = [{ id: 'a', items: [{ id: 'b', for: 'engineer', items: [{ id: 'c', target: 'X' }] }] }];
  assert.equal(M.choose(inner, [0], null, new Map(), it => it.for !== 'engineer'), null, 'a locked group hides what is below it');
});

test('alarms and held units count for all buttons above them', () => {
  const objects = { Line1: ['TA100100'], Step1: ['TA100200'], Loose: ['TA100300'] };
  const alarms = { TA100100: [{ priority: 500, phase: 'active_acked' }], TA100200: [{ priority: 100, phase: 'active_unacked' }], TA100300: [{ priority: 50, phase: 'active_acked' }] };
  const m = M.marks(items, own, n => objects[n] || [], o => alarms[o] || [], o => o === 'U200');
  assert.deepEqual(plain(m.get('0.0.0')), { prio: 100, unacked: true, held: [] });
  assert.deepEqual(plain(m.get('0.0.1')), { prio: 0, unacked: false, held: ['U200'] });
  assert.deepEqual(plain(m.get('0.0')), { prio: 100, unacked: true, held: ['U200'] });
  assert.deepEqual(plain(m.get('0')), { prio: 50, unacked: true, held: ['U200'] });
  assert.deepEqual(plain(m.get('0.1')), { prio: 0, unacked: false, held: [] });
  assert.deepEqual(plain(m.get('2')), { prio: 0, unacked: false, held: [] });
});
