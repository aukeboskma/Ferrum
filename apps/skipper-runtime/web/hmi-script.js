// Display scripts: a few lines that run when the operator clicks an element (click action
// `script`) or when a display opens or closes (`doc.onOpen` / `doc.onClose`).
//
//   // comment
//   Start := true                      write a tag (attribute of the element's object, or a
//   {TA100100.Setpoint} := Niveau + 5  full tag); same rights, confirmation and audit trail
//                                      as a write from a faceplate
//   var doel = max(Niveau, 20)         local value for the rest of the script
//   if Storing then message('Pomp staat in storing') end
//   if Hand and not Draait then        a block, with optional elseif/else
//     popup('Pomp detail')
//   else
//     open('Overzicht')
//   end
//   open('Display')  popup('Display', 'Object')  faceplate('Object')  back()  home()
//   message('Niveau', Niveau, '%')     a message at the bottom of the screen
//   run('ERP.report_batch', batch: BatchId, reason: 'done')
//                                      run a procedure of a database, with its values by name
//                                      (`object:` for {me}, otherwise the element's object)
//   var nr = run('ERP.new_batch')      the same, and keep the first value of the answer
//   stop()                             end the script here
//
// Expressions are formulas (see hmi-expr.js). Dutch keywords work too: als/dan/anders als/
// anders/einde, en/of/niet. There are no loops, so a script always ends; a script that
// stops on an error (a refused write, a missing tag) says so and does nothing further.
'use strict';
(() => {
  const CMDS = { open: [1, 1], popup: [1, 2], faceplate: [1, 2], back: [0, 0], home: [0, 0], message: [1, 9], run: [1, 40], stop: [0, 0] };
  const ALIAS = { als: 'if', dan: 'then', anders: 'else', einde: 'end', eind: 'end', open: 'open', bericht: 'message', melding: 'message', terug: 'back', start: 'home', stop: 'stop', uitvoeren: 'run' };
  const kw = w => ALIAS[w.toLowerCase()] || w.toLowerCase();

  // Split "a, 'b, c', f(x, y)" at the top-level commas.
  function splitArgs(s) {
    const out = []; let depth = 0, q = null, cur = '';
    for (const c of s) {
      if (q) { cur += c; if (c === q) q = null; continue; }
      if (c === "'" || c === '"') { q = c; cur += c; continue; }
      if (c === '(' || c === '{') depth++;
      if (c === ')' || c === '}') depth--;
      if (c === ',' && depth === 0) { out.push(cur.trim()); cur = ''; continue; }
      cur += c;
    }
    if (q) throw new Error('unterminated text');
    if (cur.trim()) out.push(cur.trim());
    return out;
  }
  const expr = src => { if (!src.trim()) throw new Error('missing value'); return SkipperExpr.compile(src); };

  // "if X then Y" on one line → ["if X then", "Y", "end"]; "elseif" → "else if".
  function lines(src) {
    const out = [];
    String(src || '').split(/\r?\n/).forEach((raw, n) => {
      for (let part of splitTop(raw.replace(/\/\/.*$/, ''), ';')) {
        part = part.trim(); if (!part) continue;
        const m = part.match(/^(if|als)\s+(.+?)\s+(then|dan)(?:\s+(.+))?$/i);
        if (m && m[4]) {
          const rest = m[4].replace(/\s+(end|einde|eind)$/i, '');
          out.push({ s: `if ${m[2]} then`, n: n + 1 }, { s: rest, n: n + 1 }, { s: 'end', n: n + 1 });
        } else out.push({ s: part.replace(/^(elseif|anders als)\b/i, 'else if'), n: n + 1 });
      }
    });
    return out;
  }
  function splitTop(s, sep) { const out = []; let q = null, cur = ''; for (const c of s) { if (q) { if (c === q) q = null; } else if (c === "'" || c === '"') q = c; else if (c === sep) { out.push(cur); cur = ''; continue; } cur += c; } out.push(cur); return out; }

  // run('ERP.name', batch: BatchId, 'text' …): the procedure and its values by name.
  function runArgs(text) {
    const [proc, ...rest] = splitArgs(text);
    if (!proc) throw new Error('run() needs the name of a procedure');
    return { args: [expr(proc)], given: rest.map(a => {
      const m = a.match(/^([\p{L}_][\p{L}\p{N}_-]*)\s*:\s*(.+)$/su); if (!m) throw new Error(`write the name in front of a value: run('…', name: ${a})`);
      return { name: m[1], e: expr(m[2]) };
    }) };
  }

  // Parse into a tree: [{k:'write', name, e}, {k:'var', name, e}, {k:'cmd', c, args, given, into}, {k:'if', arms:[{e, body}], els}]
  function parse(src) {
    const ls = lines(src); let i = 0;
    const fail = (l, msg) => { const e = new Error(msg); e.line = l.n; throw e; };
    function block(stopAt) {
      const body = [];
      while (i < ls.length) {
        const l = ls[i]; const first = kw(l.s.split(/\s+/)[0]);
        if (stopAt.includes(first)) return body;
        i++;
        try {
          if (first === 'if') {
            const m = l.s.match(/^\S+\s+(.+?)\s+(then|dan)$/i); if (!m) fail(l, "expected 'then'");
            const node = { k: 'if', arms: [{ e: expr(m[1]), body: null }], els: null, n: l.n };
            node.arms[0].body = block(['else', 'end']);
            for (;;) {
              const t = ls[i]; if (!t) fail(l, "missing 'end'");
              const w = t.s.split(/\s+/); i++;
              if (kw(w[0]) === 'end') break;
              if (w[1] && kw(w[1]) === 'if') { const mm = t.s.match(/^\S+\s+\S+\s+(.+?)\s+(then|dan)$/i); if (!mm) fail(t, "expected 'then'"); const arm = { e: expr(mm[1]), body: null }; arm.body = block(['else', 'end']); node.arms.push(arm); continue; }
              node.els = block(['end']);
            }
            body.push(node); continue;
          }
          if (first === 'else' || first === 'end') fail(l, `'${first}' without 'if'`);
          let m = l.s.match(/^(?:var\s+([A-Za-z_]\w*)\s*=\s*)?([A-Za-z_]\w*)\s*\((.*)\)$/i);
          if (m && kw(m[2]) === 'run') { body.push({ k: 'cmd', c: 'run', into: m[1], ...runArgs(m[3]), n: l.n }); continue; }
          m = l.s.match(/^var\s+([A-Za-z_]\w*)\s*=\s*(.+)$/i);
          if (m) { body.push({ k: 'var', name: m[1], e: expr(m[2]), n: l.n }); continue; }
          m = l.s.match(/^(\{[^}]+\}|[A-Za-z_][\w.]*)\s*:=\s*(.*)$/);
          if (m) { body.push({ k: 'write', name: m[1].replace(/^\{|\}$/g, '').trim(), e: expr(m[2]), n: l.n }); continue; }
          m = l.s.match(/^([A-Za-z_]\w*)\s*\((.*)\)$/);
          if (m && CMDS[kw(m[1])]) {
            const c = kw(m[1]), args = splitArgs(m[2]), [lo, hi] = CMDS[c];
            if (args.length < lo || args.length > hi) fail(l, `${c}() takes ${lo === hi ? lo : lo + '-' + hi} value(s)`);
            body.push({ k: 'cmd', c, args: args.map(expr), n: l.n }); continue;
          }
          fail(l, m ? `unknown command '${m[1]}'` : "expected 'Tag := value', 'var x = value', 'if … then' or a command such as open('Display')");
        } catch (e) { if (e.line === undefined) e.line = l.n; throw e; }
      }
      return body;
    }
    const tree = block([]);
    if (i < ls.length) fail(ls[i], `'${ls[i].s.split(/\s+/)[0]}' without 'if'`);
    return tree;
  }
  const cache = new Map();
  function compile(src) { let t = cache.get(src); if (!t) { t = parse(src); cache.set(src, t); if (cache.size > 200) cache.delete(cache.keys().next().value); } return t; }
  // Error text with its line number, or null.
  function check(src) { try { compile(src); return null; } catch (e) { return (e.line ? `line ${e.line}: ` : '') + e.message; } }

  // Every name a script reads (for waiting until the values are there).
  function names(src) {
    const out = new Set();
    const walk = b => b.forEach(s => { if (s.e) s.e.names.forEach(n => out.add(n)); [...s.args || [], ...(s.given || []).map(g => g.e)].forEach(a => a.names.forEach(n => out.add(n))); (s.arms || []).forEach(a => { a.e.names.forEach(n => out.add(n)); walk(a.body); }); if (s.els) walk(s.els); });
    try { walk(compile(src)); } catch { /* bad script */ }
    return out;
  }

  // env: { get(name), write(name, value) → Promise<bool>, open, popup, faceplate, back, home, message,
  //        run(procedure, values, object) → Promise<{ value }>, false when cancelled }
  async function run(src, env) {
    const tree = compile(src), vars = new Map();
    const get = n => vars.has(n) ? vars.get(n) : env.get(n);
    const val = e => e.run(get);
    let steps = 0;
    const STOP = {};
    async function exec(body) {
      for (const s of body) {
        if (++steps > 500) throw new Error('too many steps');
        try {
          if (s.k === 'var') vars.set(s.name, val(s.e));
          else if (s.k === 'write') {
            const v = val(s.e);
            if (SkipperExpr.missing(v)) throw new Error(`no value for ${s.name}`);
            if (await env.write(s.name, v) === false) throw STOP;
          } else if (s.k === 'if') {
            const arm = s.arms.find(a => SkipperExpr.truthy(val(a.e)));
            if (arm) await exec(arm.body); else if (s.els) await exec(s.els);
          } else if (s.k === 'cmd') {
            if (s.c === 'stop') throw STOP;
            const a = s.args.map(val);
            if (s.c === 'run') {
              const values = Object.fromEntries(s.given.map(g => { const v = val(g.e); return [g.name, SkipperExpr.missing(v) ? null : v]; }));
              const { object, ...rest } = values, r = await env.run(String(a[0]), rest, object);
              if (r === false) throw STOP;
              if (s.into) vars.set(s.into, r?.value ?? undefined);
              continue;
            }
            if (s.c === 'message') env.message(a.map(x => SkipperExpr.missing(x) ? '–' : typeof x === 'number' ? x.toLocaleString(window.I18n?.locale, { maximumFractionDigits: 2 }) : String(x)).join(' '));
            else env[s.c](...a);
          }
        } catch (e) { if (e === STOP) throw e; if (e.line === undefined) e.line = s.n; throw e; }
      }
    }
    try { await exec(tree); } catch (e) { if (e !== STOP) throw e; }
  }
  window.SkipperScript = { check, run, names };
})();

