// The element `web`: a web page inside a process display, e.g. a camera image, a manual,
// a Grafana dashboard or another Skipper page (/trend, /alarms, /batches).
//
//   url      https://…, http://… or a path of this server (/trend?tag=…). {object} is the
//            element's object; {from} and {to} the period of the time picker on the display
//            (ISO time; {from_ms}/{to_ms} in milliseconds), see hmi-period.js.
//   refresh  reload every n seconds (0 = never), for pages that do not update themselves
//   zoom     scale of the page, default 1
//
// Who decides which addresses: only engineers save displays (audited, see /hmi/edit), and
// the server only accepts http(s) and own paths (hmi.rs check_web). Pages of other servers
// run in a sandbox without access to Skipper (no login cookie, no top navigation).
// Two things the browser can refuse, and that we show instead of an empty box:
// - an http:// page inside Skipper on https (mixed content): shown as a message;
// - a site that forbids being shown inside another page (X-Frame-Options or CSP
//   frame-ancestors): the browser shows its own error page; the ↗ corner opens the page
//   in its own tab.
'use strict';
(() => {
  const NS = 'http://www.w3.org/2000/svg';
  const tr = (k, a, fb) => (window.T ? T(k, a) : fb);
  const svgEl = (name, attrs, parent, text) => { const n = document.createElementNS(NS, name); for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v); if (text !== undefined) n.textContent = text; parent?.append(n); return n; };

  // 'own' (this server), 'other', or an error key.
  function kind(url) {
    const u = String(url || '').trim();
    if (!u) return 'empty';
    if (/^\/(?!\/)/.test(u)) return 'own';
    let x; try { x = new URL(u); } catch { return 'bad'; }
    if (x.protocol !== 'https:' && x.protocol !== 'http:') return 'bad';
    if (x.origin === location.origin) return 'own';
    if (location.protocol === 'https:' && x.protocol === 'http:') return 'mixed';
    return 'other';
  }
  function resolve(e, ctx) {
    const p = window.SkipperPeriod?.get(ctx) || null;
    const iso = ms => new Date(ms).toISOString();
    return String(e.url || '').trim()
      .replace(/\{object\}/g, encodeURIComponent(e.object || ''))
      .replace(/\{from_ms\}/g, p ? String(Math.round(p.from)) : '').replace(/\{to_ms\}/g, p ? String(Math.round(p.to)) : '')
      .replace(/\{from\}/g, p ? encodeURIComponent(iso(p.from)) : '').replace(/\{to\}/g, p ? encodeURIComponent(iso(p.to)) : '');
  }
  const message = (e, k) => tr('hmi.web.' + k, { url: e.url || '' }, k);

  const live = new WeakMap(); // ctx -> Map(id -> { key, div })
  function svgElement(e, g, ctx) {
    const w = e.w || 480, h = e.h || 320, k = kind(e.url);
    if (ctx.editor || k === 'empty' || k === 'bad' || k === 'mixed') return placeholder(e, g, w, h, k, ctx.editor);
    const url = resolve(e, ctx), key = JSON.stringify([e.url, w, h, e.zoom, e.refresh]);
    if (!live.has(ctx)) live.set(ctx, new Map());
    const own = live.get(ctx); let it = own.get(e.id);
    if (!it || it.key !== key) {
      clearInterval(it?.timer);
      const z = e.zoom > 0 ? e.zoom : 1;
      const f = document.createElement('iframe');
      f.src = url; f.title = e.text || url; f.loading = 'lazy'; f.referrerPolicy = 'no-referrer';
      // Other servers: their scripts run, but without our cookies or the right to navigate us.
      if (k === 'other') f.setAttribute('sandbox', 'allow-scripts allow-forms allow-popups allow-same-origin');
      f.style.cssText = `border:0;width:${w / z}px;height:${h / z}px;transform:scale(${z});transform-origin:0 0;background:#fff`;
      const open = document.createElement('a');
      open.href = url; open.target = '_blank'; open.rel = 'noopener noreferrer'; open.textContent = '↗'; open.title = tr('hmi.web.open_tab', {}, 'Open in its own tab');
      open.style.cssText = 'position:absolute;right:4px;top:4px;width:22px;height:22px;display:grid;place-items:center;border-radius:4px;background:rgba(29,39,51,.75);color:#fff;text-decoration:none;font:14px system-ui;opacity:.55';
      open.onmouseenter = () => { open.style.opacity = '1'; }; open.onmouseleave = () => { open.style.opacity = '.55'; };
      const div = document.createElement('div');
      div.style.cssText = `position:relative;width:${w}px;height:${h}px;overflow:hidden;border:1px solid #c4c9ce;box-sizing:border-box;background:#fff`;
      div.append(f, open);
      for (const t of ['pointerdown', 'wheel', 'click']) div.addEventListener(t, ev => ev.stopPropagation(), { passive: t !== 'click' });
      it = { key, div };
      // {from}/{to}: a new address when the time picker on this display changes.
      if (/\{(from|to)/.test(e.url || '') && window.SkipperPeriod) {
        const off = SkipperPeriod.on(ctx, () => { if (!div.isConnected) { off(); return; } const u = resolve(e, ctx); if (u !== f.getAttribute('src')) { f.src = u; open.href = u; } });
      }
      if (e.refresh > 0) it.timer = setInterval(() => { if (!div.isConnected) { clearInterval(it.timer); return; } if (div.offsetParent !== null) f.src = f.getAttribute('src'); }, Math.max(5, e.refresh) * 1000);
      own.set(e.id, it);
      for (const [id, x] of own) if (x !== it && !x.div.isConnected) { clearInterval(x.timer); own.delete(id); }
    }
    svgEl('foreignObject', { width: w, height: h }, g).append(it.div);
  }

  // The editor (no page loads while drawing), or a page the browser will not show.
  function placeholder(e, g, w, h, k, editor) {
    const bad = !editor || k === 'bad' || k === 'mixed';
    svgEl('rect', { width: w, height: h, fill: bad && !editor ? '#fff4f2' : '#f7f8f9', stroke: bad ? '#d4342c' : '#9aa3ad', 'stroke-dasharray': editor ? '5 3' : '', rx: 3 }, g);
    // A globe.
    const cx = Math.min(w, h) > 80 ? 28 : 14, cy = cx, r = cx > 20 ? 14 : 8;
    svgEl('circle', { cx, cy, r, fill: 'none', stroke: '#2f6fd0', 'stroke-width': 1.6 }, g);
    svgEl('ellipse', { cx, cy, rx: r / 2.2, ry: r, fill: 'none', stroke: '#2f6fd0', 'stroke-width': 1.2 }, g);
    svgEl('line', { x1: cx - r, y1: cy, x2: cx + r, y2: cy, stroke: '#2f6fd0', 'stroke-width': 1.2 }, g);
    const lines = [e.url ? e.url : message(e, 'empty')];
    if (k === 'bad') lines.push(message(e, 'bad'));
    else if (k === 'mixed') lines.push(message(e, 'mixed'));
    else if (editor && k === 'other') lines.push(message(e, 'other_hint'));
    else if (editor && k === 'own') lines.push(message(e, 'own_hint'));
    const max = Math.max(12, Math.floor((w - cx - r - 16) / 6.6));
    lines.forEach((t, i) => svgEl('text', { x: cx + r + 10, y: cy + i * 18, 'font-size': i ? 12 : 13, 'font-weight': i ? 400 : 600, fill: i && bad ? '#b3261e' : i ? '#5c6670' : '#1d2329', 'font-family': 'system-ui, sans-serif', 'dominant-baseline': 'central' }, g, t.length > max ? t.slice(0, max - 1) + '…' : t));
  }

  // Drawn once: a redraw would load the page again. With {from}/{to} it follows the period.
  const keeps = (e, ctx) => e.type === 'web' && !ctx.editor && !e.anim?.length && !e.visibleWhen?.length;
  window.SkipperWeb = { svgElement, kind, resolve, keeps };
})();
