// What an operator types for manual entry (apps/skipper-runtime/web/entry.js), without a browser.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { parse, same } = require(path.join(__dirname, '../../apps/skipper-runtime/web/entry.js'));
const tag = (data_type, entry = {}) => ({ name: 'TA100100.pH', data_type, operate: { function: 'value.write', entry } });

test('a comma and a dot are both a decimal sign', () => {
  const ph = tag('REAL', { min: 4, max: 9 });
  assert.equal(parse(ph, '4,65').value, 4.65);
  assert.equal(parse(ph, ' 4.65 ').value, 4.65);
  assert.equal(parse(ph, '4').value, 4);
  for (const wrong of ['1.234,5', '4,6,5', 'abc', '1e3', 'NaN', '4 5', '-']) assert.equal(parse(ph, wrong).error[0], 'entry.no_number', wrong);
  assert.equal(parse(ph, '  ').error[0], 'entry.empty');
});

test('outside the limits is refused, a limit itself is not', () => {
  const ph = tag('REAL', { min: 4, max: 9 });
  assert.deepEqual(parse(ph, '46').error, ['entry.outside', { min: 4, max: 9 }]);
  assert.equal(parse(ph, '3,99').error[0], 'entry.outside');
  assert.equal(parse(ph, '9').value, 9);
  assert.equal(parse(tag('REAL', { min: 0 }), '-1').error[0], 'entry.outside');
  assert.equal(parse(tag('REAL'), '-1').value, -1);
});

test('whole numbers and what fits in the PLC', () => {
  assert.equal(parse(tag('INT'), '4,5').error[0], 'entry.whole');
  assert.equal(parse(tag('INT'), '40000').error[0], 'entry.outside');
  assert.equal(parse(tag('D_INT'), '40000').value, 40000);
  assert.equal(parse(tag('WORD'), '-1').error[0], 'entry.outside');
});

test('texts and switches', () => {
  assert.equal(parse(tag({ STRING: 20 }), ' LAB-1 ').value, 'LAB-1');
  assert.equal(parse(tag('BOOL'), 'false').value, false);
});

test('the value of the PLC is compared as a REAL', () => {
  assert.ok(same(tag('REAL'), Math.fround(4.65), 4.65));
  assert.ok(!same(tag('REAL'), 4.6, 4.65));
  assert.ok(same(tag('INT'), 5, 5));
});
