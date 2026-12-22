// Ferrum session helper for every screen. Load right after /i18n.js:
//   <script src="/session.js"></script>
// - puts a "Log out" button next to the user name (#who) in the header;
// - sends the browser to the login screen when a call answers 401 (session ended).
(function () {
  "use strict";
  const toLogin = () => {
    if (location.pathname === '/login') return;
    location.href = '/login?next=' + encodeURIComponent(location.pathname + location.search);
  };

  // Name and kind of the environment in the header (/environment.js).
  document.head.append(Object.assign(document.createElement('script'), { src: '/environment.js' }));

  const who = document.getElementById('who');
  if (who && !document.getElementById('logout')) {
    const span = document.createElement('span');
    span.innerHTML = '<button type="button" id="logout" class="logout" data-i18n="session.logout">Log out</button>';
    const b = span.firstChild;
    b.style.cssText = 'font:inherit;font-size:12px;background:none;border:1px solid currentColor;border-radius:6px;padding:1px 8px;cursor:pointer;color:inherit;opacity:.8;margin-left:6px;white-space:nowrap';
    b.addEventListener('click', async () => {
      try { await fetch('/api/logout', { method: 'POST', credentials: 'same-origin' }); } catch { /* go anyway */ }
      location.href = '/login';
    });
    who.after(b);
  }

  // Same-origin API calls that answer 401 mean the session is over.
  const orig = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const r = await orig(input, init);
    if (r.status === 401) {
      const url = new URL(typeof input === 'string' ? input : input.url, location.href);
      if (url.origin === location.origin && url.pathname !== '/api/login') toLogin();
    }
    return r;
  };
})();
