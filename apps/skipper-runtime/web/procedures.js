// Running a procedure or statement of a database from a screen, always through
// POST /api/procedures/run (src/procedures/api.rs). After /operate.js, which asks for the
// confirmation that the engineer chose.
//
//   await SkipperProcedures.run('ERP.report_batch', { object, values, ask, text, via })
//     values: by name, as typed by the engineer ({me.Batch} is a tag, '0012' a text) or
//     { value } as it is; `?` asks the operator. Gives { columns, rows, ms }, or null when
//     the operator cancels.
//   SkipperProcedures.first(answer)      the first value of the first row
//
// In the operator screen (hmi.html) it also handles the click action `procedure`.
(() => {
  'use strict';
  let known = null;
  const list = () => known ||= fetch('/api/procedures').then(r => r.ok ? r.json() : []).catch(() => []).then(l => { if (!l.length) known = null; return l; });

  // Same rules as `Typed` on the server.
  function typed(text, object) {
    const s = String(text).trim(), tag = /^\{\s*([\p{L}_][\p{L}\p{N}_.-]*)\??\s*\}$/u.exec(s)?.[1];
    if (tag === 'me') return object;
    if (tag) return { tag: tag.startsWith('me.') ? `${object}.${tag.slice(3)}` : tag };
    if (/^'.*'$/s.test(s) && s.length > 1) return s.slice(1, -1).replaceAll("''", "'");
    if (s === 'true' || s === 'false') return s === 'true';
    return /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?$/.test(s) ? Number(s) : s;
  }

  async function run(name, o = {}) {
    // An engineer may have deployed something since; the server decides.
    const p = (await list()).find(x => x.name === name) || {};
    const values = {}, fields = [];
    for (const [k, v] of Object.entries(o.values || {})) {
      if (v && typeof v === 'object' && 'value' in v) values[k] = v.value ?? null;
      else if (String(v).trim() === '?') fields.push({ name: k, optional: !!p.given?.find(g => g.name === k)?.optional });
      else values[k] = typed(v, o.object);
    }
    let answer = null;
    // A command to the PLC and this one are asked in the same way.
    const command = {
      name, writable: true, operate: { function: p.function || 'procedure.run', confirm: p.confirm },
      async post(how, extra) {
        const { fields: typedIn, ...sign } = extra;
        const r = await fetch('/api/procedures/run', {
          method: 'POST', headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ procedure: name, object: o.object, values: { ...values, ...typedIn }, via: o.via, comment: how.comment, ...sign }),
        });
        if (r.ok) answer = await r.clone().json();
        return r;
      },
    };
    const refused = SkipperOperate.why(command);
    if (refused) throw new Error(refused);
    const sent = await SkipperOperate.send(command, '', { text: o.text || name, sub: [name, o.object].filter(Boolean).join(' · '), ask: o.ask, fields });
    return sent ? answer : null;
  }

  const first = a => a?.rows?.[0]?.[0];
  // What the operator sees: the first row, when it is short.
  function shown(a) {
    const row = a?.rows?.[0]; if (!row || row.length > 4) return '';
    return row.map((v, i) => `${a.columns[i] ? a.columns[i] + ' ' : ''}${v === null ? '–' : typeof v === 'number' ? v.toLocaleString(window.I18n?.locale, { maximumFractionDigits: 3 }) : String(v).slice(0, 80)}`).join(', ');
  }
  window.SkipperProcedures = { list, run, first, shown, typed };

  if (typeof window.runAction !== 'function' || typeof window.openFaceplate !== 'function') return;
  const origRun = window.runAction;
  window.runAction = async function (e, ev) {
    const a = e.action || {};
    if (a.type !== 'procedure') return origRun.call(this, e, ev);
    if (!a.procedure) return;
    const text = H.L(e, 'text') || a.procedure;
    const via = ['process display', docName ? 'display ' + docName : '', H.L(e, 'text')].filter(Boolean).join(' · ');
    try {
      const r = await run(a.procedure, { object: a.object || e.object, values: a.values, ask: a.confirm !== false, text, via });
      if (r) { const s = shown(r); toast(T(s ? 'procedures.done_with' : 'procedures.done', { what: text, result: s })); }
    } catch (err) { toast(`${text}: ${err.message}`); }
  };
})();
