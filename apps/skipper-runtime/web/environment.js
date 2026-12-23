// Shows on every screen in which environment you are, so a simulation is never mistaken
// for the plant. Loaded by /session.js and by the login screen. A click on the name goes
// to the list of environments.
(function () {
  'use strict';
  if (window.top !== window) return;   // a screen inside another screen
  const COLORS = { simulation: '#7a3fc4', test: '#a15c07', production: '#1f7a3d' };

  function texts() {   // the screen itself loads the texts
    return new Promise(done => {
      const until = Date.now() + 5000;
      (function wait() {
        if ((window.I18n && I18n.has('envs.title')) || Date.now() > until) done(); else setTimeout(wait, 50);
      })();
    });
  }

  function url(env) {
    const u = new URL('/environments', location.href);
    if (env.manager_port) u.port = env.manager_port;
    return u.href;
  }

  async function show() {
    const r = await fetch('/api/environment');
    if (!r.ok) return;
    const env = await r.json();
    await texts();
    const color = COLORS[env.kind] || '#66707a';
    const login = document.getElementById('env');
    const a = document.createElement(login ? 'span' : 'a');
    a.id = 'env-name';
    if (!login) { a.href = url(env); a.title = T('envs.all'); }
    const kind = env.kind ? T('envs.kind.' + env.kind) : '';
    a.textContent = kind && kind.toLowerCase() !== env.name.toLowerCase() ? `${env.name} · ${kind}` : env.name;
    a.style.cssText = `display:inline-block;background:${color};color:#fff;border-radius:6px;padding:2px 9px;font-size:12px;font-weight:600;text-decoration:none;white-space:nowrap`;
    if (login) { login.append(a); login.style.margin = '6px 0 10px'; }
    else {
      const h = document.querySelector('header h1');
      if (env.kind === 'simulation' && h && location.pathname !== '/simulation') {
        const l = Object.assign(document.createElement('a'), { href: '/simulation', textContent: T('simload.open'), title: T('simload.title') });
        l.style.cssText = `color:${color};font-size:12px;white-space:nowrap`;
        h.after(l);
      }
      if (h) h.after(a); else { a.style.cssText += ';position:fixed;right:8px;top:8px;z-index:50'; document.body.append(a); }
    }
    if (env.kind === 'simulation' || env.kind === 'test') (document.querySelector('header') || document.body).style.borderTop = `3px solid ${color}`;
    document.title = `${env.name} · ${document.title}`;
  }
  show().catch(() => { /* the screen works without it */ });
})();
