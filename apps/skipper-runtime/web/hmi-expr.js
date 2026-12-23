// Formulas in process displays: `Niveau / Max * 100`, `Draait and not Storing`,
// `bit(Status, 3)`, `if(Hand, 'hand', 'auto')`. Used for conditions ({expr}), the value of
// value and bar elements and the source of animations. No eval: a small parser builds
// closures once per formula.
//
// Names are attributes of the element's object, or full tags when they contain a dot.
// A name with other characters goes between braces: {TA100100.PL100100_Uit}.
// Operators: + - * / %, == != < <= > >= (= and <> also work), and/or/not (also && || !
// and en/of/niet). Functions: min, max, abs, round(x, decimals), floor, ceil,
// clamp(x, lo, hi), if(cond, a, b), bit(x, n), avg.
// A missing value makes the result missing: a condition is then false and a value shows –.
'use strict';
(() => {
  const KW = { and: 'and', en: 'and', '&&': 'and', or: 'or', of: 'or', '||': 'or', not: 'not', niet: 'not', '!': 'not' };
  function lex(src) {
    const out = []; let i = 0; const s = String(src);
    while (i < s.length) {
      const c = s[i];
      if (/\s/.test(c)) { i++; continue; }
      const two = s.slice(i, i + 2);
      if (['==', '!=', '<=', '>=', '<>', '&&', '||'].includes(two)) { out.push({ t: 'op', v: two === '<>' ? '!=' : KW[two] || two }); i += 2; continue; }
      if ('+-*/%<>=(),!'.includes(c)) { out.push({ t: 'op', v: c === '=' ? '==' : c === '!' ? 'not' : c }); i++; continue; }
      if (/[0-9]/.test(c) || (c === '.' && /[0-9]/.test(s[i + 1] || ''))) { const m = s.slice(i).match(/^[0-9]*\.?[0-9]+(e[+-]?[0-9]+)?/i); out.push({ t: 'num', v: Number(m[0]) }); i += m[0].length; continue; }
      if (c === "'" || c === '"') { const j = s.indexOf(c, i + 1); if (j < 0) throw new Error('unterminated text'); out.push({ t: 'str', v: s.slice(i + 1, j) }); i = j + 1; continue; }
      if (c === '{') { const j = s.indexOf('}', i); if (j < 0) throw new Error('missing }'); out.push({ t: 'name', v: s.slice(i + 1, j).trim() }); i = j + 1; continue; }
      const m = s.slice(i).match(/^[A-Za-z_][\w.]*/);
      if (!m) throw new Error(`unexpected '${c}'`);
      const w = m[0], lw = w.toLowerCase();
      if (KW[lw]) out.push({ t: 'op', v: KW[lw] });
      else if (lw === 'true' || lw === 'waar') out.push({ t: 'lit', v: true });
      else if (lw === 'false' || lw === 'onwaar') out.push({ t: 'lit', v: false });
      else out.push({ t: 'name', v: w });
      i += w.length;
    }
    return out;
  }
  const num = v => typeof v === 'boolean' ? (v ? 1 : 0) : v === undefined || v === null || v === '' ? NaN : Number(v);
  const missing = v => v === undefined || v === null || (typeof v === 'number' && Number.isNaN(v));
  const truthy = v => !missing(v) && v !== false && v !== 0 && v !== '0' && v !== 'false' && v !== '';
  function eq(a, b) {
    if (typeof a === 'boolean' || typeof b === 'boolean') return truthy(a) === truthy(b);
    if (typeof a === 'number' || typeof b === 'number') return num(a) === num(b);
    return String(a) === String(b);
  }
  const FN = {
    min: (...a) => Math.min(...a.map(num)), max: (...a) => Math.max(...a.map(num)), abs: x => Math.abs(num(x)),
    round: (x, d) => { const f = 10 ** (num(d) || 0); return Math.round(num(x) * f) / f; }, floor: x => Math.floor(num(x)), ceil: x => Math.ceil(num(x)),
    clamp: (x, lo, hi) => Math.min(num(hi), Math.max(num(lo), num(x))), bit: (x, n) => missing(x) ? undefined : ((num(x) >>> num(n)) & 1) === 1,
    avg: (...a) => a.reduce((s, v) => s + num(v), 0) / a.length,
  };
  function parse(src) {
    const tk = lex(src); let p = 0; const names = new Set();
    const peek = v => tk[p] && tk[p].t === 'op' && tk[p].v === v;
    const take = v => { if (!peek(v)) throw new Error(`expected '${v}'`); p++; };
    const bin = (next, ops) => () => {
      let l = next();
      while (tk[p] && tk[p].t === 'op' && ops.includes(tk[p].v)) {
        const op = tk[p++].v, r = next(), a = l;
        l = {
          or: g => truthy(a(g)) || truthy(r(g)), and: g => truthy(a(g)) && truthy(r(g)),
          '+': g => { const x = a(g), y = r(g); return typeof x === 'string' || typeof y === 'string' ? (missing(x) || missing(y) ? undefined : String(x) + String(y)) : num(x) + num(y); },
          '-': g => num(a(g)) - num(r(g)), '*': g => num(a(g)) * num(r(g)), '/': g => num(a(g)) / num(r(g)), '%': g => num(a(g)) % num(r(g)),
          '==': g => { const x = a(g), y = r(g); return missing(x) || missing(y) ? undefined : eq(x, y); },
          '!=': g => { const x = a(g), y = r(g); return missing(x) || missing(y) ? undefined : !eq(x, y); },
          '<': g => num(a(g)) < num(r(g)), '<=': g => num(a(g)) <= num(r(g)), '>': g => num(a(g)) > num(r(g)), '>=': g => num(a(g)) >= num(r(g)),
        }[op];
      }
      return l;
    };
    function unary() {
      if (peek('not')) { p++; const a = unary(); return g => { const v = a(g); return missing(v) ? undefined : !truthy(v); }; }
      if (peek('-')) { p++; const a = unary(); return g => -num(a(g)); }
      return primary();
    }
    function primary() {
      const t = tk[p++]; if (!t) throw new Error('unexpected end');
      if (t.t === 'num' || t.t === 'str' || t.t === 'lit') return () => t.v;
      if (t.t === 'op' && t.v === '(') { const e = or(); take(')'); return e; }
      if (t.t === 'name') {
        if (peek('(')) {
          const f = FN[t.v.toLowerCase()];
          if (!f && t.v.toLowerCase() !== 'if') throw new Error(`unknown function ${t.v}`);
          p++; const args = [];
          if (!peek(')')) { args.push(or()); while (peek(',')) { p++; args.push(or()); } }
          take(')');
          if (t.v.toLowerCase() === 'if') { if (args.length !== 3) throw new Error('if needs 3 arguments'); return g => { const c = args[0](g); return missing(c) ? undefined : truthy(c) ? args[1](g) : args[2](g); }; }
          return g => { const v = args.map(a => a(g)); return v.some(missing) ? undefined : f(...v); };
        }
        names.add(t.v); const n = t.v; return g => g(n);
      }
      throw new Error(`unexpected '${t.v}'`);
    }
    const mul = bin(unary, ['*', '/', '%']), add = bin(mul, ['+', '-']), cmp = bin(add, ['==', '!=', '<', '<=', '>', '>=']);
    const and = bin(cmp, ['and']), or = bin(and, ['or']);
    if (!tk.length) throw new Error('empty formula');
    const root = or();
    if (p < tk.length) throw new Error(`unexpected '${tk[p].v}'`);
    return { run: g => { const v = root(g); return typeof v === 'number' && !Number.isFinite(v) ? undefined : v; }, names: [...names] };
  }
  const cache = new Map();
  function compile(src) {
    const k = String(src);
    if (!cache.has(k)) { if (cache.size > 2000) cache.clear(); cache.set(k, parse(k)); }
    return cache.get(k);
  }
  // Syntax check for the editor: null when fine, else the message.
  function check(src) { try { compile(src); return null; } catch (e) { return e.message; } }
  window.SkipperExpr = { compile, check, truthy, missing };
})();
