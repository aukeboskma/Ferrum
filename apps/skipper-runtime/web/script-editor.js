// Colours, line numbers and indenting for a textarea with a Python script. The textarea
// stays what it is, with its value, its `input` events and `readOnly`; the colours are a
// layer behind it. Tab indents; Esc and then Tab goes to the next field.
//
//   SkipperScriptEditor.attach(textarea, { attributes: () => ['PV', 'SP'] })
//   SkipperScriptEditor.tokens(code)  ->  [{ kind, text }]
(function () {
  'use strict';
  const set = s => new Set(s.split(' '));
  const KEYWORDS = set('False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield');
  const BUILTINS = set('abs all any bool dict enumerate float int isinstance len list max min print range reversed round set sorted str sum tuple zip Exception ValueError TypeError KeyError ZeroDivisionError AttributeError');
  const OWN = set('me state first_scan tag write quality is_good history history_stats log warn error run shared math time HistoryError ProcedureError');
  const TOKEN = /(#[^\n]*)|((?:[rbuf]|rb|br|rf|fr)?(?:"""[\s\S]*?(?:"""|$)|'''[\s\S]*?(?:'''|$)|"(?:\\[\s\S]|[^"\\\n])*"?|'(?:\\[\s\S]|[^'\\\n])*'?))|((?:0[xob][\da-f_]+|(?:\d[\d_]*\.?[\d_]*|\.\d[\d_]*)(?:e[+-]?\d+)?))|(@?[\p{L}_][\p{L}\p{N}_]*)/giu;

  /** The code in pieces that together are the code again. */
  function tokens(code) {
    const out = [];
    let at = 0, before = '', object = '';
    const push = (kind, text) => { if (text) out.push({ kind, text }); };
    for (const m of code.matchAll(TOKEN)) {
      const gap = code.slice(at, m.index);
      push('', gap);
      at = m.index + m[0].length;
      const [text, comment, string, number, word] = m;
      const member = gap === '.' ? before : '';
      let kind = '';
      if (comment) kind = 'comment';
      else if (string) kind = 'string';
      else if (number) kind = 'number';
      else if (word.startsWith('@')) kind = 'def';
      else if (member) kind = member === 'me' && !object ? 'attribute' : '';
      else if (KEYWORDS.has(word)) kind = 'keyword';
      else if ((before === 'def' || before === 'class') && /^[ \t]+$/.test(gap)) kind = 'def';
      else if (OWN.has(word)) kind = 'own';
      else if (BUILTINS.has(word)) kind = 'builtin';
      push(kind, text);
      object = member; before = word || '';
    }
    push('', code.slice(at));
    return out;
  }

  const css = `
    .sc { --sc-keyword:#a626a4; --sc-string:#2e7d32; --sc-comment:#6b7580; --sc-number:#b0500a; --sc-own:#1f5fbf; --sc-attr:#0b7285; --sc-def:#8a5a00; --sc-builtin:#5b4bc4;
      display:flex; border:1px solid var(--line); border-radius:6px; background:var(--bg); overflow:hidden; font:12.5px/18px ui-monospace, "Cascadia Mono", Consolas, monospace; }
    @media (prefers-color-scheme: dark) { .sc { --sc-keyword:#d79bf0; --sc-string:#8fd18f; --sc-comment:#8b96a0; --sc-number:#f0a96b; --sc-own:#82b1ff; --sc-attr:#62cfe0; --sc-def:#e6c25c; --sc-builtin:#b3a7ff; } }
    .sc:focus-within { outline:2px solid var(--accent); outline-offset:-1px; }
    .sc-lines { flex:none; min-width:34px; padding:6px 6px 6px 4px; text-align:right; color:var(--muted); border-right:1px solid var(--line); overflow:hidden; user-select:none; white-space:pre; }
    .sc-box { position:relative; flex:1; min-width:0; }
    .sc-box pre, .script .sc-box textarea { position:absolute; inset:0; width:100%; height:100%; min-height:0; margin:0; padding:6px 8px; border:0; font:inherit; letter-spacing:normal; tab-size:4; white-space:pre; overflow-wrap:normal; }
    .sc-box pre { overflow:hidden; color:var(--text); }
    .script .sc-box textarea { overflow:auto; resize:none; background:transparent; color:transparent; caret-color:var(--text); outline:0; }
    .script .sc-box textarea::placeholder { color:var(--muted); }
    .sc-box textarea::selection { background:color-mix(in srgb, var(--accent) 30%, transparent); }
    ${['keyword', 'string', 'comment', 'number', 'own', 'def', 'builtin'].map(k => `.sc-${k} { color:var(--sc-${k}); }`).join(' ')}
    .sc-attribute { color:var(--sc-attr); } .sc-comment { font-style:italic; }
    .sc-unknown { text-decoration:underline wavy var(--bad); text-underline-offset:3px; }
    .sc-note { color:var(--bad); font-size:12px; min-height:0; margin-top:2px; }`;
  const LINE = 18, PAD = 12, LEAST = 7, MOST = 32;

  function attach(area, { attributes } = {}) {
    if (area.closest('.sc')) return;
    if (!document.getElementById('sc-css')) document.head.append(Object.assign(document.createElement('style'), { id: 'sc-css', textContent: css }));
    const el = (tag, cls) => Object.assign(document.createElement(tag), { className: cls || '' });
    const frame = el('div', 'sc'), lines = el('div', 'sc-lines'), box = el('div', 'sc-box'), layer = el('pre'), note = el('div', 'sc-note');
    layer.setAttribute('aria-hidden', 'true'); lines.setAttribute('aria-hidden', 'true');
    area.before(frame); frame.after(note); box.append(layer, area); frame.append(lines, box);
    area.wrap = 'off'; area.spellcheck = false; area.autocapitalize = 'off'; area.setAttribute('autocorrect', 'off');

    function draw() {
      const known = attributes ? new Set(attributes()) : null, missing = new Set();
      layer.replaceChildren(...tokens(area.value).map(({ kind, text }) => {
        if (!kind) return document.createTextNode(text);
        const s = el('span', 'sc-' + kind); s.textContent = text;
        if (kind === 'attribute' && known && !known.has(text)) { s.classList.add('sc-unknown'); missing.add(text); }
        return s;
      }), document.createTextNode('\n'));
      note.textContent = missing.size ? T('script_editor.unknown', { names: [...missing].join(', ') }) : '';
      const n = area.value.split('\n').length;
      lines.textContent = Array.from({ length: n }, (_, i) => i + 1).join('\n');
      frame.style.height = Math.min(MOST, Math.max(LEAST, n + 1)) * LINE + PAD + 'px';
      follow();
    }
    function follow() { layer.scrollTop = lines.scrollTop = area.scrollTop; layer.scrollLeft = area.scrollLeft; }

    // Through the browser, so that Ctrl+Z works.
    function replace(from, to, text) {
      area.setSelectionRange(from, to);
      const done = text ? document.execCommand('insertText', false, text) : from === to || document.execCommand('delete');
      if (!done) { area.setRangeText(text, from, to, 'end'); area.dispatchEvent(new Event('input', { bubbles: true })); }
    }
    /** Change all lines of the selection, and keep it. */
    function each(change) {
      const v = area.value, start = area.selectionStart, end = area.selectionEnd;
      const from = v.lastIndexOf('\n', start - 1) + 1;
      const last = end > start && v[end - 1] === '\n' ? end - 1 : end;
      const to = v.indexOf('\n', last) < 0 ? v.length : v.indexOf('\n', last);
      const old = v.slice(from, to), now = change(old.split('\n')).join('\n');
      if (now === old) return;
      replace(from, to, now);
      if (end > start) area.setSelectionRange(from, from + now.length);
      else area.selectionStart = area.selectionEnd = Math.max(from, start + now.length - old.length);
    }
    let leave = false;
    area.addEventListener('keydown', ev => {
      const free = leave; leave = ev.key === 'Escape';
      if (area.readOnly || area.disabled || ev.isComposing || ev.altKey) return;
      const { selectionStart: a, selectionEnd: b, value: v } = area, ctrl = ev.ctrlKey || ev.metaKey;
      if (ev.key === 'Tab' && !ctrl && !free) {
        ev.preventDefault();
        if (ev.shiftKey) each(l => l.map(x => x.replace(/^( {1,4}|\t)/, '')));
        else if (v.slice(a, b).includes('\n')) each(l => l.map(x => x && '    ' + x));
        else replace(a, b, ' '.repeat(4 - (a - v.lastIndexOf('\n', a - 1) - 1) % 4));
      } else if (ev.key === 'Enter' && !ctrl && !ev.shiftKey) {
        const line = v.slice(v.lastIndexOf('\n', a - 1) + 1, a), deeper = tokens(line).filter(t => t.kind !== 'comment').map(t => t.text).join('').trimEnd().endsWith(':');
        ev.preventDefault();
        replace(a, b, '\n' + line.match(/^[ \t]*/)[0] + (deeper ? '    ' : ''));
      } else if (ev.key === '/' && ctrl) {
        ev.preventDefault();
        each(l => l.every(x => !x.trim() || /^\s*#/.test(x)) ? l.map(x => x.replace(/^(\s*)# ?/, '$1')) : l.map(x => x.trim() ? x.replace(/^(\s*)/, '$1# ') : x));
      }
    });
    area.addEventListener('input', draw);
    area.addEventListener('focus', draw);
    area.addEventListener('scroll', follow);
    area.insertText = text => { if (area.readOnly || area.disabled) return; area.focus(); replace(area.selectionStart, area.selectionEnd, text); };
    draw();
  }

  window.SkipperScriptEditor = { attach, tokens };
})();
