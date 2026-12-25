// Giving commands from a screen, always through POST /api/write (src/operate.rs):
//   <script src="/operate.js"></script>  after /i18n.js
//
//   await SkipperOperate.init()          rights of the logged-in user, refreshed by itself
//   SkipperOperate.can(tag, value?)      whether a button may work (tag: row of /api/tags)
//   SkipperOperate.why(tag, value?)      why not, as text for the operator; '' when it may
//   SkipperOperate.send(tag, value, o)   ask what is needed, then write; true when sent
//     o: { text, via, ask, still, sub, comment, confirmed }
//     ask: always a dialog; still(): false when the command no longer makes sense by the
//     time it is sent (a toggle that somebody else pressed in the meantime)
//     fields: [{ name, optional }] that the operator fills in
//     tag.post(o, extra) sends it to another place than /api/write (procedures.js)
//
// The runtime decides; what is checked here only saves the operator a refusal.
(function () {
  "use strict";
  const LEVELS = ['none', 'confirm', 'password', 'second'];
  let rights = { user: '', simulation: false, functions: {} };
  let dialog = null, open = null;

  let timer = 0;
  async function init() {
    await load();
    timer ||= setInterval(load, 30000);
  }
  async function load() {
    try {
      const r = await fetch('/api/rights/me');
      if (r.ok) rights = await r.json();
    } catch { /* keep the last known rights */ }
  }

  const fn = tag => tag.operate?.function || (tag.parameter ? 'parameter.write' : 'value.write');
  const same = (a, b) => String(a).trim().toLowerCase() === String(b).trim().toLowerCase();
  const listed = (tag, value) => tag.operate?.values?.find(v => same(v.value, value));

  function why(tag, value) {
    if (!tag) return T('operate.no_tag');
    if (tag.sim_only && !rights.simulation) return T('operate.sim_only');
    if (!tag.writable) return T('operate.read_only');
    if (tag.view_only) return T('operate.view_only');
    if (!rights.functions[fn(tag)]?.allowed) return T('operate.no_right', { function: fn(tag) });
    if (value !== undefined && tag.operate?.values?.length && !listed(tag, value)) return T('operate.not_allowed');
    return '';
  }

  /** Confirmation the runtime will ask for. */
  function level(tag, value) {
    const all = [tag.operate?.confirm, listed(tag, value)?.confirm, rights.functions[fn(tag)]?.confirm];
    return LEVELS[Math.max(0, ...all.map(l => LEVELS.indexOf(l)))];
  }

  async function post(tag, value, o, extra) {
    if (o.still && !o.still()) throw new Error(T('operate.state_changed'));
    const r = await (tag.post ? tag.post(o, extra) : fetch('/api/write', {
      method: 'POST', headers: { 'content-type': 'application/json' },
      body: JSON.stringify(Object.assign({ tag: tag.name, value, via: o.via, comment: o.comment }, extra)),
    }));
    if (r.ok) return null;
    const text = await r.text();
    if (r.status === 428) { try { return JSON.parse(text).need; } catch { /* fall through */ } }
    throw new Error(text || r.status);
  }

  async function send(tag, value, o) {
    let need = level(tag, value);
    const asked = o.confirmed ? 1 : 0;
    if (LEVELS.indexOf(need) <= asked && !(o.ask && !asked) && !o.fields?.length) {
      // An engineer may have made it stricter since the rights were loaded.
      const more = await post(tag, value, o, asked ? { confirmed: true } : {});
      if (!more) return true;
      need = more;
    }
    return ask(tag, value, o, need);
  }

  function build() {
    const style = document.createElement('style');
    style.textContent = `
      .op-dlg { border:1px solid var(--line); border-radius:8px; background:var(--panel); color:var(--text); width:400px; max-width:92vw; font:14px/1.4 system-ui, sans-serif; }
      .op-dlg::backdrop { background:rgba(0,0,0,.35); }
      .op-dlg h3 { margin:0; font-size:16px; } .op-dlg .op-sub { color:var(--muted); font-size:12px; }
      .op-dlg label { display:block; margin:10px 0 4px; font-size:12px; color:var(--muted); }
      .op-dlg input, .op-dlg textarea { width:100%; box-sizing:border-box; font:inherit; color:var(--text); background:var(--bg); border:1px solid var(--line); border-radius:6px; padding:5px 8px; }
      .op-dlg fieldset { border:1px solid var(--line); border-radius:6px; margin:12px 0 0; padding:0 10px 10px; } .op-dlg legend { font-size:12px; padding:0 4px; }
      .op-dlg .op-err { color:var(--bad); font-size:13px; min-height:1.3em; margin-top:8px; }
      .op-dlg .op-row { display:flex; gap:8px; justify-content:flex-end; margin-top:8px; }
      .op-dlg button { font:inherit; border:1px solid var(--line); border-radius:6px; padding:6px 14px; background:none; color:var(--text); cursor:pointer; }
      .op-dlg button.pri { background:var(--accent-fill, var(--accent)); border-color:var(--accent-fill, var(--accent)); color:#fff; }`;
    document.head.append(style);
    const d = document.createElement('dialog');
    d.className = 'op-dlg';
    d.innerHTML = `<form autocomplete="off">
      <h3 class="op-title"></h3><div class="op-sub"></div><div class="op-info" style="margin-top:8px"></div>
      <div class="op-fields"></div>
      <div class="op-own"><label for="op-pw"></label><input id="op-pw" type="password" autocomplete="new-password"></div>
      <fieldset class="op-second"><legend></legend>
        <label for="op-user2"></label><input id="op-user2" autocomplete="off">
        <label for="op-pw2"></label><input id="op-pw2" type="password" autocomplete="new-password"></fieldset>
      <label for="op-comment"></label><textarea id="op-comment" rows="2"></textarea>
      <div class="op-err" role="alert"></div>
      <div class="op-row"><button type="button" class="op-cancel"></button><button type="submit" class="pri op-ok"></button></div>
    </form>`;
    document.body.append(d);
    return d;
  }

  function ask(tag, value, o, need) {
    dialog ||= build();
    // One question at a time: a new command cancels the one that was waiting.
    if (open) open(false);
    const q = s => dialog.querySelector(s);
    q('[for=op-user2]').textContent = T('operate.user');
    q('[for=op-pw2]').textContent = T('operate.password');
    q('[for=op-comment]').textContent = T('live.comment_audit');
    q('legend').textContent = T('operate.second');
    q('.op-cancel').textContent = T('common.cancel');
    q('.op-ok').textContent = T('operate.execute');
    q('.op-title').textContent = o.text || tag.name;
    q('.op-sub').textContent = o.sub || `${tag.name} ← ${value}`;
    q('[for=op-pw]').textContent = T('operate.own_password', { user: rights.user });
    for (const id of ['#op-pw', '#op-user2', '#op-pw2']) q(id).value = '';
    q('#op-comment').value = o.comment || '';
    q('.op-fields').replaceChildren(...(o.fields || []).flatMap(f => {
      const label = document.createElement('label'), input = document.createElement('input');
      label.textContent = f.name; input.dataset.name = f.name; input.required = !f.optional; label.append(input);
      return [label];
    }));
    q('.op-err').textContent = '';
    const show = () => {
      const l = LEVELS.indexOf(need);
      q('.op-own').hidden = l < 2; q('.op-second').hidden = l < 3;
      q('#op-pw').required = l >= 2; q('#op-user2').required = q('#op-pw2').required = l >= 3;
      q('.op-info').textContent = l >= 3 ? T('operate.info_second') : l >= 2 ? T('operate.info_password') : '';
    };
    show();
    return new Promise(resolve => {
      const done = sent => { open = null; dialog.onclose = null; dialog.close(); for (const id of ['#op-pw', '#op-pw2']) q(id).value = ''; resolve(sent); };
      open = done;
      dialog.onclose = () => done(false); // Escape
      q('.op-cancel').onclick = () => done(false);
      q('form').onsubmit = async ev => {
        ev.preventDefault();
        const l = LEVELS.indexOf(need), extra = { confirmed: true };
        if (l >= 2) extra.password = q('#op-pw').value;
        if (l >= 3) extra.second = { user: q('#op-user2').value.trim(), password: q('#op-pw2').value };
        const typed = [...dialog.querySelectorAll('.op-fields input')].filter(i => i.value !== '');
        if (typed.length) extra.fields = Object.fromEntries(typed.map(i => [i.dataset.name, i.value]));
        q('.op-ok').disabled = true; q('.op-err').textContent = '';
        try {
          const more = await post(tag, value, Object.assign({}, o, { comment: q('#op-comment').value }), extra);
          if (open !== done) return; // replaced by another command meanwhile
          if (more) { need = more; show(); } else done(true);
        } catch (e) {
          if (open === done) q('.op-err').textContent = e.message;
        } finally { q('.op-ok').disabled = false; }
      };
      dialog.showModal();
      (q('.op-fields input') || (q('.op-own').hidden ? null : q('#op-pw')))?.focus();
    });
  }

  window.SkipperOperate = { init, reload: load, can: (tag, value) => !why(tag, value), why, level, send, get rights() { return rights; } };
})();
