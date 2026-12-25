// The tour: explains the buttons of a screen one by one. The screen turns grey except for the
// part that the explanation is about. Loaded by /session.js; docs/tour.md is the manual.
//
// - The button "Tour" is in a small footer below every screen. It never starts by itself:
//   operators share an account, so "the first time" says nothing about who is there.
// - What it points at comes from /tour-steps.js, also for the screens inside this one: the
//   panes of a workstation, the tabs of /ide and the pages in a screen layout.
// - It only explains. Under the grey nothing can be clicked, and the keys of the screen do not
//   work. The alarm line stays in colour and does work; using it ends the tour, and so does a
//   new alarm.
(function () {
  'use strict';
  if (window.top !== window) return;   // the outer screen has the footer
  const station = document.getElementById('panes');
  if (!station && !document.querySelector('header.ws')) return;

  const el = (tag, attrs = {}, ...kids) => {
    const n = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) k.startsWith('on') ? n.addEventListener(k.slice(2), v) : n.setAttribute(k, v);
    n.append(...kids); return n;
  };
  const svg = (tag, attrs) => { const n = document.createElementNS('http://www.w3.org/2000/svg', tag); for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v); return n; };

  document.head.append(el('style', {}, `
    :root { --foot:28px; } @media (pointer:coarse) { :root { --foot:40px; } }
    #foot-bar { display:flex; align-items:stretch; flex:none; height:var(--foot); padding:0 8px; background:var(--panel); color:var(--text); border-top:1px solid var(--line); font:13px/1 system-ui, -apple-system, "Segoe UI", sans-serif; }
    #foot-bar.fixed { position:fixed; left:0; right:0; bottom:0; z-index:25; }
    #tour-button { display:flex; align-items:center; gap:6px; padding:0 10px; border:0; background:none; color:inherit; font:inherit; cursor:pointer; }
    #tour-button:hover { background:color-mix(in srgb, var(--accent) 12%, transparent); } #tour-button:focus-visible { outline-offset:-2px; }
    @media print { #foot-bar { display:none; } }
    #tour { position:fixed; inset:0; z-index:2147483000; pointer-events:none; font:14px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif; }
    #tour > svg { position:absolute; inset:0; width:100%; height:100%; } #tour .grey { fill:#2b3138; fill-opacity:.72; pointer-events:auto; }
    #tour .cover { fill:transparent; pointer-events:auto; } #tour .ring { fill:none; stroke:#fff; stroke-width:3; }
    #tour-card { position:absolute; width:min(370px, calc(100vw - 24px)); padding:14px 16px; border-radius:10px; background:var(--panel); color:var(--text); box-shadow:0 12px 36px rgb(var(--shade) / .45); pointer-events:auto; }
    #tour-card h2 { font-size:16px; line-height:1.3; margin:0 0 4px; } #tour-card p { margin:0 0 12px; }
    #tour-card .row { display:flex; gap:8px; align-items:center; } #tour-card .grow { flex:1; } #tour-card .small { color:var(--muted); font-size:12px; } #tour-card .row > * { white-space:nowrap; }
    /* Some screens have a .btn of their own, so everything about it is here. */
    #tour-card .btn { padding:5px 12px; border:1px solid var(--line); background:none; color:var(--text); font-size:14px; }
    #tour-card .btn.main { border-color:var(--accent-fill); background:var(--accent-fill); color:#fff; }
    #tour-card .btn.pick { display:flex; justify-content:space-between; gap:12px; width:100%; margin-bottom:8px; padding:9px 12px; text-align:left; white-space:normal; }
    #tour-card a { color:var(--accent); font-size:13px; }
    #tour-note { position:fixed; left:50%; bottom:calc(var(--foot) + 12px); transform:translateX(-50%); z-index:2147483000; padding:9px 14px; border-radius:8px; background:#2b3138; color:#fff; font:14px/1.4 system-ui, sans-serif; }`));
  if (!station) document.head.append(el('style', {}, 'body { padding-bottom:var(--foot); } .ws-side { bottom:var(--foot) !important; } @media print { body { padding-bottom:0; } }'));

  const label = el('span', { 'data-i18n': 'tour.button' }, 'Tour');
  const button = el('button', { type: 'button', id: 'tour-button', 'data-i18n-title': 'tour.about', onclick: () => start() });
  const mark = svg('svg', { viewBox: '0 0 24 24', width: 16, height: 16, fill: 'none', stroke: 'currentColor', 'stroke-width': 2, 'stroke-linejoin': 'round', 'aria-hidden': 'true' });
  mark.append(svg('circle', { cx: 12, cy: 12, r: 9 }), svg('path', { d: 'M15.5 8.5l-2 5-5 2 2-5z' }));
  button.append(mark, label);
  const foot = el('footer', { id: 'foot-bar' }, button);
  if (!station) foot.className = 'fixed';
  document.body.append(foot);
  if (window.I18n?.has('tour.button')) { label.textContent = T('tour.button'); button.title = T('tour.about'); }   // the texts were there first

  // ---------------------------------------------------------------- where things are
  // This page and the pages in it that are in view: { win, at }, `at` turns a rectangle of that
  // page into one on this screen.
  function pages(win = window, at = r => r, out = []) {
    out.push({ win, at });
    for (const f of win.document.querySelectorAll('iframe')) {
      let inner = null; try { inner = f.contentWindow.location.href && f.contentWindow; } catch { /* another site */ }
      const b = f.getBoundingClientRect();
      if (!inner?.document?.body || !b.width || !b.height || !f.checkVisibility({ visibilityProperty: true })) continue;
      const k = b.width / (f.offsetWidth || 1);
      pages(inner, r => {
        const c = f.getBoundingClientRect(), left = Math.max(c.left, c.left + r.left * k), top = Math.max(c.top, c.top + r.top * k);
        return at({ left, top, right: Math.min(c.right, c.left + r.right * k), bottom: Math.min(c.bottom, c.top + r.bottom * k) });
      }, out);
    }
    return out;
  }
  const seen = n => { const r = n.getBoundingClientRect(); return r.width > 1 && r.height > 1 && n.checkVisibility({ visibilityProperty: true, opacityProperty: true }); };
  const find = (page, selectors) => {
    for (const s of selectors) for (const n of page.win.document.querySelectorAll(s)) if (seen(n)) return n;
    return null;
  };
  // What is in view of it, or null.
  function box(page, node) {
    const r = page.at(node.getBoundingClientRect());
    const b = { left: Math.max(0, r.left), top: Math.max(0, r.top), right: Math.min(innerWidth, r.right), bottom: Math.min(innerHeight, r.bottom) };
    return b.right - b.left > 1 && b.bottom - b.top > 1 ? b : null;
  }
  const larger = (b, by) => ({ left: b.left - by, top: b.top - by, right: b.right + by, bottom: b.bottom + by });
  const touch = (a, b) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
  const path = (b, r = 6) => {
    const w = b.right - b.left, h = b.bottom - b.top, q = Math.min(r, w / 2, h / 2);
    return `M${b.left + q} ${b.top}h${w - 2 * q}a${q} ${q} 0 0 1 ${q} ${q}v${h - 2 * q}a${q} ${q} 0 0 1 ${-q} ${q}h${2 * q - w}a${q} ${q} 0 0 1 ${-q} ${-q}v${2 * q - h}a${q} ${q} 0 0 1 ${q} ${-q}z`;
  };

  // ---------------------------------------------------------------- the tour
  let steps = null;      // /tour-steps.js, from the first click on
  let on = null;         // what runs now
  const load = () => steps ||= new Promise((ok, no) => document.head.append(el('script', { src: '/tour-steps.js', onload: () => ok(window.SkipperTourSteps), onerror: () => { steps = null; no(new Error('no connection')); } })));
  const calm = matchMedia('(prefers-reduced-motion: reduce)');

  // The tours for what is on the screen now, each with the steps that this user can see.
  function choices(S) {
    const out = [], add = (tour, page, name) => {
      const own = tour && !out.some(c => c.tour === tour) ? tour.steps.filter(([, sel]) => find(page, sel)) : [];
      if (own.length) out.push({ tour, page, own, name });
    };
    const all = pages();
    all.forEach((p, i) => {
      const l = p.win.location, tour = S.of(l.pathname, l.hash || '#live');
      if (tour) add(tour, p, T(i || station ? 'tour.inside' : 'tour.this_screen', { name: T(tour.name) }));
    });
    add(S.general, all[0], T('tour.whole'));
    return out;
  }

  async function start() {
    if (on) return;
    const S = await load().catch(e => { note(T('common.error', { msg: e.message })); return null; });
    if (!S || on || document.querySelector('dialog:modal')) return;
    const root = el('div', { id: 'tour' }), draw = svg('svg', { 'aria-hidden': 'true' });
    const grey = svg('path', { class: 'grey', 'fill-rule': 'evenodd' }), cover = svg('path', { class: 'cover' }), ring = svg('path', { class: 'ring' });
    const card = el('section', { id: 'tour-card', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'tour-title' });
    draw.append(grey, cover, ring); root.append(draw, card); document.body.append(root);
    on = { S, root, grey, cover, ring, card, all: pages(), alarms: unacked(), node: null, page: null, last: null, drawn: '' };
    on.stop = window.SkipperAlarms?.onChange(alarm);
    for (const p of on.all) p.win.document.addEventListener('pointerdown', outside, true);
    addEventListener('keydown', key, true);
    addEventListener('hashchange', end);
    menu();
    frame();
  }
  function end() {
    if (!on) return;
    const o = on; on = null;
    cancelAnimationFrame(o.frame); o.stop?.(); o.root.remove();
    for (const p of o.all) try { p.win.document.removeEventListener('pointerdown', outside, true); } catch { /* that page is gone */ }
    removeEventListener('keydown', key, true); removeEventListener('hashchange', end);
    if (!document.querySelector('dialog:modal')) button.focus({ preventScroll: true });
  }
  // The grey stops every click, so this one is on the alarm line: that goes first.
  function outside(ev) { if (on && !on.root.contains(ev.target)) end(); }

  const unacked = () => { const A = window.SkipperAlarms; return A?.connected ? new Set(A.active().filter(A.unacked).map(a => `${a.tag}\n${a.alarm}\n${a.raised_at}`)) : null; };
  function alarm() {
    const now = unacked();
    if (!on || !now) return;
    // The first list after the start, or after a lost connection, is what was there already.
    if (on.alarms && [...now].some(a => !on.alarms.has(a))) { end(); note(T('tour.alarm')); return; }
    on.alarms = now;
  }
  function note(text) {
    document.getElementById('tour-note')?.remove();
    const n = el('div', { id: 'tour-note', role: 'status' }, text);
    document.body.append(n); setTimeout(() => n.remove(), 6000);
  }

  function key(ev) {
    if (ev.key === 'F1' || ev.key === 'F8') return;   // help and screenshot
    ev.stopImmediatePropagation();
    const step = { ArrowRight: 1, ArrowLeft: -1 }[ev.key];
    if (ev.key === 'Escape') { ev.preventDefault(); end(); }
    else if (step && on.tour) { ev.preventDefault(); go(on.at + step, step); }
    else if (ev.key === 'Tab') {
      const all = [...on.card.querySelectorAll('button, a')], i = all.indexOf(document.activeElement);
      ev.preventDefault(); all[(i + (ev.shiftKey ? (i < 0 ? 0 : -1) : 1) + all.length) % all.length]?.focus();
    }
  }

  const btn = (text, onclick, kind = '') => el('button', { type: 'button', class: 'btn ' + kind, onclick }, text);
  function menu() {
    on.tour = null; on.node = null; on.last = null;
    const picks = choices(on.S).map((c, i) => {
      const b = btn('', () => { Object.assign(on, { tour: c.tour, page: c.page, own: c.own }); go(0, 1); }, i ? 'pick' : 'pick main');
      b.append(el('span', {}, c.name), el('span', {}, T('tour.steps', { count: c.own.length }))); return b;
    });
    on.card.replaceChildren(el('h2', { id: 'tour-title' }, T('tour.choose')), ...picks, el('p', { class: 'small' }, T('tour.safe')),
      el('div', { class: 'row' }, el('span', { class: 'grow' }), btn(T('common.close'), end)));
    picks[0]?.focus();
  }
  // Step `i`; one that has gone meanwhile is passed over in the direction `by`.
  function go(i, by) {
    let node = null;
    for (; on.own[i]; i += by) if ((node = find(on.page, on.own[i][1]))) break;
    if (!node) { if (i < 0) return menu(); return end(); }
    const [id] = on.own[i], text = `tour.on.${on.tour.id}.${id}.`, last = i === on.own.length - 1;
    const b = on.page.at(node.getBoundingClientRect()), room = larger({ left: 0, top: 0, right: innerWidth, bottom: innerHeight }, 1);
    if (b.top < room.top || b.bottom > room.bottom || b.left < room.left || b.right > room.right) node.scrollIntoView({ block: node.offsetHeight > innerHeight / 2 ? 'start' : 'center', inline: 'nearest' });
    Object.assign(on, { at: i, node, from: on.last, since: performance.now() });
    const next = last ? btn(T('tour.done'), end, 'main') : btn(T('tour.next'), () => go(i + 1, 1), 'main');
    const more = last && on.tour.screen ? [el('p', {}, el('a', { href: '/help?screen=' + encodeURIComponent(on.tour.screen), target: 'skipper-help' }, T('tour.more')))] : [];
    on.card.replaceChildren(el('div', { 'aria-live': 'polite' }, el('h2', { id: 'tour-title' }, T(text + 'title')), el('p', {}, T(text + 'text'))), ...more,
      el('div', { class: 'row' }, el('span', { class: 'small grow' }, T('tour.progress', { n: i + 1, total: on.own.length })),
        ...(last ? [] : [btn(T('tour.skip'), end)]), btn(T('tour.back'), () => go(i - 1, -1)), next));
    next.focus();
  }

  // Every frame, because a screen keeps moving: values come in, a list grows, a window changes.
  function frame() {
    if (!on) return;
    // A question of the screen itself, such as after "Alarm list", goes first.
    if (document.querySelector('dialog:modal')) return end();
    on.frame = requestAnimationFrame(frame);
    const lines = on.all.flatMap(p => [...p.win.document.querySelectorAll(on.S.ALARM_LINES)].filter(seen).map(n => box(p, n)).filter(Boolean));
    const warning = find(on.all[0], ['#links-bar']), extra = warning && box(on.all[0], warning);
    const keep = extra ? [...lines, extra] : lines;   // always in colour
    let to = null;
    if (on.node) {
      if (!on.node.isConnected || !seen(on.node)) on.node = find(on.page, on.own[on.at][1]);   // drawn again
      const b = on.node && box(on.page, on.node);
      to = b && larger(b, 4);
      // The room around it does not go over an alarm line next to it.
      for (const l of b ? keep : []) { if (l.bottom <= b.top + 1) to.top = Math.max(to.top, l.bottom); if (l.top >= b.bottom - 1) to.bottom = Math.min(to.bottom, l.top); }
    }
    // Glide from the previous place to this one.
    let b = to;
    const t = calm.matches ? 1 : Math.min(1, (performance.now() - on.since) / 220), e = 1 - (1 - t) ** 3;
    if (to && on.from && t < 1) b = Object.fromEntries(Object.keys(to).map(k => [k, on.from[k] + (to[k] - on.from[k]) * e]));
    on.last = b;
    const now = JSON.stringify([b, keep, innerWidth, innerHeight, on.card.offsetHeight, foot.style.zoom, on.at, !!on.tour]);
    if (now === on.drawn) return;
    on.drawn = now;
    // Two holes over each other would be grey again. An alarm line within what this step is
    // about needs none of its own, and in passing over one the other hole waits.
    const within = (l, h) => l.left >= h.left && l.top >= h.top && l.right <= h.right && l.bottom <= h.bottom;
    const own = b && on.node.matches(on.S.ALARM_LINES.join()), free = b && !own ? keep.filter(l => !within(l, b)) : keep;
    const hole = b && !own && !free.some(l => touch(l, b)) ? path(b) : '';
    on.grey.setAttribute('d', `M0 0h${innerWidth}v${innerHeight}h${-innerWidth}z` + free.map(l => path(l, 0)).join('') + hole);
    on.cover.setAttribute('d', hole);
    on.ring.setAttribute('d', b ? path(b) : '');
    place(to, keep);
  }
  // The card below, above or beside what it is about, and never on the alarm line.
  function place(to, lines) {
    // On a large monitor of a workstation the bars grow along (/station), and so does this.
    const z = +foot.style.zoom || 1; on.card.style.zoom = z;
    const { width: w, height: h } = on.card.getBoundingClientRect(), gap = 12;
    const x = v => Math.max(gap, Math.min(innerWidth - w - gap, v)), y = v => Math.max(gap, Math.min(innerHeight - h - gap, v));
    const at = (left, top) => ({ left, top, right: left + w, bottom: top + h });
    const middle = at(x((innerWidth - w) / 2), y((innerHeight - h) / 2));
    const inside = r => r.left >= gap - 1 && r.top >= gap - 1 && r.right <= innerWidth - gap + 1 && r.bottom <= innerHeight - gap + 1;
    const spots = to ? [at(x(to.left), to.bottom + gap), ...lines.filter(l => l.top >= to.top).map(l => at(x(to.left), l.bottom + gap)), at(x(to.left), to.top - gap - h), at(to.right + gap, y(to.top)), at(to.left - gap - w, y(to.top))] : [middle];
    // Too large to stand beside: in its corner at the bottom.
    const best = spots.find(s => inside(s) && !lines.some(l => touch(l, s))) || at(x((to?.right ?? innerWidth) - w - gap), y((to?.bottom ?? innerHeight) - h - gap));
    on.card.style.left = best.left / z + 'px'; on.card.style.top = best.top / z + 'px';
  }

  window.SkipperTour = { start, end };
})();
