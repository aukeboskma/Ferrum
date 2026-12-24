// Engineering screen: the scripts of a template, and tags that Skipper keeps itself. Loaded
// by eng.html; uses its globals (S, T, esc, opt, list, find, effAttrs, readForm, renderEditor).
(() => {
  'use strict';
  const STARTS = ['interval', 'change', 'tag', 'time', 'start', 'shared'];
  const label = on => T({ interval: 'eng.every_ms', change: 'eng.on_change', start: 'eng.on_start' }[on] || 'eng.script_on.' + on);
  const DAYS = [1, 2, 3, 4, 5, 6, 7];
  // 2024-01-01 was a Monday.
  const dayName = d => new Intl.DateTimeFormat(I18n.lang, { weekday: 'short', timeZone: 'UTC' }).format(new Date(Date.UTC(2024, 0, d)));

  const HELP = [
    ['me.PV', 'me'], ["tag('TA100100.PV')", 'tag'], ["write('TA100100.SP', 10)", 'write'],
    ["is_good('PV')", 'is_good'], ["quality('PV')", 'quality'],
    ["history('PV', hours=8)", 'history'], ["history_stats('PV', hours=8).average", 'stats'],
    ["state['n'] = state.get('n', 0) + 1", 'state'], ['first_scan', 'first_scan'],
    ["log('text')", 'log'], ["warn('text')", 'warn'], ["run('ERP.report', batch=me.BatchId)", 'run'],
    ['from shared.Name import function', 'shared'],
  ];
  const help = () => `<details class="script-help" style="margin:0 0 8px"><summary>${esc(T('eng.script_help.title'))}</summary>
    <table style="width:auto">${HELP.map(([code, key]) => `<tr><td><button type="button" class="btn small sec" data-insert="${esc(code)}" title="${esc(T('eng.script_help.insert'))}"><code>${esc(code)}</code></button></td><td class="muted" style="white-space:normal">${esc(T('eng.script_help.' + key))}</td></tr>`).join('')}</table></details>`;

  const startOf = s => { const t = s.trigger || { on: 'interval' }; return t.on === 'change' && (t.attribute || '').includes('.') ? 'tag' : t.on; };

  function one(s, i, names) {
    const on = startOf(s), t = s.trigger || {}, show = k => on === k ? '' : 'hidden';
    return `<div class="script" data-s="${i}">
      <div class="row">
        <input data-f="name" value="${esc(s.name)}" placeholder="${esc(T('eng.script_name'))}" style="width:160px">
        <select data-f="on">${STARTS.map(k => opt(k, on, label(k))).join('')}</select>
        <input data-f="ms" data-on="interval" type="number" min="100" value="${t.ms ?? 1000}" class="num" ${show('interval')}>
        <select data-f="attribute" data-on="change" ${show('change')}>${names.map(n => opt(n, t.attribute)).join('')}</select>
        <span data-on="tag" ${show('tag')}><input data-f="tag" value="${on === 'tag' && t.attribute !== '.' ? esc(t.attribute) : ''}" placeholder="TA100100.PV" title="${esc(T('eng.script_tag_tip'))}" list="script-tags" style="width:220px"></span>
        <span data-on="time" ${show('time')}><input data-f="at" value="${esc((t.at || []).join(', '))}" placeholder="06:00, 14:00" title="${esc(T('eng.script_at_tip'))}" style="width:130px">
          ${DAYS.map(d => `<label style="margin-left:6px;font-size:12px;white-space:nowrap"><input type="checkbox" data-day="${d}" ${!t.days?.length || t.days.includes(d) ? 'checked' : ''}> ${esc(dayName(d))}</label>`).join('')}</span>
        <span data-not="shared" ${on === 'shared' ? 'hidden' : ''}><label class="muted" style="font-size:12px">timeout ms</label> <input data-f="timeout_ms" type="number" min="10" value="${s.timeout_ms ?? 1000}" class="num" style="width:80px"></span>
        <span class="muted" style="font-size:12px" data-on="shared" ${show('shared')}>${esc(T('eng.script_shared_tip'))} <code data-import></code></span>
        <span style="flex:1"></span><button class="btn small danger" data-rms="${i}">${T('eng.remove_script')}</button>
      </div>
      <textarea data-f="code" spellcheck="false" placeholder="${esc(T('eng.script_ph'))}">${esc(s.code)}</textarea>
    </div>`;
  }

  const html = (scripts, names) => scripts.length ? help() + '<datalist id="script-tags"></datalist>' + scripts.map((s, i) => one(s, i, names)).join('') : '';

  function read() {
    return [...document.querySelectorAll('#scripts [data-s]')].map(el => {
      const g = f => el.querySelector(`[data-f="${f}"]`).value;
      const days = DAYS.filter(d => el.querySelector(`[data-day="${d}"]`).checked);
      const trigger = {
        interval: () => ({ on: 'interval', ms: +g('ms') || 1000 }),
        change: () => ({ on: 'change', attribute: g('attribute') }),
        tag: () => ({ on: 'change', attribute: g('tag').trim().replace(/^[^.]*$/, '$&.') }),
        // All days, or none, is every day.
        time: () => ({ on: 'time', at: g('at').split(/[,;\s]+/).filter(Boolean), ...(days.length % 7 ? { days } : {}) }),
        start: () => ({ on: 'start' }),
        shared: () => ({ on: 'shared' }),
      }[g('on')]();
      return { name: g('name').trim(), trigger, code: g('code'), timeout_ms: +g('timeout_ms') || 1000 };
    });
  }

  /** Names of the attributes, also of those that were just typed. */
  const names = () => effAttrs(document.querySelector('#f-parent')?.value || '').map(a => a.name)
    .concat([...document.querySelectorAll('#attrs tbody [data-f=name]')].map(i => i.value.trim()));

  /** Objects, and after the dot the attributes of that one. */
  function suggest(text) {
    const [object, attr] = text.split('.'), q = object.toLowerCase();
    const i = attr !== undefined && find('instances', object);
    if (i) return effAttrs(i.template).map(a => `${object}.${a.name}`);
    return list('instances').filter(o => o.name.toLowerCase().includes(q)).slice(0, 50).map(o => o.name + '.');
  }

  let last = null;
  function wire() {
    document.querySelectorAll('#scripts [data-s]').forEach(el => {
      const q = s => el.querySelector(s), area = q('[data-f=code]');
      SkipperScriptEditor.attach(area, { attributes: names });
      area.addEventListener('focus', () => { last = area; });
      q('[data-f=on]').onchange = ev => {
        const on = ev.target.value;
        el.querySelectorAll('[data-on]').forEach(x => { x.hidden = x.dataset.on !== on; });
        q('[data-not]').hidden = on === 'shared';
      };
      const name = q('[data-f=name]'), says = () => { q('[data-import]').textContent = `from shared.${name.value.trim() || '…'} import …`; };
      name.addEventListener('input', says); says();
      const tag = q('[data-f=tag]');
      tag.addEventListener('input', () => { document.querySelector('#script-tags').innerHTML = suggest(tag.value).map(n => `<option value="${esc(n)}">`).join(''); });
    });
    document.querySelectorAll('#scripts [data-insert]').forEach(b => b.onclick = () => {
      if (b.closest('#editor.locked')) return;
      const area = last?.isConnected ? last : document.querySelector('#scripts [data-f=code]');
      area?.insertText(b.dataset.insert);
    });
    const add = document.querySelector('#add-internal');
    if (add) add.onclick = () => { readForm('templates'); S.draft.attributes.push({ name: '', data_type: 'REAL', access: 'read', historize: true, io: null, internal: {}, alarms: [] }); renderEditor(); };
  }

  // The address field takes `:= 5` for a tag that Skipper keeps itself, as an initial value
  // is written in a PLC.
  const internal = {
    text: v => (':= ' + (v.initial || '')).trim(),
    read: text => {
      const m = /^:=\s*(.*)$/.exec(text.trim());
      return m && (m[1] ? { initial: m[1] } : {});
    },
  };

  window.SkipperScripts = { html, read, wire, internal };
})();
