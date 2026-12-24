// Values for procedures (apps/skipper-runtime/web/procedures.js and eng-procedures.js): the
// same rules as in crates/skipper-model/src/procedure.rs.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const web = path.join(__dirname, '../../apps/skipper-runtime/web');
const sandbox = { window: {}, document: { addEventListener() { } } };
vm.createContext(sandbox);
for (const f of ['procedures.js', 'eng-procedures.js']) vm.runInContext(fs.readFileSync(path.join(web, f), 'utf8'), sandbox);
const plain = v => JSON.parse(JSON.stringify(v));

test('what an engineer types for a value', () => {
  const typed = t => sandbox.window.SkipperProcedures.typed(t, 'PL100100');
  assert.deepEqual(['{me.BatchId}', '{TA100100.Level?}'].map(t => plain(typed(t))), [{ tag: 'PL100100.BatchId' }, { tag: 'TA100100.Level' }]);
  assert.deepEqual(['{me}', '12.5', '-3', 'true', '0012', "'12'", "'it''s'", 'done'].map(typed), ['PL100100', 12.5, -3, true, '0012', '12', "it's", 'done']);
});

test('what a text needs', () => {
  const needs = (t, sql) => plain(sandbox.window.SkipperRun.needs(t, sql));
  assert.deepEqual(needs("EXEC r @a = {me.Batch}, @b = {why}, @c = {n?}, @d = '{no}' -- {no}"), { object: true, given: [{ name: 'why', optional: false }, { name: 'n', optional: true }] });
  assert.deepEqual(needs('SELECT {TA100100.Level}'), { object: false, given: [] });
  assert.deepEqual(needs("/stock/'{me}'", false), { object: true, given: [] });
});
