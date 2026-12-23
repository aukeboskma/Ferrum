// On a screen server: says on every screen which server pair does not answer, because the
// values and alarms of its PLCs are then the last known ones. Loaded by /session.js.
(function () {
  'use strict';
  if (window.top !== window) return;   // a screen inside another screen
  const EVERY = 3000;
  let bar = null;

  function show(text) {
    if (!text) { if (bar) bar.hidden = true; return; }
    if (!bar) {
      bar = document.createElement('div');
      bar.id = 'links-bar';
      bar.setAttribute('role', 'alert');
      bar.style.cssText = 'background:#b42318;color:#fff;padding:5px 14px;font-size:13px;font-weight:600';
      const h = document.querySelector('header');
      if (h) h.after(bar); else document.body.prepend(bar);
    }
    if (bar.textContent !== text) bar.textContent = text;
    bar.hidden = false;
  }

  async function look() {
    let again = true;
    try {
      const r = await fetch('/api/links');
      if (r.ok) {
        const nodes = await r.json();
        again = nodes !== null;   // this server reads the PLCs itself
        const names = f => (nodes || []).filter(f).map(n => n.node).join(', ');
        const down = names(n => !n.ok && !n.scripts), scripts = names(n => !n.ok && n.scripts);
        const waits = (nodes || []).flatMap(n => n.waits_for).join(', ');
        show([down && T('links.down', { nodes: down }), scripts && T('links.scripts', { nodes: scripts }),
          waits && T('links.scripts_wait', { nodes: waits })].filter(Boolean).join(' '));
      } else again = r.status !== 401;
    } catch {
      show(T('links.self'));
    }
    if (again) setTimeout(look, EVERY);
  }

  (function start() {   // the screen itself loads the texts
    if (window.I18n && I18n.has('links.down')) look(); else setTimeout(start, 100);
  })();
})();
