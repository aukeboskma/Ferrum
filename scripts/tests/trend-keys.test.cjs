'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const { next } = require('../../apps/skipper-runtime/web/trend-keys.js');
const H = 3600000, now = 100 * H, past = { to: 50 * H, span: 4 * H, live: false }, live = { to: now, span: 4 * H, live: true };

test('left goes back in time and leaves live', () => {
  assert.deepEqual(next('ArrowLeft', live, now), { to: 99 * H, span: 4 * H, live: false });
});

test('right goes forward, and to live at the present', () => {
  assert.deepEqual(next('ArrowRight', past, now), { to: 51 * H, span: 4 * H, live: false });
  assert.deepEqual(next('ArrowRight', { ...past, to: now - H / 2 }, now), live);
  assert.deepEqual(next('ArrowRight', live, now), live);
});

test('up zooms out and down zooms in, around the cursor', () => {
  const at = 47 * H, share = w => (at - (w.to - w.span)) / w.span;
  const out = next('ArrowUp', past, now, at), back = next('ArrowDown', past, now, at);
  assert.ok(out.span > past.span && back.span < past.span);
  for (const w of [out, back]) assert.ok(Math.abs(share(w) - share(past)) < 1e-9);
  assert.equal(next('ArrowDown', live, now, 97 * H).to, now, 'live keeps up with the clock');
});

test('limits, and other keys', () => {
  assert.equal(next('ArrowDown', { ...past, span: 10000 }, now).span, 10000);
  assert.equal(next('ArrowUp', { ...past, to: now - 1 }, now).to, now, 'not into the future');
  assert.equal(next('a', past, now), null);
});
