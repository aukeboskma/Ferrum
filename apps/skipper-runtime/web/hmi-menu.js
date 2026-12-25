// The element `menu`: the menu of the operator screens, in up to three levels. Meant for the
// header of a screen layout (hmi-layout.js, docs/menu.md); works on any display.
//
//   items    [{ id, text, target, icon, sep, for, objects, items: [...] }]
//            target   a process display, or a screen of Skipper (/alarms, /trend, ...)
//            sep      a line before this button (first level)
//            for      'operator' or 'engineer': others see the button with a lock
//            objects  objects that count for the marks, next to those on the displays
//   title    text on the left; search, clock: false hides them
//   held     attribute that is true while a unit is held, default AnyPhaseHeld
//
// The engineer fills in the buttons, nothing is added by itself. Each button shows the most
// urgent alarm on the displays below it (blinks until acknowledged), and a yellow frame when
// a unit on those displays is held.
'use strict';
(() => {
  const NS = 'http://www.w3.org/2000/svg';
  const HELD = 'AnyPhaseHeld', MAX_HITS = 8;
  const isPage = t => /^\//.test(t || '');

  // ---------------------------------------------------------------- logic, without a screen
  // Every button with its path, e.g. [0, 2, 1]: third button below the first, its second.
  function walk(items, path = []) {
    return (items || []).flatMap((item, i) => { const p = [...path, i]; return [{ item, path: p }, ...walk(item.items, p)]; });
  }
  const under = (path, top) => top.every((x, i) => path[i] === x);
  const at = (items, path) => path.reduce((it, i) => it?.items?.[i], { items });
  const depth = items => Math.max(0, ...walk(items).map(e => e.path.length));

  // Which button each display belongs to: its own button, else the button (or group) of its
  // process area. `areaOf`: Map display -> process area.
  function cover(items, areaOf) {
    const own = new Map(), group = new Map();
    for (const { item, path } of walk(items)) {
      if (!item.target || isPage(item.target)) continue;
      if (!own.has(item.target)) own.set(item.target, []);
      own.get(item.target).push(path);
      const a = areaOf.get(item.target); if (!a) continue;
      const g = group.get(a); let n = 0;
      if (g) while (n < g.length && g[n] === path[n]) n++;
      group.set(a, g ? g.slice(0, n) : path);
    }
    for (const [name, a] of areaOf) if (!own.has(name) && group.get(a)?.length) own.set(name, [group.get(a)]);
    return own;
  }
  // The button of what is open; one below `near` first, if a display has several.
  function locate(items, own, now, near) {
    const pick = list => list.find(p => near && under(p, near.slice(0, 1))) || list[0];
    if (now.page) {
      const all = walk(items).filter(e => isPage(e.item.target));
      const hit = f => { const l = all.filter(f).map(e => e.path); return l.length ? pick(l) : null; };
      return hit(e => e.item.target === now.page) || hit(e => e.item.target.split('?')[0] === now.page.split('?')[0]);
    }
    const l = own.get(now.display); return l ? pick(l) : null;
  }
  // What a click opens: a group returns to where the operator was last in it.
  function choose(items, path, here, last, allowed) {
    const ok = p => { const it = at(items, p); return it?.target && allowed(it) ? p : null; };
    const inside = here && under(here, path);
    const back = last.get(path.join('.'));
    return !inside && back && under(back, path) && ok(back) || ok(path) || walk(at(items, path).items, path).map(e => e.path).find(p => ok(p) && path.length < p.length && p.slice(path.length, -1).every((_, i) => allowed(at(items, p.slice(0, path.length + i + 1))))) || null;
  }
  // Most urgent alarm and held units per button. `objectsOf`: display -> objects.
  function marks(items, own, objectsOf, alarmsOf, isHeld) {
    const objs = new Map(walk(items).map(e => [e.path.join('.'), new Set(e.item.objects || [])]));
    for (const [name, paths] of own) for (const p of paths) for (const o of objectsOf(name)) objs.get(p.join('.'))?.add(o);
    const out = new Map();
    for (const [key, set] of objs) {
      let prio = 0, unacked = false; const held = [];
      for (const o of set) {
        for (const a of alarmsOf(o)) { const p = +a.priority || 999; if (!prio || p < prio) prio = p; if (/unacked/.test(a.phase || '')) unacked = true; }
        if (isHeld(o)) held.push(o);
      }
      // The buttons above it count along.
      const path = key.split('.');
      for (let n = path.length; n; n--) {
        const k = path.slice(0, n).join('.'), m = out.get(k) || { prio: 0, unacked: false, held: [] };
        if (prio && (!m.prio || prio < m.prio)) m.prio = prio;
        m.unacked ||= unacked;
        for (const o of held) if (!m.held.includes(o)) m.held.push(o);
        out.set(k, m);
      }
    }
    return out;
  }
  const logic = { walk, at, depth, cover, locate, choose, marks };

  // ---------------------------------------------------------------- drawing
  const ICONS = {
    process: 'M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v4M12 18v4M2 12h4M18 12h4M5 5l3 3M16 16l3 3M19 5l-3 3M8 16l-3 3',
    recipe: 'M6 3h9l4 4v14H6zM9 11h7M9 15h7', trend: 'M4 4v16h16M7 15l4-5 3 3 5-7', alarm: 'M12 4l9 16H3zM12 10v4M12 17v.1',
    service: 'M14 7a4 4 0 0 1 5-4l-2 3 2 2 3-2a4 4 0 0 1-5 5L8 20l-4-4z', external: 'M10 5H5v14h14v-5M13 4h7v7M20 4l-9 9',
    home: 'M4 11l8-7 8 7v9h-5v-6H9v6H4z', list: 'M9 6h11M9 12h11M9 18h11M4 6v.1M4 12v.1M4 18v.1',
    server: 'M4 4h16v7H4zM4 13h16v7H4zM7 7.5v.1M7 16.5v.1', camera: 'M4 7h4l2-3h4l2 3h4v13H4zM12 10a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7z',
    lock: 'M7 11V8a5 5 0 0 1 10 0v3M5 11h14v9H5z',
  };
  // Heights of the three rows; the element scales them to its own height.
  const ROWS = [52, 46, 46];
  const height = e => ROWS.slice(0, Math.max(1, Math.min(3, depth(e.items)))).reduce((a, b) => a + b, 0);

  const mk = (name, cls, parent, text) => { const n = document.createElement(name); if (cls) n.className = cls; if (text !== undefined) n.textContent = text; parent?.append(n); return n; };
  function icon(name, parent) {
    const s = document.createElementNS(NS, 'svg'); s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('aria-hidden', 'true'); s.classList.add('mn-i');
    const p = document.createElementNS(NS, 'path'); p.setAttribute('d', ICONS[name]); s.append(p); parent.append(s);
  }

  document.head.append(Object.assign(document.createElement('style'), { textContent: `
  .mn { box-sizing:border-box; display:flex; flex-direction:column; transform-origin:0 0; background:var(--hmi-background, #eef1f3); color:#18263a; font:16px/1.2 system-ui, -apple-system, "Segoe UI", sans-serif; overflow:hidden; }
  .mn * { box-sizing:border-box; }
  .mn-r { display:flex; align-items:center; gap:6px; padding:0 16px; flex:none; min-width:0; }
  .mn-1 { height:52px; align-items:flex-end; gap:4px; background:#18263a; color:#fff; }
  .mn-2, .mn-3 { height:46px; }
  .mn-3 { align-items:flex-start; }
  .mn-title { align-self:center; font-size:20px; font-weight:700; white-space:nowrap; margin-right:18px; }
  .mn-clock { align-self:center; margin-left:auto; padding-left:18px; white-space:nowrap; font-variant-numeric:tabular-nums; }
  .mn-sep { flex:none; width:1px; height:28px; margin:0 10px 9px; background:#5a6b82; }
  .mn button { display:flex; align-items:center; justify-content:center; gap:8px; min-width:0; height:38px; padding:0 14px; border:1px solid #8995a1; border-radius:4px; background:var(--hmi-field, #fff); color:#18263a; font:inherit; font-weight:500; cursor:pointer; }
  .mn-2 button, .mn-3 button { flex:0 1 auto; min-width:min(132px, 9%); }
  .mn button > span:last-child { overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .mn button:hover:not(:disabled) { background:#dde3e8; }
  .mn button.on, .mn button.on:hover { background:#2457c5; border-color:#2457c5; color:#fff; font-weight:600; }
  .mn-1 button { height:44px; border:0; border-radius:6px 6px 0 0; background:#24354c; color:#fff; font-weight:600; }
  .mn-1 button:hover:not(:disabled) { background:#34496a; }
  .mn-1 button.on, .mn-1 button.on:hover { background:var(--hmi-background, #eef1f3); color:#18263a; }
  .mn button:focus-visible, .mn input:focus-visible { outline:3px solid #6ea0ff; outline-offset:-3px; }
  .mn button:disabled { cursor:default; opacity:.62; }
  .mn button.held { box-shadow:inset 0 0 0 4px #ffd400, inset 0 0 0 5px #18263a; }
  .mn-g { display:flex; gap:6px; min-width:0; padding-top:4px; border-top:3px solid #2457c5; }
  .mn-g button { height:36px; }
  .mn button svg.mn-i { position:static; flex:none; width:22px; height:22px; fill:none; stroke:currentColor; stroke-width:1.8; stroke-linecap:round; stroke-linejoin:round; }
  .mn-a { flex:none; min-width:22px; height:22px; line-height:22px; border-radius:3px; font-size:15px; font-weight:700; text-align:center; background:var(--pc); color:var(--pi); }
  .mn-a[hidden] { display:none; }
  .mn-a.new { animation:mn-new 1s step-start infinite; }
  @keyframes mn-new { 50%, 100% { background:var(--hmi-field, #fff); color:#18263a; box-shadow:inset 0 0 0 2px var(--pc); } }
  @media (prefers-reduced-motion:reduce) { .mn-a.new { animation:none; } }
  .mn-q { flex:none; width:280px; height:36px; margin-left:auto; padding:0 12px; border:1px solid #7b8794; border-radius:4px; background:var(--hmi-field, #fff); color:#18263a; font:inherit; }
  .mn-1 .mn-q { align-self:center; } .mn-1 .mn-q + .mn-clock { margin-left:0; }
  .mn-hits { position:fixed; z-index:80; padding:4px; background:var(--hmi-field, #fff); color:#18263a; border:1px solid #7b8794; border-radius:4px; box-shadow:0 8px 20px rgba(24,38,58,.3); font:15px/1.25 system-ui, sans-serif; }
  .mn-hits button { display:block; width:100%; min-height:40px; padding:4px 10px; border:0; border-radius:3px; background:none; color:inherit; font:inherit; text-align:left; cursor:pointer; }
  .mn-hits button.on, .mn-hits button:hover { background:#dde6fa; }
  .mn-hits small { display:block; color:#46525f; font-size:13px; } .mn-hits p { margin:0; padding:10px; }
  ` }));

  // The viewer's globals; the editor has none of them.
  const g = {
    nav: () => window.SkipperNav,
    now: () => window.SkipperLayout?.now?.() || {},
    allowed: item => {
      if (typeof info === 'undefined') return true;
      // Displays with only objects that the role of the user does not show are not in `docs`.
      if (info.limited && item.target && !isPage(item.target) && !docs.some(d => d.kind === 'display' && d.name === item.target)) return false;
      if (info.limited && item.items?.length && !item.target && !item.items.some(g.allowed)) return false;
      if (!item.for) return true;
      return item.for === 'engineer' ? !!info.can_engineer : !!info.can_write || info.role === 'standby';
    },
    open: target => {
      if (!window.runAction) return; // test mode of the editor
      if (isPage(target)) { if (!window.SkipperLayout?.show(target, true)) location.href = target === '/' ? '/#live' : target; } else window.runAction({ type: 'button', action: { type: 'display', target } });
    },
  };

  class Menu {
    constructor(e, ctx, editPath) {
      this.e = e; this.ctx = ctx; this.items = e.items || []; this.editor = !!ctx.editor;
      this.path = editPath || []; this.last = new Map(); this.buttons = new Map(); this.shown = null;
      this.div = mk('div', 'mn');
      if (this.editor) { this.div.style.pointerEvents = 'none'; if (!this.path.length && this.items.length) this.path = [0]; }
      this.rows = ROWS.map((_, i) => mk('div', `mn-r mn-${i + 1}`)).slice(0, Math.max(1, Math.min(3, depth(this.items))));
      this.div.append(...this.rows);
      const L = window.SkipperHMI.L, title = L(e, 'title');
      if (title) mk('div', 'mn-title', this.rows[0], title);
      this.spots = this.rows.map((r, i) => { const s = mk('div', '', r); s.style.cssText = i === 2 ? 'display:contents' : `display:flex;min-width:0;gap:${i ? 6 : 4}px;align-items:${i ? 'center' : 'flex-end'}`; return s; });
      if (e.search !== false) this.addSearch(this.rows[1] || this.rows[0]);
      if (e.clock !== false) { this.clock = mk('div', 'mn-clock', this.rows[0]); this.tick(); }
      this.refresh();
      new ResizeObserver(() => this.place()).observe(this.div);
    }
    tick() {
      if (!this.clock) return;
      const d = new Date(), loc = window.I18n?.locale;
      const t = `${d.toLocaleDateString(loc, { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' })}  ${d.toLocaleTimeString(loc, { hour: '2-digit', minute: '2-digit' })}`;
      if (t !== this.clock.textContent) this.clock.textContent = t;
    }

    // What is open and the marks. The buttons are only made again when others are needed, so
    // that an alarm that comes in does not swallow a click.
    refresh() {
      const meta = g.nav()?.meta || new Map();
      if (!this.editor) {
        this.own = cover(this.items, new Map([...meta].map(([n, d]) => [n, d.area])));
        const now = g.now(), key = JSON.stringify([now, meta.size]);
        if (key !== this.key) {
          this.key = key;
          this.here = locate(this.items, this.own, now, this.path);
          if (this.here) {
            this.path = this.here;
            if (at(this.items, this.here).target) for (let n = 1; n < this.here.length; n++) this.last.set(this.here.slice(0, n).join('.'), this.here);
          }
        }
      } else this.here = this.path;
      this.build(); this.mark(meta);
    }
    build() {
      const key = JSON.stringify([this.path, this.here]); if (key === this.shown) return;
      this.shown = key; this.buttons.clear();
      const L = window.SkipperHMI.L;
      this.spots.forEach((spot, level) => {
        spot.textContent = '';
        if (level && this.path.length < level) return;
        const parent = this.path.slice(0, level), list = at(this.items, parent)?.items || [];
        const box = level === 2 && list.length ? mk('div', 'mn-g', spot) : spot;
        list.forEach((item, i) => {
          const path = [...parent, i], ok = g.allowed(item);
          if (!level && item.sep) mk('div', 'mn-sep', box);
          const b = mk('button', '', box); b.type = 'button'; b.disabled = !ok;
          const on = !!this.here && under(this.here, path);
          b.classList.toggle('on', on); if (on) b.setAttribute('aria-current', 'true');
          const a = mk('span', 'mn-a', b); a.hidden = true;
          if (!ok) icon('lock', b); else if (ICONS[item.icon]) icon(item.icon, b);
          mk('span', '', b, L(item, 'text') || '…');
          b.onclick = () => this.click(path);
          this.buttons.set(path.join('.'), [b, a]);
        });
      });
      this.place();
    }
    // The third level hangs below its parent, or as close to that as the width allows.
    place() {
      const box = this.spots[2]?.firstChild, p = this.buttons.get(this.path.slice(0, 2).join('.'))?.[0];
      if (!box || !p) return;
      box.style.marginLeft = '0px';
      const free = this.rows[2].clientWidth - 32 - box.offsetWidth;
      box.style.marginLeft = Math.max(0, Math.min(p.offsetLeft - this.rows[1].offsetLeft - 16, free)) + 'px';
    }
    mark(meta) {
      if (this.editor) return;
      const attr = this.e.held || HELD, A = window.SkipperAlarms, tags = this.ctx.tags;
      const m = marks(this.items, this.own, n => meta.get(n)?.objects || [], o => this.ctx.alarms?.(o) || [],
        o => { const t = `${o}.${attr}`; if (!tags?.has?.(t)) return false; const v = this.ctx.value(t)?.v; return v === true || v === 1; });
      for (const [key, [b, a]] of this.buttons) {
        const { prio, unacked, held } = m.get(key);
        a.hidden = !prio;
        if (prio && A) { const c = A.color(prio), n = String(A.classOf(prio)); a.style.setProperty('--pc', c); a.style.setProperty('--pi', A.ink(c)); if (a.textContent !== n) a.textContent = n; }
        a.classList.toggle('new', unacked);
        b.classList.toggle('held', held.length > 0);
        b.title = held.length ? T('hmi.menu.held', { units: held.join(', ') }) : '';
      }
    }
    click(path) {
      const p = choose(this.items, path, this.here, this.last, g.allowed);
      if (p) return g.open(at(this.items, p).target);
      this.path = path; this.build(); this.mark(g.nav()?.meta || new Map());
    }

    // -------------------------------------------------------------- search
    addSearch(row) {
      const q = this.q = mk('input', 'mn-q', row); q.type = 'search'; q.placeholder = T('hmi.menu.search'); q.setAttribute('aria-label', q.placeholder);
      if (this.editor) return;
      let hits = [], sel = 0;
      const close = () => { this.box?.remove(); this.box = null; };
      const go = hit => { close(); q.value = ''; q.blur(); g.open(hit.target); };
      const draw = () => {
        const text = q.value.trim(); if (!text) return close();
        hits = this.find(text); sel = Math.min(sel, Math.max(0, hits.length - 1));
        this.box ||= mk('div', 'mn-hits', document.body);
        const r = q.getBoundingClientRect(), w = Math.max(280, r.width);
        this.box.style.cssText = `top:${r.bottom + 3}px;left:${Math.max(4, Math.min(r.left, innerWidth - w - 4))}px;width:${w}px`;
        this.box.textContent = '';
        hits.forEach((hit, i) => { const b = mk('button', i === sel ? 'on' : '', this.box, hit.text); b.type = 'button'; mk('small', '', b, hit.sub); b.onpointerdown = ev => ev.preventDefault(); b.onclick = () => go(hit); });
        if (!hits.length) mk('p', '', this.box, T('hmi.menu.nothing'));
      };
      q.oninput = () => { sel = 0; draw(); };
      q.onfocus = draw; q.onblur = close;
      q.onkeydown = ev => {
        if (ev.key === 'Escape') { q.value = ''; close(); }
        else if (ev.key === 'Enter' && hits[sel] && this.box) go(hits[sel]);
        else if ((ev.key === 'ArrowDown' || ev.key === 'ArrowUp') && hits.length) { ev.preventDefault(); sel = (sel + (ev.key === 'ArrowDown' ? 1 : hits.length - 1)) % hits.length; draw(); }
      };
    }
    // Buttons, then displays, then the objects on them.
    find(text) {
      const L = window.SkipperHMI.L, t = text.toLowerCase(), has = s => String(s || '').toLowerCase().includes(t);
      const meta = g.nav()?.meta || new Map(), out = [], seen = new Set();
      const names = path => path.map((_, i) => L(at(this.items, path.slice(0, i + 1)), 'text'));
      for (const { item, path } of walk(this.items)) {
        if (!item.target || seen.has(item.target)) continue;
        if (!path.every((_, i) => g.allowed(at(this.items, path.slice(0, i + 1))))) { seen.add(item.target); continue; }
        if (has(L(item, 'text')) || has(meta.get(item.target)?.title)) { seen.add(item.target); out.push({ text: L(item, 'text'), sub: names(path.slice(0, -1)).join(' › '), target: item.target }); }
      }
      for (const [n, d] of meta) if (!seen.has(n) && has(d.title)) { seen.add(n); out.push({ text: d.title, sub: d.area, target: n }); }
      const locked = new Set(walk(this.items).filter(({ path }) => !path.every((_, i) => g.allowed(at(this.items, path.slice(0, i + 1))))).map(e => e.item.target));
      for (const [n, d] of meta) if (!locked.has(n)) for (const o of d.objects) if (has(o) && out.length < MAX_HITS * 4) out.push({ text: o, sub: d.title, target: n });
      return out.slice(0, MAX_HITS);
    }
  }

  // ---------------------------------------------------------------- on a display
  const drawn = new WeakMap(), live = new Set();
  function svgElement(e, group, ctx) {
    const w = e.w || 1920, h = e.h || height(e), z = h / height(e);
    if (!drawn.has(ctx)) drawn.set(ctx, new Map());
    const own = drawn.get(ctx), key = JSON.stringify(e);
    let m = ctx.editor ? null : own.get(e.id);
    if (!m || m.sig !== key) {
      m = new Menu(e, ctx, ctx.editor ? editing.get(e.id) : null); m.sig = key;
      m.div.style.cssText += `;width:${w / z}px;height:${h / z}px;transform:scale(${z})`;
      if (!ctx.editor) { own.set(e.id, m); live.add(m); }
    }
    const el = (name, attrs) => { const n = document.createElementNS(NS, name); for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v); group.append(n); return n; };
    if (ctx.editor) el('rect', { width: w, height: h, fill: '#eef1f3' });
    const fo = el('foreignObject', { width: w, height: h });
    if (ctx.editor) fo.setAttribute('pointer-events', 'none');
    fo.append(m.div);
  }
  // Which buttons the editor shows: element id -> path of the chosen button.
  const editing = new Map();
  const keeps = (e, ctx) => e.type === 'menu' && !ctx.editor && !e.anim?.length && !e.visibleWhen?.length;
  const each = f => { for (const m of live) if (m.div.isConnected) f(m); else { m.box?.remove(); live.delete(m); } };
  // After another display or screen, an alarm, or new values.
  const refresh = () => each(m => m.refresh());
  // New values: only those that can change a frame.
  const values = tags => { if (live.size && (!tags || [...live].some(m => { const end = '.' + (m.e.held || HELD); for (const t of tags) if (t.endsWith(end)) return true; return false; }))) refresh(); };
  if (window.setInterval) setInterval(() => each(m => m.tick()), 1000);

  window.SkipperMenu = { ICONS: Object.keys(ICONS).filter(k => k !== 'lock'), logic, height, svgElement, keeps, refresh, values, editing };
})();
