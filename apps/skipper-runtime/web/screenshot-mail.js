// Mail a screenshot: a small window with addresses and a text. Loaded by /screenshot.js when
// somebody asks for it. The server sends the mail, see docs/screenshots.md.
window.SkipperShotMail = (() => {
  'use strict';
  const el = (tag, attrs, ...kids) => { const n = document.createElement(tag); Object.assign(n, attrs); n.append(...kids); return n; };
  document.head.append(el('style', { textContent: `
    #shot-mail { width:min(440px,94vw); padding:16px; background:var(--panel,#fff); color:var(--text,#1d2329); border:1px solid var(--line,#dde1e6); border-radius:10px; font:14px/1.4 system-ui,"Segoe UI",sans-serif; }
    #shot-mail::backdrop { background:rgba(0,0,0,.35); }
    #shot-mail h3 { margin:0 0 12px; font-size:16px; } #shot-mail label { display:block; margin-bottom:3px; font-size:12px; color:var(--muted,#66707a); }
    #shot-mail input, #shot-mail textarea { width:100%; box-sizing:border-box; margin:0; font:inherit; color:inherit; background:var(--bg,#f4f5f7); border:1px solid var(--line,#dde1e6); border-radius:6px; padding:6px 8px; }
    #shot-mail .hint { margin:3px 0 12px; font-size:12px; color:var(--muted,#66707a); }
    #shot-mail .msg { min-height:1.4em; margin:8px 0; white-space:pre-wrap; overflow-wrap:anywhere; } #shot-mail .bad { color:var(--bad,#b42318); }
    #shot-mail .row { display:flex; gap:8px; justify-content:flex-end; }
    #shot-mail button { font:inherit; color:inherit; background:none; border:1px solid var(--line,#dde1e6); border-radius:6px; padding:6px 14px; cursor:pointer; }
    #shot-mail .go { background:var(--accent-fill, var(--accent,#2457c5)); border-color:var(--accent-fill, var(--accent,#2457c5)); color:#fff; } #shot-mail button:disabled { opacity:.5; cursor:default; }` }));

  async function api(path, body) {
    const r = await fetch(path, body && { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    if (!r.ok) throw new Error(await r.text() || r.status);
    return r.json();
  }

  // `s`: the screenshot, { id, title, note }.
  async function open(s) {
    const set = await api('/api/screenshots/mail');
    const dlg = el('dialog', { id: 'shot-mail' });
    dlg.dataset.noShot = '';
    dlg.addEventListener('close', () => dlg.remove());
    dlg.addEventListener('keydown', ev => ev.stopPropagation()); // no keys of the page behind it
    const close = el('button', { type: 'button', textContent: T('common.close'), onclick: () => dlg.close() });
    const msg = el('div', { className: 'msg' }); msg.setAttribute('role', 'status');
    const say = (text, bad) => { msg.textContent = text; msg.classList.toggle('bad', !!bad); };
    const head = el('h3', { textContent: T('shot.mail.title', { title: s.title }) });
    if (!set.enabled) {
      dlg.append(head, el('p', { textContent: T('shot.mail.off') }), el('div', { className: 'row' }, close));
    } else {
      const names = el('datalist', { id: 'shot-mail-names' }, ...set.recent.map(a => el('option', { value: a })));
      const to = el('input', { id: 'shot-mail-to', type: 'email', multiple: true, required: true, autocomplete: 'off', spellcheck: false });
      to.setAttribute('list', names.id);
      const text = el('textarea', { id: 'shot-mail-text', rows: 4, maxLength: 2000, value: s.note || '' });
      const go = el('button', { className: 'go', textContent: T('shot.mail.send') });
      const form = el('form', {}, head,
        el('label', { htmlFor: to.id, textContent: T('shot.mail.to') }), to, names,
        el('div', { className: 'hint', textContent: set.domains.includes('*') ? T('shot.mail.to_help') : T('shot.mail.to_help') + ' ' + T('shot.mail.domains', { list: set.domains.join(', ') }) }),
        el('label', { htmlFor: text.id, textContent: T('shot.mail.text') }), text, msg, el('div', { className: 'row' }, close, go));
      form.onsubmit = async ev => {
        ev.preventDefault(); go.disabled = true; say(T('shot.mail.sending'));
        try {
          const r = await api(`/api/screenshots/${s.id}/mail`, { to: to.value.split(/[,;\s]+/), text: text.value, lang: I18n.lang });
          if (!r.failed.length) { form.replaceChildren(head, el('p', { textContent: T('shot.mail.sent', { to: r.sent.join(', ') }) }), el('div', { className: 'row' }, close)); close.focus(); return; }
          // Only the wrong ones stay, to correct and send again.
          to.value = r.failed.map(f => f.to).join(', ');
          say([...(r.sent.length ? [T('shot.mail.sent', { to: r.sent.join(', ') })] : []), ...r.failed.map(f => T('shot.mail.failed', { to: f.to, msg: f.error }))].join('\n'), true);
        } catch (e) { say(T('common.error', { msg: e.message }), true); }
        go.disabled = false;
      };
      dlg.append(form);
    }
    document.body.append(dlg);
    dlg.showModal();
  }
  return { open };
})();
