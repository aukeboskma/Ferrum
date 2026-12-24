// Display scripts (apps/skipper-runtime/web/hmi-script.js).
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const web = path.join(__dirname, '../../apps/skipper-runtime/web');
const sandbox = { window: {} };
sandbox.window.window = sandbox.window;
vm.createContext(sandbox);
for (const f of ['hmi-expr.js', 'hmi-script.js']) vm.runInContext(`with (window) {${fs.readFileSync(path.join(web, f), 'utf8')}}`, sandbox);
const S = sandbox.window.SkipperScript;

function env(vals, log) {
  return {
    get: n => vals[n],
    write: async (n, v) => { log.push(`write ${n}=${v}`); vals[n] = v; return true; },
    open: d => log.push(`open ${d}`), popup: (d, o) => log.push(`popup ${d} ${o ?? ''}`.trim()),
    faceplate: o => log.push(`faceplate ${o}`), back: () => log.push('back'), home: () => log.push('home'),
    message: m => log.push(`message ${m}`),
  };
}

test('writes, variables, branches and commands', async () => {
  const log = [];
  await S.run(`// start the pump when the tank is full enough
var doel = Niveau + 5
if Storing then message('fault') end
if Niveau > 50 then
  Start := true
  {TA100100.Setpoint} := doel
elseif Niveau > 10 then
  popup('Pomp', 'P101')
else
  open('Overzicht')
end
message('Niveau', Niveau, '%')`, env({ Niveau: 60, Storing: false }, log));
  assert.deepEqual(log, ['write Start=true', 'write TA100100.Setpoint=65', 'message Niveau 60 %']);
});

test('Dutch keywords, stop and a refused write', async () => {
  const log = [];
  await S.run("als Hand en niet Draait dan bericht('hand') einde; stop(); open('x')", env({ Hand: true, Draait: false }, log));
  assert.deepEqual(log, ['message hand']);
  const log2 = [];
  const e = env({ A: 1 }, log2); e.write = async () => false;
  await S.run("B := 1\nopen('never')", e);
  assert.deepEqual(log2, []);
});

test('errors carry their line', async () => {
  assert.match(S.check("open('a')\nif A then\nB := 1"), /line 2: missing 'end'/);
  assert.match(S.check('x = 1'), /line 1/);
  assert.match(S.check("frobnicate('a')"), /unknown command/);
  assert.equal(S.check("if A then B := 1 end"), null);
  await assert.rejects(S.run('B := Missing', env({}, [])), /no value for B/);
});

test('running a procedure, with values by name', async () => {
  const log = [];
  const e = env({ BatchId: 'B-1', Niveau: 60 }, log);
  e.run = async (name, values, object) => { log.push([name, { ...values }, object]); return name === 'ERP.no' ? false : { value: 12 }; };
  await S.run(`uitvoeren('ERP.report', batch: BatchId, text: 'a, b: c', level: max(Niveau, 70), none: Missing)
var nr = run('ERP.new', object: 'PL100200')
message(nr)
run('ERP.no')
open('never')`, e);
  assert.deepEqual(log, [
    ['ERP.report', { batch: 'B-1', text: 'a, b: c', level: 70, none: null }, undefined],
    ['ERP.new', {}, 'PL100200'], 'message 12', ['ERP.no', {}, undefined],
  ]);
  assert.match(S.check("run('ERP.x', BatchId)"), /name in front/);
  assert.deepEqual([...S.names("run('ERP.x', b: BatchId)")], ['BatchId']);
});
