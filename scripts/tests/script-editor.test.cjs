// Colours of the script editor (apps/skipper-runtime/web/script-editor.js) and the tags that
// Skipper keeps itself in the address field (eng-scripts.js).
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const web = path.join(__dirname, '../../apps/skipper-runtime/web');
const sandbox = { window: {} };
vm.createContext(sandbox);
for (const f of ['script-editor.js', 'eng-scripts.js']) vm.runInContext(fs.readFileSync(path.join(web, f), 'utf8'), sandbox);
const { tokens } = sandbox.window.SkipperScriptEditor;
const { internal } = sandbox.window.SkipperScripts;

const kinds = code => [...tokens(code)].filter(t => t.kind).map(t => `${t.kind}:${t.text}`);

test('each kind of word has its colour', () => {
  assert.deepEqual(kinds("if me.PV > 7.5 and not first_scan:  # high"),
    ['keyword:if', 'own:me', 'attribute:PV', 'number:7.5', 'keyword:and', 'keyword:not', 'own:first_scan', 'comment:# high']);
  assert.deepEqual(kinds('@cache\ndef dose(kg):\n    return round(kg, 2)'),
    ['def:@cache', 'keyword:def', 'def:dose', 'keyword:return', 'builtin:round', 'number:2']);
  assert.deepEqual(kinds("write('TA100100.SP', 0x1F)"), ['own:write', "string:'TA100100.SP'", 'number:0x1F']);
});

test('a # in a text is no comment, and a quote in a comment no text', () => {
  assert.deepEqual(kinds("log('tank #1')  # it's full\nx"), ['own:log', "string:'tank #1'", "comment:# it's full"]);
  assert.deepEqual(kinds('"""if\n# 5"""\nrf"\\"a"'), ['string:"""if\n# 5"""', 'string:rf"\\"a"']);
});

test('a text that is not closed ends at the line', () => {
  assert.deepEqual(kinds("log('oops\nif"), ['own:log', "string:'oops", 'keyword:if']);
});

test('members are not taken for functions of Skipper', () => {
  assert.deepEqual(kinds('p.time.write'), []);
  assert.deepEqual(kinds('state.me.PV'), ['own:state']);
  assert.deepEqual(kinds('x1 = été2'), []);
});

test('the pieces together are the code, whatever it is', () => {
  for (const code of ['', '\n\n', "'''", '1_000.5e-3 .5 1.', 'a\t=\r\n"', '€ <b>&amp;</b> \\ @', 'me.\nme.PV.x', 'f"{me.PV}"'])
    assert.equal([...tokens(code)].map(t => t.text).join(''), code);
});

test('a tag of Skipper itself in the address field', () => {
  const read = t => JSON.parse(JSON.stringify(internal.read(t)));
  assert.deepEqual(read(':= 5'), { initial: '5' });
  assert.deepEqual(read(' :=ready to go '), { initial: 'ready to go' });
  assert.deepEqual(read(':='), {});
  assert.equal(internal.read('= PV * 2'), null);
  assert.equal(internal.read('DB1.DBD0'), null);
  for (const v of [{}, { initial: '5' }]) assert.deepEqual(read(internal.text(v)), v);
});
