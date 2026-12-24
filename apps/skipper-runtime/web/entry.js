// Filling in a value by hand (docs/manual-entry.md): one dialog for the page /entry and for the
// process displays, where every value for manual entry can be clicked.
//   <script src="/entry.js"></script>  after /i18n.js and /operate.js
//
//   SkipperEntry.init({ tags, values, allowed, say })   allowed(): may this screen write at all
//   SkipperEntry.listed(tag)       the tag is for manual entry (tag: row of /api/tags)
//   SkipperEntry.can(tag)          and this user may fill it in now
//   SkipperEntry.open(tag, via)    the dialog; true when the value was written
//   SkipperEntry.limits(tag)       "4,5 – 5,2 pH", or ''
//
// An element with data-entry="<tag>" opens the dialog on a click. The value goes through
// POST /api/write; what is checked here only saves the operator a refusal.
(function (root) {
  'use strict';
  const WHOLE = { BYTE: [0, 255], WORD: [0, 65535], D_WORD: [0, 4294967295], INT: [-32768, 32767], D_INT: [-2147483648, 2147483647],
    TIME: [-2147483648, 2147483647], S5_TIME: [0, 4294967295], TIME_OF_DAY: [0, 4294967295] };
  const listed = tag => !!tag?.operate?.entry;
  const isNumber = tag => tag.data_type === 'REAL' || tag.data_type in WHOLE;

  /** What was typed as a value for this tag: { value } or { error: [text key, parameters] }. */
  function parse(tag, typed) {
    const s = String(typed).trim(), { min, max } = tag.operate?.entry || {};
    if (!s) return { error: ['entry.empty'] };
    if (tag.data_type === 'BOOL') return { value: s === 'true' };
    if (!isNumber(tag)) return { value: s };
    // A comma or a dot as the decimal sign. Not both: 1.234,5 is more often a mistake.
    if (!/^[-+]?(\d+([.,]\d*)?|[.,]\d+)$/.test(s)) return { error: ['entry.no_number'] };
    const v = Number(s.replace(',', '.')), range = WHOLE[tag.data_type];
    if (range && !Number.isInteger(v)) return { error: ['entry.whole'] };
    const lo = Math.max(min ?? -Infinity, range?.[0] ?? -Infinity), hi = Math.min(max ?? Infinity, range?.[1] ?? Infinity);
    if (v < lo || v > hi) return { error: ['entry.outside', { min: lo, max: hi }] };
    return { value: v };
  }
  /** Whether the value of the PLC is what was written; a REAL has 32 bits. */
  function same(tag, live, written) {
    if (tag.data_type === 'REAL') return Math.fround(Number(live)) === Math.fround(Number(written));
    return String(live) === String(written);
  }
  if (typeof module !== 'undefined') { module.exports = { parse, same, listed }; return; }

  let o = { tags: new Map(), values: new Map(), allowed: () => false, say: () => {} }, dialog = null;
  const num = v => typeof v === 'number' ? v.toLocaleString(I18n.locale, { maximumFractionDigits: 6 }) : String(v);
  const show = (tag, v) => {
    if (v === null || v === undefined) return '–';
    const named = tag.operate?.values?.find(x => String(x.value) === String(v));
    if (named?.text) return named.text;
    if (typeof v === 'boolean') return T(v ? 'common.on' : 'common.off');
    return num(tag.data_type === 'REAL' && typeof v === 'number' ? Number(Math.fround(v).toPrecision(7)) : v);
  };
  function limits(tag) {
    const { min, max } = tag.operate?.entry || {}, unit = tag.unit ? ' ' + tag.unit : '';
    if (min == null && max == null) return '';
    return (min == null ? '≤ ' + num(max) : max == null ? '≥ ' + num(min) : `${num(min)} – ${num(max)}`) + unit;
  }
  const can = tag => listed(tag) && o.allowed() && SkipperOperate.can(tag);
  // With the object in front: the same value exists for every tank.
  const label = tag => { const d = I18n.text(tag, 'description'); return d ? `${tag.name.split('.')[0]} · ${d}` : tag.name; };

  /** Does the PLC keep the value? Its program may overwrite it at once. */
  async function follow(tag, value) {
    for (let i = 0; i < 25; i++) {
      const s = o.values.get(tag.name);
      if (s?.good && same(tag, s.v, value)) return o.say(T('entry.done', { what: label(tag), value: show(tag, value) }), true, tag);
      await new Promise(r => setTimeout(r, 200));
    }
    o.say(T('entry.other', { what: label(tag), value: show(tag, value), now: show(tag, o.values.get(tag.name)?.v) }), false, tag);
  }

  function build() {
    const style = document.createElement('style');
    style.textContent = `
      .en-dlg { border:1px solid var(--line); border-radius:10px; background:var(--panel); color:var(--text); width:420px; max-width:94vw; padding:18px; font:15px/1.4 system-ui, sans-serif; }
      .en-dlg::backdrop { background:rgba(0,0,0,.35); } .en-dlg h3 { margin:0; font-size:17px; } .en-dlg .en-sub { color:var(--muted); font-size:13px; }
      .en-dlg label { display:block; margin:12px 0 4px; font-size:13px; color:var(--muted); }
      .en-dlg input, .en-dlg select { width:100%; box-sizing:border-box; font:inherit; color:var(--text); background:var(--bg); border:1px solid var(--line); border-radius:6px; padding:8px 10px; }
      .en-dlg .en-value { display:flex; gap:10px; align-items:center; } .en-dlg #en-new { font-size:22px; font-variant-numeric:tabular-nums; }
      .en-dlg .en-err { color:var(--bad); min-height:1.4em; margin-top:8px; font-size:14px; }
      .en-dlg .en-row { display:flex; gap:8px; justify-content:flex-end; margin-top:8px; }
      .en-dlg button { font:inherit; border:1px solid var(--line); border-radius:6px; padding:8px 18px; background:none; color:var(--text); cursor:pointer; }
      .en-dlg button.pri { background:var(--accent-fill, var(--accent)); border-color:var(--accent-fill, var(--accent)); color:#fff; } .en-dlg button:disabled { opacity:.5; }`;
    document.head.append(style);
    const d = document.createElement('dialog');
    d.className = 'en-dlg';
    d.innerHTML = `<form autocomplete="off" novalidate><h3></h3><div class="en-sub"></div>
      <label for="en-new"></label><div class="en-value"><span id="en-field" style="flex:1"></span><span class="en-unit"></span></div><div class="en-sub en-limits"></div>
      <label for="en-comment"></label><input id="en-comment" maxlength="500">
      <div class="en-err" role="alert"></div><div class="en-row"><button type="button" class="en-no"></button><button class="pri en-ok"></button></div></form>`;
    document.body.append(d);
    return d;
  }

  function open(tag, via) {
    dialog ||= build();
    if (dialog.open) dialog.close();
    const q = s => dialog.querySelector(s), why = can(tag) ? '' : SkipperOperate.why(tag) || T('entry.not_here');
    const choices = tag.operate.values?.length ? tag.operate.values.map(v => [v.value, v.text || v.value])
      : tag.data_type === 'BOOL' ? [['true', T('common.on')], ['false', T('common.off')]] : null;
    const input = document.createElement(choices ? 'select' : 'input');
    input.id = 'en-new';
    if (choices) input.append(new Option('', ''), ...choices.map(([v, t]) => new Option(t, v)));
    else if (isNumber(tag)) input.inputMode = 'decimal';
    else input.maxLength = tag.data_type?.STRING ?? 40;
    q('#en-field').replaceChildren(input);
    q('h3').textContent = label(tag);
    const now = o.values.get(tag.name);
    q('.en-sub').textContent = `${tag.name} · ${T('entry.now')}: ${show(tag, now?.v)}${tag.unit ? ' ' + tag.unit : ''}${now && !now.good ? ` (${now.q})` : ''}`;
    q('[for=en-new]').textContent = T('live.new_value'); q('[for=en-comment]').textContent = T('entry.comment');
    q('.en-unit').textContent = tag.unit || ''; q('.en-limits').textContent = limits(tag) && T('entry.limits', { limits: limits(tag) });
    q('#en-comment').value = ''; q('.en-no').textContent = T('common.cancel'); q('.en-ok').textContent = T('entry.save');
    input.oninput = () => { q('.en-err').textContent = ''; };
    q('.en-err').textContent = why; q('.en-ok').disabled = input.disabled = !!why;
    return new Promise(resolve => {
      let sent = false;
      dialog.onclose = () => resolve(sent);
      q('.en-no').onclick = () => dialog.close();
      q('form').onsubmit = async ev => {
        ev.preventDefault();
        const p = choices && input.value && tag.data_type !== 'BOOL' ? { value: input.value } : parse(tag, input.value);
        if (p.error) {
          const lim = p.error[1] && Object.fromEntries(Object.entries(p.error[1]).map(([k, v]) => [k, Number.isFinite(v) ? num(v) : '…']));
          q('.en-err').textContent = T(p.error[0], lim); input.focus(); return;
        }
        q('.en-ok').disabled = true; q('.en-err').textContent = '';
        try {
          // This dialog is the confirmation; a password is asked for after it.
          sent = await SkipperOperate.send(tag, p.value, { text: `${label(tag)} → ${show(tag, p.value)}${tag.unit ? ' ' + tag.unit : ''}`, comment: q('#en-comment').value.trim(), confirmed: true, via });
          if (sent) { dialog.close(); follow(tag, p.value); }
        } catch (e) { q('.en-err').textContent = e.message; } finally { q('.en-ok').disabled = false; }
      };
      dialog.showModal(); input.focus();
    });
  }

  document.addEventListener('click', ev => {
    const el = ev.target.closest?.('[data-entry]'), tag = el && o.tags.get(el.dataset.entry);
    if (!tag || el.classList.contains('hmi-disabled')) return;
    ev.stopPropagation(); open(tag, o.via?.());
  }, true);
  root.SkipperEntry = { init: x => { o = Object.assign(o, x); }, listed, can, open, limits, show, label };
})(typeof window !== 'undefined' ? window : globalThis);
