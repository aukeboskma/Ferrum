// Formulas in process displays (apps/skipper-runtime/web/hmi-expr.js).
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const src = fs.readFileSync(path.join(__dirname, '../../apps/skipper-runtime/web/hmi-expr.js'), 'utf8');
const sandbox = { window: {} };
vm.runInNewContext(src, sandbox);
const E = sandbox.window.SkipperExpr;
const vals = { Niveau: 40, Max: 80, Draait: true, Storing: false, Status: 9, 'TA100100.Temp': 4.5, Naam: 'abc' };
const run = s => E.compile(s).run(n => vals[n]);

test('arithmetic, logic and functions', () => {
  assert.equal(run('Niveau / Max * 100'), 50);
  assert.equal(run('-Niveau + 50'), 10);
  assert.equal(run('round(Niveau / 3, 1)'), 13.3);
  assert.equal(run('min(Niveau, Max, 10)'), 10);
  assert.equal(run('Draait and not Storing'), true);
  assert.equal(run('Draait en niet Storing'), true);
  assert.equal(run('Niveau >= 40 && Max <> 70'), true);
  assert.equal(run('Niveau = 40'), true);
  assert.equal(run('bit(Status, 3)'), true);
  assert.equal(run('bit(Status, 1)'), false);
  assert.equal(run("if(Storing, 'fout', 'ok')"), 'ok');
  assert.equal(run("Naam == 'abc'"), true);
  assert.equal(run('{TA100100.Temp} > 4'), true);
});

test('a missing value makes the result missing', () => {
  assert.equal(run('Onbekend + 1'), undefined);
  assert.equal(run('not Onbekend'), undefined);
  assert.equal(run('Max / 0'), undefined);
  assert.equal(E.truthy(run('Onbekend == 1')), false);
});

// The same cases run against the formulas of calculated values, so that one formula never
// means two things.
test('answers as calculated values do', () => {
  const { tags, cases } = JSON.parse(fs.readFileSync(path.join(__dirname, '../../crates/skipper-analytics/tests/formulas.json'), 'utf8'));
  for (const [formula, want] of cases) {
    const got = E.compile(formula).run(n => tags[n]);
    if (want === null) assert.equal(got, undefined, formula);
    else assert.ok(Math.abs(Number(got) - want) < 1e-9, `${formula}: ${got}, not ${want}`);
  }
});

test('syntax errors and names', () => {
  for (const s of ['Niveau +', '(Niveau', 'foo(1)', "'x", '', 'if(1, 2)']) assert.ok(E.check(s), s);
  assert.deepEqual([...E.compile('Niveau / Max + Niveau').names], ['Niveau', 'Max']);
});
