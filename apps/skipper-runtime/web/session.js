// Skipper session helper for every screen. Load right after /i18n.js:
//   <script src="/session.js"></script>
// - puts a "Log out" button next to the user name (#who) in the header;
// - sends the browser to the login screen when a call answers 401 (session ended).
(function () {
  "use strict";
  // A pane of a workstation screen (/station): the whole monitor goes to the login screen.
  const pane = window.frameElement?.dataset.skipperPane;
  const page = pane ? window.top : window;
  const toLogin = () => {
    if (page.location.pathname === '/login') return;
    page.location.href = '/login?next=' + encodeURIComponent(page.location.pathname + page.location.search + page.location.hash);
  };
  if (pane) document.head.append(Object.assign(document.createElement('script'), { src: '/station-pane.js' }));

  // Logging out on one monitor logs out the others too: they share the session.
  const others = new BroadcastChannel('skipper-session');
  others.onmessage = ev => { if (ev.data === 'logout') toLogin(); };

  // Name and kind of the environment in the header (/environment.js).
  document.head.append(Object.assign(document.createElement('script'), { src: '/environment.js' }));
  // Messages for the operators.
  document.head.append(Object.assign(document.createElement('script'), { src: '/notices.js' }));
  // On a screen server: which servers do not answer.
  document.head.append(Object.assign(document.createElement('script'), { src: '/links.js' }));

  const who = document.getElementById('who');
  if (who && !document.getElementById('logout')) {
    const span = document.createElement('span');
    span.innerHTML = '<button type="button" id="logout" class="logout" data-i18n="session.logout">Log out</button>';
    const b = span.firstChild;
    b.style.cssText = 'font:inherit;font-size:12px;background:none;border:1px solid currentColor;border-radius:6px;padding:1px 8px;cursor:pointer;color:inherit;opacity:.8;margin-left:6px;white-space:nowrap';
    b.addEventListener('click', async () => {
      try { await fetch('/api/logout', { method: 'POST', credentials: 'same-origin' }); } catch { /* go anyway */ }
      others.postMessage('logout');
      location.href = '/login';
    });
    who.after(b);
  }
  // Help about this screen: the button "?" and F1.
  document.head.append(Object.assign(document.createElement('script'), { src: '/help-button.js', async: false }));
  // The button "Tour" in a footer below this screen.
  document.head.append(Object.assign(document.createElement('script'), { src: '/tour.js', async: false }));
  // Camera button and keys (/screenshot.js), next to the button above: in this order on every screen.
  document.head.append(Object.assign(document.createElement('script'), { src: '/screenshot.js', async: false }));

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
