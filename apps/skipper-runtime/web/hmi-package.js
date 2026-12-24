// Packages in the viewer (docs/packages.md). Loaded by hmi.html after /session.js and before
// everything that reads visuals.
//
// 1. Test mode, /hmi?package=<id>: the visuals of a package that operators do not have yet,
//    with live values. It holds for this browser tab until it is stopped or the package is
//    finished. All requests for visuals get the package, so menus, popups and faceplates are
//    those of the package too. On a real PLC commands are blocked until the tester allows them.
// 2. Operators: when a package is published or rolled back, open displays read themselves
//    again as soon as nobody is busy with them.
'use strict';
(() => {
  const KEY = 'skipper.package', NOW = 'skipper.package.now';
  const el = (name, props, ...kids) => { const n = Object.assign(document.createElement(name), props); n.append(...kids); return n; };
  const inner = window.fetch;

  // ---------------------------------------------------------------- test mode
  const want = new URLSearchParams(location.search).get('package');
  // A pane of a workstation is for operating: never in test mode.
  const allowed = !window.frameElement;
  if (allowed && want !== null) {
    if (/^\d+$/.test(want)) sessionStorage.setItem(KEY, want); else sessionStorage.removeItem(KEY);
    sessionStorage.removeItem(NOW);
  }
  const id = allowed ? sessionStorage.getItem(KEY) : null;
  const now = !!id && sessionStorage.getItem(NOW) === '1';   // look at what operators have
  let info = null, open_ = false, bar = null;

  function stop(to) { sessionStorage.removeItem(KEY); sessionStorage.removeItem(NOW); location.href = to || '/packages?id=' + id; }

  const VISUALS = /^\/api\/hmi\/(list|doc|library)$/;
  // What a tester may do while commands are blocked: nothing of this reaches the plant.
  const HARMLESS = /^\/api\/(packages|notices|screenshots|logout)(\/|$)/;
  const refuse = text => new Response(text, { status: 423 });
  if (id) window.fetch = (input, init = {}) => {
    const url = new URL(typeof input === 'string' ? input : input.url, location.href);
    if (url.origin !== location.origin) return inner(input, init);
    if (VISUALS.test(url.pathname) && !now) { url.searchParams.set('package', id); return inner(url.href, init); }
    if ((init.method || 'GET').toUpperCase() !== 'GET' && !HARMLESS.test(url.pathname)) {
      // Not a version of anything: operators would have it at once.
      if (url.pathname === '/api/hmi/objects') return Promise.resolve(refuse(T('packages.test.not_here')));
      if (!open_) return Promise.resolve(refuse(T('packages.test.blocked')));
      if (url.pathname === '/api/write') {
        const b = JSON.parse(init.body);
        b.via = [b.via, `test package ${id}`].filter(Boolean).join(' · ');
        init = { ...init, body: JSON.stringify(b) };
      }
    }
    return inner(input, init);
  };

  function draw() {
    if (!bar) {
      document.head.append(el('style', { textContent: `
        #test-bar { display:flex; gap:8px 14px; align-items:center; flex-wrap:wrap; padding:6px 16px; background:#5b2a91; color:#fff; font-size:13px; border-bottom:4px solid; border-image:repeating-linear-gradient(135deg, #ffd23f 0 12px, #1d2329 12px 24px) 4; }
        #test-bar b { font-size:14px; } #test-bar .chip { background:#ffd23f; color:#1d2329; font-weight:700; border-radius:4px; padding:1px 8px; letter-spacing:.06em; }
        #test-bar .plc { font-weight:600; } #test-bar .plc.real { background:#b42318; border-radius:4px; padding:2px 8px; }
        #test-bar .grow { flex:1; } #test-bar button, #test-bar select { font:inherit; border-radius:6px; border:1px solid rgba(255,255,255,.55); background:rgba(255,255,255,.12); color:#fff; padding:3px 10px; cursor:pointer; }
        #test-bar select option { color:#1d2329; background:#fff; }` }));
      bar = el('div', { id: 'test-bar' }); bar.setAttribute('role', 'status');
      document.querySelector('header').after(bar);
    }
    const button = (text, onclick) => el('button', { type: 'button', textContent: text, onclick });
    const plc = el('span', { className: 'plc' + (open_ && !info.simulation ? ' real' : ''), textContent: T(info.simulation ? 'packages.test.simulation' : open_ ? 'packages.test.real' : 'packages.test.locked') });
    const displays = info.items.filter(i => i.kind === 'display');
    const go = el('select', { onchange: () => { if (go.value) window.open(go.value); go.value = ''; } }, new Option(T('packages.test.displays', { count: displays.length }), ''), ...displays.map(d => new Option(d.title, d.name)));
    go.setAttribute('aria-label', T('packages.test.displays', { count: displays.length }));
    bar.replaceChildren(el('span', { className: 'chip', textContent: 'TEST' }), el('b', { textContent: info.title }),
      el('span', { textContent: T(now ? 'packages.test.as_operator' : 'packages.test.unseen') }), plc,
      ...(info.simulation ? [] : [button(T(open_ ? 'packages.test.lock' : 'packages.test.unlock'), () => { if (open_ || confirm(T('packages.test.unlock_ask'))) { open_ = !open_; draw(); } })]),
      el('span', { className: 'grow' }), ...(displays.length ? [go] : []),
      button(T(now ? 'packages.test.show_new' : 'packages.test.show_old'), () => { if (now) sessionStorage.removeItem(NOW); else sessionStorage.setItem(NOW, '1'); location.reload(); }),
      button(T('packages.do.tested_ok'), () => result('tested_ok')), button(T('packages.do.tested_bad'), () => result('tested_bad')),
      button(T('packages.test.stop'), () => stop()));
  }
  async function result(action) {
    const comment = prompt(T('packages.help.' + action)); if (comment === null) return;
    const where = docName ? `[${docName}] ` : '';
    if (action === 'tested_bad' && !comment.trim()) return toast(T('packages.err.reason'));
    const r = await inner(`/api/packages/${id}/status`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ action, rev: info.rev, comment: where + comment }) });
    toast(r.ok ? T('packages.test.noted') : (await r.json().catch(() => null))?.errors?.join('; ') || r.status);
  }
  async function check() {
    let r; try { r = await inner(`/api/packages/${id}/test`, { cache: 'no-store' }); } catch { return void setTimeout(check, 5000); }
    if ([403, 404, 410].includes(r.status)) return stop(r.status === 410 ? undefined : '/hmi');
    if (r.ok) {
      const first = !info; info = await r.json();
      if (first && info.simulation) open_ = true;
      const text = JSON.stringify([info.title, info.items]);
      if (first) draw();
      else if (text !== check.last) return location.reload();   // somebody saved a new version
      check.last = text;
    }
    setTimeout(check, 10000);
  }

  // ---------------------------------------------------------------- operators
  let revision = null, waiting = false, touched = 0, refresh = null;
  for (const t of ['pointerdown', 'keydown', 'wheel']) addEventListener(t, () => { touched = Date.now(); }, { capture: true, passive: true });
  const busy = () => openFps.size > 0 || Date.now() - touched < 5000 || !!document.querySelector('dialog[open], .menu, .lay-page');
  function attempt() {
    if (!busy()) return location.reload();
    if (!refresh) {
      refresh = el('div', { className: 'banner', id: 'refresh-bar', style: 'display:flex;gap:12px;align-items:center;font-size:13px' },
        el('span', { textContent: T('packages.renewed') }), el('button', { type: 'button', className: 'btn', textContent: T('packages.refresh'), onclick: () => location.reload() }));
      document.querySelector('.wrap').before(refresh);
    }
    setTimeout(attempt, 1000);
  }
  addEventListener('skipper-revision', ev => {
    if (revision === null) revision = ev.detail;
    if (ev.detail === revision || waiting || id) return;
    waiting = true; attempt();
  });
  addEventListener('load', () => {
    if (window.frameElement) return;   // a pane may open it on another monitor
    const open = window.open;
    // Never a new display with symbols and faceplates of before.
    window.open = (name, version) => { if (waiting && !version) { location.href = '/hmi?d=' + encodeURIComponent(name); return Promise.resolve(); } return open(name, version); };
  });

  if (id) (function start() { if (window.I18n?.has('packages.title')) check(); else setTimeout(start, 50); })();
})();
