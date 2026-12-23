// Tags that process displays follow (apps/skipper-runtime/web/hmi-live.js).
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const file = path.join(__dirname, '../../apps/skipper-runtime/web/hmi-live.js');
const { Selections } = require(file);
const settle = () => new Promise(r => queueMicrotask(r));
const plain = x => JSON.parse(JSON.stringify(x));

test('display and two faceplates share tags, closing removes only its references', async () => {
  const sent = [], s = new Selections(tags => sent.push(tags));
  const d = s.owner('display', ['Tank.Level']), a = s.owner('fp1');
  a.read('Tank.Level'); a.read('Tank.SP');
  const b = s.owner('fp2', ['Pump.Running']);
  await settle();
  assert.deepEqual(sent.at(-1), ['Pump.Running', 'Tank.Level', 'Tank.SP']);
  a.release(); await settle();
  assert.deepEqual(sent.at(-1), ['Pump.Running', 'Tank.Level']);
  d.release(); b.release(); await settle();
  assert.deepEqual(sent.at(-1), []);
});

test('navigation replaces dependencies; a stale renderer cannot add old tags', async () => {
  const s = new Selections(() => {}), old = s.owner('canvas', ['Old.PV']);
  s.owner('canvas', ['New.PV']);
  old.read('Old.Hidden'); old.release();
  assert.deepEqual(s.tags(), ['New.PV']);
  await settle();
});

test('conditional reads are collected in one selection', async () => {
  let calls = 0;
  const s = new Selections(() => calls++), o = s.owner('popup');
  o.read('Route.A'); o.read('Route.B'); o.read('Route.A');
  await settle();
  assert.equal(calls, 1);
  assert.deepEqual(s.tags(), ['Route.A', 'Route.B']);
});

/** hmi-live.js in a page with a small renderer and a WebSocket under our control. */
function page() {
  const sockets = [], timers = [];
  class WS {
    constructor(url) { this.url = url; this.readyState = 0; this.sent = []; sockets.push(this); }
    send(s) { this.sent.push(JSON.parse(s)); }
    open() { this.readyState = 1; this.onopen(); }
    receive(m) { this.onmessage({ data: JSON.stringify(m) }); }
  }
  const H = {
    depsOf: e => new Set(e.tag ? [e.tag] : []),
    faceplateFor: () => [],
    renderDisplay: (node, doc, ctx) => { for (const e of doc.elements) if (e.read) ctx.value(e.read); return {}; },
    renderFaceplate: (node, fp, obj, ctx) => {
      ctx.value(obj + '.PV');
      if (fp.synoptic) H.renderDisplay({}, fp.synoptic, Object.assign({}, ctx));
      return { destroy: () => { H.destroyed = true; } };
    },
  };
  const context = { window: { SkipperHMI: H }, WebSocket: WS, location: { protocol: 'http:', host: 'test' }, queueMicrotask, setTimeout: fn => timers.push(fn), console };
  vm.runInNewContext(fs.readFileSync(file, 'utf8'), context);
  return { H, sockets, timers };
}
const ctx = { value: () => null };

test('the whole selection is sent again after a reconnect, old revisions are ignored', async () => {
  const { H, sockets, timers } = page(), messages = [];
  H.renderDisplay({}, { elements: [{ tag: 'T.PV', read: 'P.State' }] }, ctx);
  H.live.connect(m => messages.push(m), () => {});
  sockets[0].open(); await settle();
  assert.deepEqual(plain(sockets[0].sent[0]), { tags: ['P.State', 'T.PV'], revision: 1 });
  sockets[0].receive({ revision: 0, snapshot: [{ tag: 'Wrong' }] });
  assert.equal(messages.length, 0);
  sockets[0].receive({ revision: 1, snapshot: [{ tag: 'T.PV' }] });
  assert.equal(messages.length, 1);
  sockets[0].onclose(); timers.shift()();
  sockets[1].open(); await settle();
  assert.equal(sockets[1].sent[0].tags.length, 2);
  assert.equal(sockets[1].sent[0].revision, 1);
});

test('a synoptic in a faceplate is let go together with the faceplate', async () => {
  const { H, sockets } = page();
  H.live.connect(() => {}, () => {});
  sockets[0].open();
  const view = H.renderFaceplate({}, { synoptic: { elements: [{ tag: 'Valve.Open' }] } }, 'Tank', ctx);
  await settle();
  assert.deepEqual(plain(sockets[0].sent.at(-1).tags), ['Tank.PV', 'Valve.Open']);
  view.destroy(); await settle();
  assert.equal(H.destroyed, true);
  assert.deepEqual(plain(sockets[0].sent.at(-1).tags), []);
});

test('a display keeps the inherited fields of the context of a screen area', () => {
  const { H } = page();
  let seen;
  const base = { value: () => 7, lib: { symbols: {} } };
  const area = Object.create(base, { layerVisible: { value: () => true } });
  const spy = { ...H };
  const context = { window: { SkipperHMI: spy }, queueMicrotask, console };
  spy.renderDisplay = (node, d, c) => { seen = c; return {}; };
  vm.runInNewContext(fs.readFileSync(file, 'utf8'), context);
  spy.renderDisplay({}, { elements: [] }, area);
  assert.equal(seen.lib, base.lib);
  assert.equal(seen.layerVisible(), true);
  assert.equal(seen.value('X'), 7);
});
