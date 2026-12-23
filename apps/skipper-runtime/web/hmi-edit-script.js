// Display editor: script fields (see hmi-script.js). The click action `script` uses
// field type 'script'; with nothing selected the display gets "Script on open" and
// "Script on close".
'use strict';
(() => {
  document.head.append(h('style', {}, `
  .props textarea.script { font:12px/1.45 ui-monospace, Consolas, monospace; white-space:pre; tab-size:2; min-height:90px; resize:vertical; }
  .props .row:has(textarea.script) { display:block; }
  .props .row:has(textarea.script) > label { display:block; margin:2px 0 4px; }
  .props textarea.script { width:100%; box-sizing:border-box; }
  .props .script-ref { font:11px/1.4 ui-monospace, Consolas, monospace; color:var(--muted); white-space:pre-wrap; margin:4px 0 0; }
  `));

  // A textarea with a live check; it only saves a script that parses.
  window.scriptInput = function (cur, commit) {
    const ta = h('textarea', { class: 'script', rows: 6, spellcheck: false, placeholder: T('hmie.script.eg') }, cur ?? '');
    const msg = h('div', { class: 'help' }, T('hmie.script.help'));
    const test = () => { const err = ta.value.trim() ? SkipperScript.check(ta.value) : null; ta.style.borderColor = err ? 'var(--bad)' : ''; msg.textContent = err ? T('hmie.script.error', { msg: err }) : T('hmie.script.help'); msg.classList.toggle('err', !!err); return err; };
    ta.oninput = test;
    ta.onkeydown = ev => { if (ev.key === 'Tab') { ev.preventDefault(); const p = ta.selectionStart; ta.setRangeText('  ', p, ta.selectionEnd, 'end'); } };
    ta.onchange = () => { if (test()) return; commit(ta.value.trim() ? ta.value.replace(/\s+$/, '') : undefined); };
    const ref = h('details', {}, h('summary', { class: 'help' }, T('hmie.script.ref_title')), h('pre', { class: 'script-ref' }, T('hmie.script.ref')));
    return h('div', { style: 'flex:1;min-width:0' }, ta, msg, ref);
  };

  const origProps = window.renderProps;
  window.renderProps = function (...a) {
    const r = origProps.apply(this, a);
    if (doc && kind === 'display' && !sel.size) {
      const box = $('#props'), stats = [...box.querySelectorAll('h4')].pop();
      const part = [h('h4', {}, T('hmie.script.doc_title'))];
      part.push(...field(doc, ['onOpen', T('hmie.script.on_open'), 'script'], () => {}, T('hmie.script.on_open_help')));
      part.push(...field(doc, ['onClose', T('hmie.script.on_close'), 'script'], () => {}));
      part.push(...field(doc, ['scriptConfirm', T('hmie.confirm'), 'check', { defaultOn: true }], () => {}, T('hmie.script.confirm_help')));
      if (stats) stats.before(...part); else box.append(...part);
    }
    return r;
  };
})();