// ---------------------------------------------------------------- viewer
// In the operator screen (hmi.html): click action `script`, and doc.onOpen / doc.onClose.
(() => {
  if (typeof window.runAction !== 'function' || typeof window.openFaceplate !== 'function') return;
  const until = (ok, ms) => new Promise(res => { const t0 = Date.now(); const k = setInterval(() => { if (ok() || Date.now() - t0 > ms) { clearInterval(k); res(); } }, 100); });
  function env(obj, map, label, confirm, ev) {
    const tagOf = n => H.tagOf(obj, n, map);
    return {
      get: n => values.get(tagOf(n))?.v,
      async write(n, v) {
        const tag = tagOf(n), t = tags.get(tag);
        if (!t) throw new Error(T('operate.no_tag') + ': ' + tag);
        const via = ['process display', docName ? 'display ' + docName : '', 'script ' + label].filter(Boolean).join(' · ');
        return SkipperOperate.send(t, v, { text: `${label}: ${tag}`, ask: confirm, via });
      },
      open: d => window.open(String(d)),
      popup: (d, o) => window.runAction({ action: { type: 'popup', target: String(d), object: o === undefined ? undefined : String(o) } }, ev),
      faceplate: (o, fp) => openFaceplate(String(o), fp === undefined ? undefined : String(fp), ev),
      back: () => window.runAction({ action: { type: 'back' } }, ev),
      home: () => window.runAction({ action: { type: 'home' } }, ev),
      message: m => toast(m),
      async run(name, values, object) {
        const via = ['process display', docName ? 'display ' + docName : '', 'script ' + label].filter(Boolean).join(' · ');
        const given = Object.fromEntries(Object.entries(values).map(([k, value]) => [k, { value }]));
        const r = await SkipperProcedures.run(name, { object: object ?? obj, values: given, ask: confirm, text: `${label}: ${name}`, via });
        return r ? { value: SkipperProcedures.first(r) } : false;
      },
    };
  }
  async function runScript(src, e, label, confirm, ev) {
    try { await SkipperScript.run(src, env(e?.object, e?.attrMap, label, confirm, ev)); }
    catch (err) { toast(T('hmi.script_failed', { what: label, msg: (err.line ? T('hmi.script_line', { line: err.line }) + ' ' : '') + err.message }), true); console.warn('script', label, err); }
  }
  const origRun = window.runAction;
  window.runAction = function (e, ev) {
    const a = e.action || {};
    if (a.type === 'script') return a.script && runScript(a.script, e, H.L(e, 'text') || e.id, a.confirm !== false, ev);
    return origRun.call(this, e, ev);
  };
  // Display scripts: onClose of the old display, then onOpen of the new one once values are in.
  const origOpen = window.open;
  window.open = async function (name, version) {
    if (doc?.onClose && docName && docName !== name) await runScript(doc.onClose, null, T('hmi.script_close', { name: docName }), doc.scriptConfirm !== false);
    const r = await origOpen.call(this, name, version);
    // Not awaited: on the first display the live values only start after open() returns.
    if (doc?.onOpen && docName === name && !version) {
      const d = doc, want = SkipperScript.names(d.onOpen);
      until(() => [...want].every(n => values.has(n)) || (values.size && want.size === 0), 10000)
        .then(() => { if (doc === d) runScript(d.onOpen, null, T('hmi.script_open', { name }), d.scriptConfirm !== false); });
    }
    return r;
  };
})();
