// Messages for the operators, on every screen: a button with the number of unread ones next to
// "Log out", and on the operator screens a card with the newest. Loaded by /session.js.
// Also tells the displays (/hmi/package.js) when operators got other visuals:
//   addEventListener('skipper-revision', ev => ev.detail)   on every answer
(function () {
  'use strict';
  const framed = window.top !== window;
  // A screen inside another one: the outer screen shows the messages.
  if (framed && location.pathname !== '/hmi') return;
  const EVERY = 10000, LATER = 'skipper.notices.later';
  const CARD = /^\/(|hmi|alarms|trend|batches|recipes|station(\/.*)?)$/.test(location.pathname);
  let button = null, card = null, unread = [], timer = 0;

  const el = (name, props, ...kids) => { const n = Object.assign(document.createElement(name), props); n.append(...kids); return n; };
  const later = () => Number(sessionStorage.getItem(LATER) || 0);
  const others = new BroadcastChannel('skipper-notices');
  others.onmessage = () => look();

  async function read(ids) {
    const r = await fetch('/api/notices/read', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ ids }) });
    if (!r.ok) throw new Error(await r.text());
    others.postMessage('read'); await look();
  }

  function draw() {
    if (button) {
      const n = unread.length, b = button.querySelector('b');
      b.textContent = n || ''; b.hidden = !n;
      button.title = n ? T('notices.unread', { count: n }) : T('notices.title');
      button.setAttribute('aria-label', button.title);
    }
    const n = CARD && unread.find(x => x.id > later());
    if (!n) { card?.remove(); card = null; return; }
    if (card?.dataset.id === String(n.id)) return;
    card?.remove();
    const color = n.important || n.kind === 'rollback' ? '#a15c07' : '#2457c5';
    const btn = (text, onclick, main) => el('button', { type: 'button', textContent: text, onclick, style: `font:inherit;font-size:13px;border-radius:6px;padding:6px 14px;cursor:pointer;border:1px solid ${main ? color : 'var(--line,#dde1e6)'};background:${main ? color : 'none'};color:${main ? '#fff' : 'inherit'}` });
    const seen = btn(T('notices.seen'), () => { seen.disabled = true; read([n.id]).catch(() => { seen.disabled = false; }); }, true);
    card = el('section', { style: `position:fixed;right:16px;bottom:56px;z-index:40;width:380px;max-width:calc(100vw - 32px);max-height:60vh;overflow:auto;background:var(--panel,#fff);color:var(--text,#1d2329);border:1px solid var(--line,#dde1e6);border-left:5px solid ${color};border-radius:8px;box-shadow:0 8px 24px rgb(var(--shade, 0 0 0) / .3);padding:12px 14px;font:14px/1.45 system-ui,sans-serif` },
      el('div', { textContent: `${T('notices.kind.' + n.kind)} · ${I18n.dateTime(n.at)}`, style: 'font-size:12px;opacity:.75' }),
      el('strong', { textContent: n.title, style: 'display:block;font-size:16px;margin:2px 0 4px' }),
      el('div', { textContent: n.body, style: 'white-space:pre-wrap;overflow-wrap:anywhere' }),
      el('div', { style: 'display:flex;gap:8px;margin-top:10px;align-items:center;flex-wrap:wrap' }, seen,
        btn(T('notices.later'), () => { sessionStorage.setItem(LATER, Math.max(...unread.map(x => x.id))); draw(); }),
        el('a', { href: '/notices#n' + n.id, textContent: n.count ? T('notices.details', { count: n.count }) : T('notices.all'), style: 'margin-left:auto;color:inherit' })));
    card.dataset.id = n.id; card.id = 'notice-card'; card.setAttribute('role', 'status');
    document.body.append(card);
  }

  async function look() {
    clearTimeout(timer);
    let again = true;
    try {
      const r = await fetch('/api/notices/state', { cache: 'no-store' });
      if (r.ok) {
        const s = await r.json();
        again = s !== null;   // no configuration database
        if (s) {
          dispatchEvent(new CustomEvent('skipper-revision', { detail: s.revision }));
          if (!framed) { unread = s.unread; draw(); }
        }
      } else again = r.status !== 401;
    } catch { /* the next time */ }
    clearTimeout(timer);
    if (again) timer = setTimeout(look, EVERY);
  }
  window.SkipperNotices = { look, read };

  (function start() {   // the screen itself loads the texts
    if (!(window.I18n && I18n.has('notices.title'))) return void setTimeout(start, 100);
    const logout = document.getElementById('logout');
    if (logout && !framed) {
      button = el('a', { id: 'notices', href: '/notices' });
      button.innerHTML = '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true" style="flex:none"><path d="M4 5h16v11H11l-5 4v-4H4z"/></svg><b hidden style="background:#b42318;color:#fff;border-radius:99px;padding:0 6px;font-size:12px;line-height:16px;margin-left:4px"></b>';
      button.style.cssText = 'border:1px solid currentColor;border-radius:6px;padding:1px 7px;height:22px;color:inherit;opacity:.85;margin-left:6px;display:inline-flex;align-items:center;vertical-align:middle;text-decoration:none';
      logout.before(button);
    }
    look();
  })();
})();
