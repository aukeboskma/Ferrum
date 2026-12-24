'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const R = require('../../apps/skipper-runtime/web/batch-reference.js');
const step = (step_no, start, end) => ({ step_no, element: String(step_no), start, end });

test('the most specific reference is the one', () => {
  const r = (id, product, recipe) => ({ id, unit: 'TA100100', product, recipe });
  const list = [r(1, '', ''), r(2, 'Milk', ''), r(3, 'Milk', 'R1'), { ...r(4, 'Milk', 'R1'), unit: 'TA100200' }];
  const pick = (product, recipe) => R.pick(list, { unit: 'TA100100', product, recipe })?.id;
  assert.equal(pick('Milk', 'R1'), 3);
  assert.equal(pick('Milk', 'R2'), 2);
  assert.equal(pick(null, null), 1);
  assert.equal(R.pick(list, { unit: 'TA100300', product: 'Milk' }), null);
});

test('steps line up, also one that comes by twice or is left out', () => {
  const ref = { start: 0, to: 100, steps: [step(1, 0, 10), step(2, 10, 40), step(1, 40, 50), step(9, 50, 100)] };
  const b = { start: 1000, steps: [step(1, 1000, 1030), step(1, 1030, 1035), step(9, 1035, null)] };
  assert.deepEqual(R.match(b.steps, ref.steps).map(s => s?.start), [0, 40, 50]);
  assert.deepEqual(R.parts(b, ref, true), [
    { start: 0, end: 10, shift: 1000 },
    { start: 40, end: 45, shift: 990 },
    { start: 50, end: 100, shift: 985 },
  ]);
  assert.deepEqual(R.parts(b, ref, false), [{ start: 0, end: 100, shift: 1000 }]);
});

test('a running batch shows what the reference still does', () => {
  const ref = { start: 0, to: 100, steps: [step(1, 0, 10), step(2, 10, 100)] };
  const b = { start: 1000, steps: [step(1, 1000, null)] };
  assert.deepEqual(R.parts(b, ref, true), [{ start: 0, end: 10, shift: 1000 }, { start: 10, end: 100, shift: 1000 }]);
});

test('steps at the same time are lined up by the start of the batch', () => {
  const ref = { start: 0, to: 90000, steps: [step(1, 0, 50000), step(2, 10000, 90000)] };
  assert.equal(R.parts({ start: 5, steps: [step(1, 5, 9)] }, ref, true).length, 1);
});

test('deviation', () => {
  const d = R.deviation([[1000, 5, true], [1050, 9, true]], [[0, 5, true]], [{ start: 0, end: 100, shift: 1000 }], 1000, 1100);
  assert.equal(d.avg, 7); assert.equal(d.ref, 5); assert.equal(d.far.diff, 4); assert.ok(d.far.t >= 1050 && d.far.t < 1051);
  assert.equal(R.deviation([[1000, null, false]], [[0, 5, true]], [{ start: 0, end: 100, shift: 1000 }], 1000, 1100), null);
});
