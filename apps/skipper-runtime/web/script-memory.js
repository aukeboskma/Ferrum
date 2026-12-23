// Shows what a script remembers (`state`), and empties it. A button with
// data-script-memory="<object>.<script>" opens it.
(function () {
  'use strict';
  const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  let box = null, script = '', timer = 0;

  function dialog() {
    if (box) return box;
    box = document.createElement('dialog');
    box.style.cssText = 'width:min(640px,92vw);border:1px solid var(--line);border-radius:8px;background:var(--panel);color:var(--text);padding:16px';
    box.innerHTML = '<h3 style="margin:0 0 4px"></h3><p class="muted" style="margin:0 0 8px"></p><pre style="max-height:50vh;overflow:auto;margin:0;white-space:pre-wrap;overflow-wrap:anywhere"></pre>' +
      '<p role="alert" style="margin:8px 0;color:var(--bad)"></p><div style="display:flex;gap:8px;justify-content:flex-end"><button class="btn" data-empty></button><button class="btn" data-close></button></div>';
    box.addEventListener('close', () => clearInterval(timer));
    box.querySelector('[data-close]').onclick = () => box.close();
    box.querySelector('[data-empty]').onclick = empty;
    document.body.appendChild(box);
    return box;
  }
  const url = () => '/api/scripts/memory?script=' + encodeURIComponent(script);
  const fail = text => { box.querySelector('[role=alert]').textContent = text; };

  async function load() {
    const asked = script;
    try {
      const r = await fetch(url(), { cache: 'no-store' });
      if (!r.ok) throw new Error(await r.text() || r.status);
      const m = await r.json();
      if (asked !== script) return;
      const none = !Object.keys(m.state).length;
      box.querySelector('pre').textContent = none ? T('script_memory.none') : JSON.stringify(m.state, null, 2);
      box.querySelector('p.muted').textContent = m.changed_at && !none ? T('script_memory.changed', { time: I18n.dateTime(m.changed_at) }) : '';
      fail('');
    } catch (e) { fail(e.message); }
  }
  async function empty() {
    if (!confirm(T('script_memory.empty_confirm', { script }))) return;
    try {
      const r = await fetch(url(), { method: 'DELETE' });
      if (!r.ok) throw new Error(await r.text() || r.status);
      setTimeout(load, 500);   // it is stored a moment later
    } catch (e) { fail(e.message); }
  }

  /** `may`: the user may empty it. */
  window.SkipperScriptMemory = {
    button: id => `<button class="btn" data-script-memory="${esc(id)}">${esc(T('script_memory.show'))}</button>`,
    may: false,
  };
  document.addEventListener('click', e => {
    const b = e.target.closest?.('[data-script-memory]'); if (!b) return;
    script = b.dataset.scriptMemory;
    const d = dialog();
    d.querySelector('h3').textContent = T('script_memory.title', { script });
    d.querySelector('pre').textContent = '';
    d.querySelector('[data-close]').textContent = T('script_memory.close');
    const w = d.querySelector('[data-empty]');
    w.textContent = T('script_memory.empty'); w.hidden = !window.SkipperScriptMemory.may;
    if (w.hidden) w.style.display = 'none'; else w.style.display = '';
    d.showModal(); load();
    clearInterval(timer); timer = setInterval(load, 2000);
  });
})();
