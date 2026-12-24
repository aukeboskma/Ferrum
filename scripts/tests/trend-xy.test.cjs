'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const { pairs, fit } = require('../../apps/skipper-runtime/web/trend-xy.js');

test('points are moments with a value for both', () => {
  const p = pairs(t => t < 50 ? null : t, t => 2 * t, 0, 100, 0, 10);
  assert.deepEqual(p.map(q => q.t), [55, 65, 75, 85, 95]);
  assert.equal(p[0].y, 110);
});

test('y later', () => {
  const p = pairs(t => t, t => t, 0, 100, 20, 10);
  assert.equal(p.length, 8);
  assert.ok(p.every(q => q.y === q.x + 20));
});

test('the line that fits', () => {
  const f = fit([1, 2, 3, 4].map(x => ({ x, y: 3 * x - 1 })));
  assert.ok(Math.abs(f.a - 3) < 1e-9 && Math.abs(f.b + 1) < 1e-9 && Math.abs(f.r2 - 1) < 1e-9);
  assert.equal(fit([1, 2, 3].map(y => ({ x: 5, y }))), null, 'no line straight up');
  assert.equal(fit([{ x: 1, y: 1 }, { x: 2, y: 2 }]), null);
  assert.ok(fit([[1, 1], [2, -1], [3, 1], [4, -1]].map(([x, y]) => ({ x, y }))).r2 < .3);
});
