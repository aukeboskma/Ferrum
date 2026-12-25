// The workspaces of Skipper: operation, analysis, recipes, engineering and administration.
// Every screen belongs to one of them. This gives the header of a screen the colour and the
// name of its workspace, a button to switch, and a menu with the screens of that workspace
// only. See docs/workspaces.md. A new screen gets a line in WORKSPACES and, right after its
// </header>, <script src="/workspaces.js"></script>: before the first paint, so that the bar
// does not flash.
(function () {
  'use strict';
  // The colours keep clear of those of alarms (red, orange, yellow) and of the kinds of
  // environment (green, purple, brown, see environment.js).
  // `all`: also for users who are not an engineer, in a workspace for engineers.
  // `also`: other addresses that belong to the same item. `sim`: only in a simulation.
  // `deploy`: goes along with engineering when that is done on another server.
  const ALL = [
    { id: 'operation', color: '#4d5965', icon: '<rect x="3" y="4" width="18" height="12" rx="1.5"/><path d="M8 20h8M12 16v4M7 11h3l2-3 2 5 1-2h2"/>',
      items: [['/hmi', 'nav.displays'], ['/alarms', 'nav.alarms'], ['/entry', 'nav.entry'], ['/#objects', 'nav.objects'], ['/notices', 'nav.notices']] },
    { id: 'analysis', color: '#0f6f80', icon: '<path d="M4 4v16h16M7 15l4-5 3 3 5-7"/>',
      items: [['/trend', 'nav.trend', { also: ['/query'] }], ['/batches', 'nav.batches'], ['/events', 'nav.events'], ['/screenshots', 'nav.screenshots'], ['/#audit', 'nav.audit', { audit: true }]] },
    { id: 'recipes', color: '#8b3a68', icon: '<path d="M6 3h9l4 4v14H6zM9 11h7M9 15h7M9 7h3"/>',
      items: [['/recipes', 'nav.recipes'], ['/parameters', 'nav.parameters'], ['/parameter-sets', 'nav.parameter_sets']] },
    { id: 'engineering', color: '#2457c5', engineer: true, icon: '<path d="M8 7l-5 5 5 5M16 7l5 5-5 5M14 4l-4 16"/>',
      items: [['/ide', 'workspace.objects_displays', { also: ['/eng', '/hmi/edit'] }], ['/io', 'nav.io'], ['/calc', 'calc.title'],
        ['/packages', 'nav.packages', { packages: true }], ['/hmi/layout', 'nav.layout'], ['/#live', 'workspace.live_tags']] },
    { id: 'administration', color: '#18212b', engineer: true, icon: '<rect x="3" y="4" width="18" height="6" rx="1.5"/><rect x="3" y="14" width="18" height="6" rx="1.5"/><path d="M7 7h.01M7 17h.01M12 7h5M12 17h5"/>',
      groups: [
        ['workspace.monitoring', [['/dashboard', 'sysv.title', { all: true }], ['/system', 'nav.system', { all: true }], ['/logs', 'nav.logs'], ['/diagnostics', 'nav.diagnostics']]],
        ['nav.nodes', [['/nodes', 'nodes.title', { deploy: true }], ['/environments', 'envs.title', { all: true }], ['/simulation', 'workspace.simulation', { sim: true }]]],
        ['workspace.access', [['/users', 'nav.users'], ['/roles', 'nav.roles'], ['/rights', 'nav.rights'], ['/directory', 'nav.directory']]],
        ['workspace.settings', [['/stations', 'nav.stations'], ['/mail', 'nav.mail'], ['/mqtt', 'nav.mqtt']]],
      ] },
  ];
  // On a screen server that leaves engineering to another server (src/engineering.rs). The live
  // tags stay as a part of the objects: the button Trend there shows them.
  const withoutEngineering = all => all.filter(w => w.id !== 'engineering').map(w => ({ ...w,
    items: w.items?.map(i => i[0] === '/#objects' ? [i[0], i[1], { also: ['/#live'] }] : i),
    groups: w.groups?.map(([title, items]) => [title, items.filter(i => !i[2]?.deploy)]) }));
  const WORKSPACES = typeof window !== 'undefined' && window.SKIPPER_ENGINEERING ? withoutEngineering(ALL) : ALL;
  const itemsOf = w => w.items || w.groups.flatMap(g => g[1]);

  // The workspace and item of an address; null for a screen without one. `/` alone has none.
  function find(path, hash) {
    const at = path === '/' ? '/' + hash : path;
    for (const w of WORKSPACES) for (const item of itemsOf(w)) if (item[0] === at || item[2]?.also?.includes(at)) return { w, item };
    return null;
  }
  // `info` is the answer of /api/info, `packages` whether the user has a right on packages.
  function allowed(w, [, , o = {}], info, packages) {
    if (info.can_engineer) return true;
    if (o.audit) return !!info.can_audit;
    if (o.packages) return !!packages;
    return !w.engineer || !!o.all;
  }
  // Where `/` goes: the workspace this user was in last, if it is still theirs.
  function start(last, info) {
    const w = WORKSPACES.find(x => x.id === last && (!x.engineer || info.can_engineer)) || WORKSPACES[0];
    return itemsOf(w)[0][0];
  }
  if (typeof module !== 'undefined') { module.exports = { WORKSPACES, withoutEngineering, itemsOf, find, allowed, start }; return; }
  if (window.top !== window) return;   // a pane of a workstation, or a tab of /ide

  const get = async path => { const r = await fetch(path); if (!r.ok) throw new Error(r.status); return r.json(); };
  const loaded = new Promise(done => document.addEventListener('DOMContentLoaded', done));   // /session.js handles a 401
  const key = user => 'skipper.workspace.' + user;
  const stored = user => { try { return localStorage.getItem(key(user)); } catch { return null; } };

  if (location.pathname === '/' && !find('/', location.hash)) {
    document.documentElement.style.visibility = 'hidden';
    loaded.then(() => get('/api/info')).then(info => location.replace(start(stored(info.user), info)),
      () => { document.documentElement.style.visibility = ''; });
    return;
  }
  const header = document.querySelector('body > header');
  if (!header || !find(location.pathname, location.hash)) return;

  const el = (tag, attrs = {}, ...kids) => {
    const n = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) if (v !== undefined) n.setAttribute(k, v);
    n.append(...kids); return n;
  };
  const icon = (w, size) => { const s = el('span', { class: 'ws-icon' }); s.innerHTML = `<svg viewBox="0 0 24 24" width="${size}" height="${size}" style="width:${size}px;height:${size}px" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${w.icon}</svg>`; return s; };
  const text = (k, tag = 'span') => el(tag, { 'data-i18n': k });

  // The header sets the colours of the screen again for what is in it, so the buttons that a
  // screen has there are readable on any workspace.
  document.head.append(el('style', {}, `
    header.ws { --panel:var(--ws); --text:#fff; --muted:#ffffffd9; --accent:#fff; --bg:#ffffff2e; --line:#ffffff66; position:sticky; top:0; z-index:30;
      height:48px; padding:0 14px; gap:12px; flex:none; background:var(--ws); color:#fff; border-bottom:0; box-sizing:border-box; }
    /* The alarm line stays below it (inline style of /alarm-line.js), and a jump to #x ends below both. */
    #alarm-line { position:sticky !important; top:var(--ws-top, 48px); } html { scroll-padding-top:100px; }
    header.ws > h1 { position:absolute; width:1px; height:1px; overflow:hidden; clip-path:inset(50%); }
    header.ws > .meta { flex-shrink:1000; min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; } header.ws > #who { flex:none; }
    header.ws > a { color:#fff; white-space:nowrap; flex:none; } header.ws > nav:not(.ws-menu) { display:flex; flex:none; }
    header.ws select { background:var(--bg); color:#fff; border:1px solid var(--line); border-radius:6px; padding:4px 6px; font:inherit; font-size:13px; }
    header.ws #notices svg { width:16px; height:16px; }
    header.ws select option { color:#1d2329; background:#fff; }
    header.ws :focus-visible { outline:2px solid #fff; outline-offset:1px; }
    .ws-logo { flex:none; line-height:0; }
    #ws-switch { display:flex; align-items:center; gap:8px; flex:none; height:36px; padding:0 11px; border:0; border-radius:7px; background:#ffffff2e; color:#fff; font:700 17px/1 system-ui, -apple-system, "Segoe UI", sans-serif; cursor:pointer; white-space:nowrap; }
    #ws-switch:hover { background:#ffffff4d; } .ws-icon { line-height:0; flex:none; }
    header.ws .ws-menu { display:flex; align-self:stretch; min-width:0; overflow-x:auto; overflow-y:hidden; scrollbar-width:none; flex:0 1 auto; }
    header.ws .ws-menu a { display:flex; align-items:center; flex:none; padding:0 10px; border:solid transparent; border-width:4px 0; border-radius:0; color:#fff; opacity:.9; text-decoration:none; white-space:nowrap; background:none; }
    header.ws .ws-menu a:hover { background:#ffffff1f; } header.ws .ws-menu a.on { opacity:1; font-weight:700; border-bottom-color:#fff; }
    #ws-panel { position:absolute; left:10px; top:52px; width:min(1040px, calc(100vw - 20px)); box-sizing:border-box; padding:12px; display:grid; grid-template-columns:repeat(auto-fit, minmax(170px, 1fr)); gap:10px;
      background:#fff; color:#1d2329; border-radius:10px; box-shadow:0 14px 44px #0007; max-height:calc(100svh - 70px); overflow:auto; }
    #ws-panel a { display:flex; flex-direction:column; gap:6px; min-height:120px; padding:13px; box-sizing:border-box; border-radius:8px; color:#fff; text-decoration:none; font-size:13px; line-height:1.35; }
    #ws-panel a:hover { box-shadow:0 0 0 2px #fff, 0 0 0 5px #18263a; } #ws-panel :focus-visible { outline:3px solid #18263a; outline-offset:2px; } #ws-panel b { font-size:17px; }
    #ws-panel p { grid-column:1/-1; margin:0; font-size:12.5px; color:#4b5a6b; }
    .ws-side { background:var(--panel); border-right:1px solid var(--line); box-sizing:border-box; padding:8px; overflow:auto; }
    .ws-side h2 { font-size:12px; margin:10px 8px 3px; padding:0; border:0; color:var(--muted); font-weight:600; }
    .ws-side a { display:block; padding:5px 9px; border-radius:6px; color:var(--text); text-decoration:none; }
    .ws-side a:hover { background:color-mix(in srgb, var(--accent) 7%, transparent); } .ws-side a.on { background:color-mix(in srgb, var(--accent) 17%, transparent); font-weight:600; }
    #ws-panel[hidden], #ws-panel [hidden], .ws-side [hidden], .ws-menu [hidden], #views { display:none !important; }
    @media (min-width:901px) { body.ws-sided { padding-left:210px; } body.ws-sided > header.ws { margin-left:-210px; } .ws-side { position:fixed; left:0; bottom:0; top:var(--ws-top, 48px); width:210px; } }
    @media (max-width:900px) { .ws-side { display:flex; border-right:0; border-bottom:1px solid var(--line); padding:4px 8px; } .ws-side h2 { display:none; } .ws-side a { flex:none; white-space:nowrap; } header.ws > .meta:not(#who) { display:none; } }
    /* A tablet or phone: the logo, the workspace and the buttons first, the screens on a line below. */
    @media (max-width:900px) {
      header.ws { height:auto; flex-wrap:wrap; gap:0 6px; padding:6px 10px 0; } header.ws::after { content:''; order:1; flex-basis:100%; }
      header.ws #ws-switch { font-size:15px; padding:0 9px; margin-right:auto; } header.ws > .spacer { display:none; }
      header.ws > button, header.ws > #notices { margin-left:0 !important; } header.ws #env-name { max-width:max(40px, calc(100vw - 345px)); overflow:hidden; text-overflow:ellipsis; }
      header.ws .ws-menu { order:2; flex:1 1 0; height:44px; } header.ws #logout, header.ws #lang { order:3; }
      header.ws > nav:not(.ws-menu) { order:4; flex:1 0 100%; overflow-x:auto; padding-bottom:6px; }
    }
    @media (max-width:600px) { header.ws > #who, header.ws > #nav-edit { display:none; } }
    @media print { header.ws { display:none; } #alarm-line { position:static !important; } body.ws-sided { padding-left:0; } .ws-side { display:none; } }`));

  const links = [];   // every link in the header and the side list: { a, w, item }
  const link = (w, item, a) => { links.push({ a, w, item }); return a; };
  const name = text('common.loading', 'span'), button = el('button', { type: 'button', id: 'ws-switch', 'aria-haspopup': 'true', 'aria-expanded': 'false', 'aria-controls': 'ws-panel', 'data-i18n-title': 'workspace.switch' });
  const menu = el('nav', { class: 'ws-menu' }), panel = el('div', { id: 'ws-panel', hidden: '' });
  let current = null, side = null, info = null, packages = false, simulation = false;

  const tiles = WORKSPACES.map(w => {
    const a = el('a', { href: itemsOf(w)[0][0], style: `background:${w.color}`, 'data-ws': w.id }, icon(w, 26), text('workspace.' + w.id, 'b'), text(`workspace.${w.id}_about`));
    a.hidden = !!w.engineer; panel.append(a);
    return { a, w };
  });
  panel.append(text('workspace.hint', 'p'));

  const logo = el('a', { class: 'ws-logo', href: '/hmi', 'data-i18n-title': 'nav.displays' }, el('img', { src: '/logo.svg', alt: '', width: 28, height: 28 }));
  if (!document.getElementById('who')) { // then /session.js gives this screen "Log out" too
    const who = el('span', { class: 'meta', id: 'who' }), lang = document.getElementById('lang');
    lang ? lang.before(who) : header.append(who);
  }
  header.classList.add('ws');
  header.prepend(logo, button, menu); header.append(panel);

  // Draws the bar for the address; again when the part after # changes.
  function show() {
    const at = find(location.pathname, location.hash);
    if (!at) return;
    if (at.w !== current) {
      current = at.w; links.length = 0; menu.textContent = ''; side?.remove(); side = null;
      header.style.setProperty('--ws', current.color);
      name.dataset.i18n = 'workspace.' + current.id;
      button.replaceChildren(icon(current, 22), name, ' ▾');
      for (const { a, w } of tiles) w === current ? a.setAttribute('aria-current', 'true') : a.removeAttribute('aria-current');
      if (current.items) for (const i of current.items) menu.append(link(current, i, el('a', { href: i[0], 'data-i18n': i[1] })));
      else {
        side = el('nav', { class: 'ws-side' });
        for (const [title, items] of current.groups) {
          const first = el('a', { href: items[0][0], 'data-i18n': title }), box = el('div', { class: 'ws-group' }, text(title, 'h2'));
          first.group = items; menu.append(first);
          for (const i of items) box.append(link(current, i, el('a', { href: i[0], 'data-i18n': i[1] })));
          side.append(...box.childNodes);
        }
        header.after(side);
      }
      document.body.classList.toggle('ws-sided', !!side);
      if (window.I18n) I18n.apply(document);
    }
    for (const l of links) { l.a.classList.toggle('on', l.item === at.item); l.item === at.item ? l.a.setAttribute('aria-current', 'page') : l.a.removeAttribute('aria-current'); }
    for (const a of menu.children) if (a.group) a.classList.toggle('on', a.group.includes(at.item));
    rights(at.item);
    if (info) try { localStorage.setItem(key(info.user), current.id); } catch { /* private window */ }
  }
  // What this user may open. The open screen always stays in the menu.
  function rights(open) {
    const may = (w, i) => i === open || !(i[2]?.sim && !simulation) && (!info || allowed(w, i, info, packages));
    for (const l of links) l.a.hidden = !may(l.w, l.item);
    if (side) {
      for (const h of side.querySelectorAll('h2')) { let n = h.nextElementSibling, any = false; while (n && n.tagName === 'A') { any ||= !n.hidden; n = n.nextElementSibling; } h.hidden = !any; }
      for (const a of menu.children) { const first = a.group.find(i => may(current, i)); a.hidden = !first; if (first) a.setAttribute('href', first[0]); }
    }
    for (const { a, w } of tiles) {
      // Somebody who may only do packages comes straight to them.
      const only = w.engineer && !info?.can_engineer && packages ? itemsOf(w).find(i => i[2]?.packages) : null;
      a.hidden = !!w.engineer && !info?.can_engineer && !only;
      a.setAttribute('href', (only || itemsOf(w)[0])[0]);
    }
  }

  function toggle(open) {
    if (panel.hidden !== open) return;
    panel.hidden = !open; button.setAttribute('aria-expanded', String(open));
    if (open) panel.querySelector('a:not([hidden])')?.focus({ focusVisible: false, preventScroll: true });
  }
  button.addEventListener('click', () => toggle(panel.hidden));
  document.addEventListener('pointerdown', ev => { if (!panel.contains(ev.target) && !button.contains(ev.target)) toggle(false); });
  document.addEventListener('keydown', ev => { if (ev.key === 'Escape' && !panel.hidden) { toggle(false); button.focus(); } });
  addEventListener('blur', () => toggle(false));   // also a click in a frame, such as a tab of /ide
  // To another part of the same page (/#live) nothing loads, so close it here.
  panel.addEventListener('click', ev => { if (ev.target.closest('a')) toggle(false); });
  addEventListener('hashchange', show);
  new ResizeObserver(() => document.body.style.setProperty('--ws-top', header.offsetHeight + 'px')).observe(header);
  show();

  // /environment.js tells the kind of environment and where the list of environments is.
  addEventListener('skipper-environment', ev => {
    simulation = ev.detail.kind === 'simulation';
    show();
    for (const l of links) if (l.item[0] === '/environments') l.a.href = ev.detail.list;
  });

  loaded.then(async () => {
    info = await get('/api/info');
    const who = document.getElementById('who');
    if (who && !who.textContent) who.textContent = info.user;
    show();
    if (!info.can_engineer) {
      packages = await get('/api/rights/me').then(r => Object.entries(r.functions).some(([f, x]) => f.startsWith('package.') && x.allowed), () => false);
      show();
    }
  }).catch(() => { /* the screen shows what is wrong */ });
})();
