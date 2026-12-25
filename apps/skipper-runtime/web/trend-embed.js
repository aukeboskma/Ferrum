// Skipper compact trend, for faceplates ("Graph" tab) and process displays.
//
//   const t = SkipperTrend.mount(container, {
//     tags: ['FT01.TT.PV', 'FT01.AT.PV'],   // `{object}` is replaced by opts.object
//     step: 'FT01.Step',                     // optional: step pen drawn as background
//     span_s: 3600, live: true, height: 220, object: 'FT01',
//   });
//   t.update({ span_s: 8 * 3600 }); t.destroy();
//
// `from` and `to` (ms) instead of `span_s` show a fixed period, such as a batch; `bands`
// ([{ start, end, label, key, color }]) then replaces `step` as background.
//
// `ref` ({ label, from, to, parts: [{ start, end, shift }] }) draws the same pens from another
// period over it as dashed lines, each part `shift` ms later (see batch-reference.js);
// `onref(rows)` gets [{ tag, points, refPoints }] each time these are loaded.
//
// Same rules as the trend tool (/trend): a logged value holds until the next one
// (deadband), every pen starts with the value before the window, digital pens get a
// lane, alarm limits are dashed lines and the step pen colours the background with its
// step text. "Open in Trend" opens the full tool with the same pens and window.
(function () {
  'use strict';
  const COLORS = ['#2f62b8', '#b86a1e', '#2e7d4f', '#7b4aa6', '#8a7300', '#16808c'];
  const LANE = new Set(['digital', 'state', 'identity']);
  const SPANS = [3600, 8 * 3600, 86400, 7 * 86400];
  const tr = (k, p, fb) => (window.T ? window.T(k, p) : fb);
  let catalog = null, context = null;

  async function getJson(url) { const r = await fetch(url); if (!r.ok) throw new Error((await r.text()) || r.status); return r.json(); }
  function loadCatalog() { return catalog || (catalog = getJson('/api/trend/tags').then(l => new Map(l.map(t => [t.name, t]))).catch(() => new Map())); }
  function loadContext() {
    return context || (context = getJson('/api/trend/context').then(c => {
      const m = new Map(); for (const t of c.step_texts || []) m.set(`${t.scope}|${t.step_no}`, t);
      return { texts: m, templates: c.templates || {} };
    }).catch(() => ({ texts: new Map(), templates: {} })));
  }
  function stepInfo(ctx, unit, no) {
    const tpl = ctx.templates[unit];
    return ctx.texts.get(`${unit}|${no}`) || (tpl && ctx.texts.get(`${tpl}|${no}`)) || ctx.texts.get(`*|${no}`) || null;
  }
  function hashColor(v) { let h = 0; for (const c of String(v)) h = (h * 31 + c.charCodeAt(0)) | 0; const hues = [210, 30, 150, 270, 50, 185, 330, 100]; return `hsl(${hues[Math.abs(h) % hues.length]} 35% 62%)`; }
  function fmt(v) {
    if (typeof v !== 'number' || Number.isNaN(v)) return v === null || v === undefined ? '–' : String(v);
    const d = Math.abs(v) >= 100 ? 1 : Math.abs(v) >= 10 ? 2 : 3;
    return window.I18n?.number ? window.I18n.number(v, d) : v.toLocaleString(undefined, { maximumFractionDigits: d });
  }
  function hm(ms) { const d = new Date(ms); return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`; }
  function niceStep(raw) { const e = Math.pow(10, Math.floor(Math.log10(raw || 1))); const f = raw / e; return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 2.5 ? 2.5 : f <= 5 ? 5 : 10) * e; }
  const TSTEPS = [60, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400].map(s => s * 1000);

  // [t, value, good, lo, hi, first] with the value before the window first.
  function points(s, from) {
    if (!s) return [];
    const out = [];
    if (s.before) out.push([from, s.text ? s.before.s : s.before.v, s.before.g, null, null, null]);
    if (s.mode === 'raw') for (const p of s.points) out.push([p.t, s.text ? p.s : p.v, p.g, null, null, null]);
    else for (const p of s.points) out.push([p.t, p.l ?? p.f, p.bad === 0 || p.l !== null, p.lo, p.hi, p.f]);
    if (!s.gaps?.length) return out;
    // No server collected data: the line stops at the start of the gap.
    const pts = out.filter((p, i) => !(i === 0 && s.before && s.gaps.some(([a, b]) => p[0] >= a && p[0] < b)));
    for (const [a] of s.gaps) pts.push([a, null, false, null, null, null]);
    return pts.sort((x, y) => x[0] - y[0]);
  }
  function at(pts, t) { let r = null; for (const p of pts) { if (p[0] <= t) r = p; else break; } return r; }

  function mount(container, opts) {
    const o = Object.assign({ tags: [], step: null, span_s: 3600, live: true, height: 220, object: '' }, opts);
    const sub = s => (s || '').replace(/\{object\}/g, o.object || '');
    const root = document.createElement('div');
    root.className = 'ftrend';
    root.style.cssText = 'font:12px system-ui,sans-serif;color:var(--text,#1d2329);position:relative';
    root.innerHTML = `<div class="ft-head" style="display:flex;gap:6px;align-items:center;flex-wrap:wrap;margin-bottom:4px"></div>
      <canvas style="display:block;width:100%;cursor:crosshair"></canvas>
      <div class="ft-cursor" hidden style="position:absolute;width:0;border-left:1px solid var(--text,#1d2329);pointer-events:none"></div>
      <div class="ft-tip" hidden style="position:absolute;width:max-content;font-variant-numeric:tabular-nums;pointer-events:none;background:var(--panel,#fff);border:1px solid var(--line,#d3d8de);border-radius:6px;padding:4px 6px;box-shadow:0 2px 8px rgb(var(--shade, 0 0 0) / .12);white-space:nowrap"></div>`;
    container.appendChild(root);
    const head = root.querySelector('.ft-head'), cv = root.querySelector('canvas'), tip = root.querySelector('.ft-tip'), line = root.querySelector('.ft-cursor');
    const g = cv.getContext('2d');
    let data = new Map(), refData = new Map(), from = 0, to = 0, hover = null, hoverX = null, tipW = 0, timer = null, seq = 0, cat = new Map(), ctx = { texts: new Map(), templates: {} };

    // Only historised tags (the catalog); an empty catalog means it could not be read.
    const logged = t => !cat.size || cat.has(t);
    // With an object, a name may be one of its attributes: Level or TT.PV for FT01.TT.PV.
    const full = t => (!t || !o.object || cat.has(t) || !cat.has(`${o.object}.${t}`) ? t : `${o.object}.${t}`);
    const tags = () => o.tags.map(t => full(sub(t))).filter(t => t && logged(t));
    const stepTag = () => { const t = full(sub(o.step)); return t && logged(t) ? t : null; };
    function css(n, fb) { return getComputedStyle(root).getPropertyValue(n).trim() || fb; }

    function header() {
      head.textContent = '';
      tags().forEach((t, i) => {
        const s = data.get(t); const pts = points(s, from); const last = pts[pts.length - 1];
        const info = cat.get(t) || {};
        const chip = document.createElement('span');
        chip.style.cssText = 'display:inline-flex;gap:4px;align-items:center';
        chip.innerHTML = `<span style="display:inline-block;width:10px;height:3px;border-radius:2px;background:${COLORS[i % COLORS.length]}"></span>`;
        const name = document.createElement('span'); name.textContent = t.startsWith(o.object + '.') ? t.slice(o.object.length + 1) : t;
        const val = document.createElement('b'); val.textContent = `${last ? fmt(last[1]) : '–'}${info.unit ? ' ' + info.unit : ''}`;
        chip.append(name, val); head.appendChild(chip);
      });
      if (o.ref) {
        const r = document.createElement('span'); r.style.cssText = 'display:inline-flex;gap:4px;align-items:center;color:var(--muted,#66707a)';
        r.innerHTML = '<span style="display:inline-block;width:18px;border-top:2px dashed currentColor"></span>'; r.append(o.ref.label); head.appendChild(r);
      }
      const grow = document.createElement('span'); grow.style.flex = '1'; head.appendChild(grow);
      if (!o.to) for (const sp of SPANS) {
        const b = document.createElement('button'); b.type = 'button';
        b.textContent = sp % 86400 === 0 ? tr('trend.embed.days', { count: sp / 86400 }, `${sp / 86400} d`) : tr('trend.embed.hours', { count: sp / 3600 }, `${sp / 3600} h`);
        b.style.cssText = `font:inherit;font-size:12px;padding:1px 6px;border-radius:5px;cursor:pointer;border:1px solid var(--line,#d3d8de);background:${sp === o.span_s ? 'var(--accent-fill,#2457c5)' : 'transparent'};color:${sp === o.span_s ? '#fff' : 'inherit'}`;
        b.onclick = () => { o.span_s = sp; load(); };
        head.appendChild(b);
      }
      const a = document.createElement('a');
      const pens = tags().map(tag => ({ tag })); if (stepTag()) pens.push({ tag: stepTag(), kind: 'state', display: 'background' });
      a.href = '/trend#' + encodeURIComponent(JSON.stringify(o.to ? { pens, span: o.to - o.from, to: o.to } : { pens, span: o.span_s * 1000 }));
      a.target = '_blank'; a.rel = 'noopener'; a.textContent = tr('trend.embed.open', undefined, 'Open in Trend') + ' ↗';
      a.style.cssText = 'font-size:12px;color:var(--accent,#2457c5);text-decoration:none;margin-left:4px';
      head.appendChild(a);
    }

    const refPoints = t => o.ref ? points(refData.get(t), o.ref.from) : [];

    // A line through points; `end`: where the last value holds until.
    function trace(pts, X, ys, end) {
      g.lineWidth = 1.6; g.beginPath();
      let pen = false, prev = null;
      for (const [tt, v, good, lo, hi, first] of pts) {
        const x = X(tt);
        if (typeof v !== 'number' || !good) { if (pen) g.lineTo(x, prev); pen = false; continue; }
        const yf = ys(first ?? v), yl = ys(v);
        if (!pen) { g.moveTo(x, yf); pen = true; } else { g.lineTo(x, prev); g.lineTo(x, yf); }
        if (lo !== null && lo !== undefined) { g.lineTo(x, ys(lo)); g.lineTo(x, ys(hi)); }
        g.lineTo(x, yl); prev = yl;
      }
      if (pen) g.lineTo(end, prev);
      g.stroke(); g.lineWidth = 1;
    }

    // The reference in its parts, each in its own place.
    function drawRef(t, X, ys, top, h) {
      const pts = refPoints(t); if (!pts.length) return;
      for (const p of o.ref.parts) {
        const x0 = X(p.start + p.shift), x1 = X(p.end + p.shift); if (x1 <= x0) continue;
        g.save(); g.beginPath(); g.rect(x0, top, x1 - x0, h); g.clip();
        g.globalAlpha = .75; g.setLineDash([5, 4]);
        const first = pts.findLastIndex(q => q[0] <= p.start);
        trace(pts.filter((q, i) => i >= first && q[0] < p.end), tt => X(tt + p.shift), ys, x1);
        g.restore();
      }
    }

    function draw() {
      const w = Math.max(200, root.clientWidth || container.clientWidth || 400);
      const dpr = window.devicePixelRatio || 1;
      const all = tags(); const info = t => cat.get(t) || { kind: 'analog' };
      const facts = all.filter(t => !LANE.has(info(t).kind)), lanes = all.filter(t => LANE.has(info(t).kind));
      const laneH = 14, timeH = 16;
      const H = Math.max(120, o.height);
      const plotTop = 4, plotH = H - timeH - lanes.length * laneH - 6;
      cv.style.height = H + 'px'; cv.width = Math.round(w * dpr); cv.height = Math.round(H * dpr);
      g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, w, H); g.textBaseline = 'middle'; g.font = '11px system-ui,sans-serif';
      // scales: pens with the same unit share one; at most two axes (left, right)
      const groups = [];
      for (const t of facts) { const u = info(t).unit || t; let gr = groups.find(x => x.key === u); if (!gr) groups.push(gr = { key: u, unit: info(t).unit, tags: [] }); gr.tags.push(t); }
      for (const gr of groups) {
        let lo = Infinity, hi = -Infinity;
        for (const t of gr.tags) for (const p of [...points(data.get(t), from), ...refPoints(t)]) if (typeof p[1] === 'number' && p[2]) { lo = Math.min(lo, p[3] ?? p[1], p[1]); hi = Math.max(hi, p[4] ?? p[1], p[1]); }
        if (!Number.isFinite(lo)) { lo = 0; hi = 1; } if (lo === hi) { lo -= 1; hi += 1; }
        const pad = (hi - lo) * .08; gr.lo = lo - pad; gr.hi = hi + pad;
      }
      const left = 44, right = w - (groups.length > 1 ? 44 : 8);
      const X = t => left + (t - from) / (to - from) * (right - left);
      const end = Math.min(Date.now(), to);
      g.fillStyle = css('--plot', '#f7f8f9'); g.fillRect(left, plotTop, right - left, plotH);
      // step background
      const st = stepTag();
      if (st) {
        const pts = points(data.get(st), from); const unit = st.split('.')[0];
        for (let i = 0; i < pts.length; i++) {
          const [t, v, good] = pts[i]; let j = i; while (j + 1 < pts.length && pts[j + 1][1] === v) j++;
          const t1 = j + 1 < pts.length ? pts[j + 1][0] : end; i = j;
          if (!good || !v) continue;
          const x0 = Math.max(left, X(Math.max(t, from))), x1 = Math.min(right, X(t1)); if (x1 <= x0) continue;
          const si = stepInfo(ctx, unit, v);
          g.fillStyle = hashColor(si?.phase_key || si?.phase || v); g.globalAlpha = .2; g.fillRect(x0, plotTop, x1 - x0, plotH); g.globalAlpha = 1;
          const label = si ? `${v} ${si.text}` : String(v);
          if (x1 - x0 > g.measureText(label).width + 6) { g.fillStyle = css('--muted', '#66707a'); g.textAlign = 'left'; g.fillText(label, x0 + 3, plotTop + 8); }
          else if (x1 - x0 > g.measureText(String(v)).width + 4) { g.fillStyle = css('--muted', '#66707a'); g.textAlign = 'left'; g.fillText(String(v), x0 + 2, plotTop + 8); }
        }
      }
      for (const b of o.bands || []) {
        const x0 = Math.max(left, X(b.start)), x1 = Math.min(right, X(b.end ?? end)); if (x1 <= x0) continue;
        g.fillStyle = b.color || hashColor(b.key ?? b.label); g.globalAlpha = .2; g.fillRect(x0, plotTop, x1 - x0, plotH); g.globalAlpha = 1;
        const label = [b.label, b.short].find(l => l && x1 - x0 > g.measureText(l).width + 6);
        if (label) { g.fillStyle = css('--muted', '#66707a'); g.textAlign = 'left'; g.fillText(label, x0 + 3, plotTop + 8); }
      }
      // time grid
      const step = TSTEPS.find(s => (right - left) / ((to - from) / s) >= 70) ?? TSTEPS[TSTEPS.length - 1];
      const tz = new Date(from).getTimezoneOffset() * -60000;
      g.strokeStyle = css('--grid', '#e1e4e8'); g.fillStyle = css('--muted', '#66707a'); g.textAlign = 'center';
      for (let t = Math.ceil((from + tz) / step) * step - tz; t <= to; t += step) {
        const x = Math.round(X(t)) + .5; g.beginPath(); g.moveTo(x, plotTop); g.lineTo(x, H - timeH); g.stroke();
        g.fillText(step >= 86400000 ? new Date(t).toLocaleDateString(undefined, { day: '2-digit', month: '2-digit' }) : hm(t), x, H - timeH / 2);
      }
      // axes + lines
      groups.slice(0, 2).forEach((gr, gi) => {
        const ys = v => plotTop + plotH - (v - gr.lo) / (gr.hi - gr.lo) * plotH; gr.ys = ys;
        const nice = niceStep((gr.hi - gr.lo) / Math.max(2, Math.round(plotH / 35)));
        g.fillStyle = COLORS[all.indexOf(gr.tags[0]) % COLORS.length]; g.textAlign = gi ? 'left' : 'right';
        for (let v = Math.ceil(gr.lo / nice) * nice; v <= gr.hi; v += nice) {
          const y = Math.round(ys(v)) + .5;
          if (!gi) { g.strokeStyle = css('--grid', '#e1e4e8'); g.beginPath(); g.moveTo(left, y); g.lineTo(right, y); g.stroke(); }
          if (y > plotTop + 5 && y < plotTop + plotH - 5) g.fillText(fmt(+v.toFixed(6)), gi ? right + 4 : left - 4, y);
        }
      });
      g.save(); g.beginPath(); g.rect(left, plotTop, right - left, plotH); g.clip();
      for (const gr of groups) {
        const ys = gr.ys || (v => plotTop + plotH - (v - gr.lo) / (gr.hi - gr.lo) * plotH);
        for (const t of gr.tags) {
          for (const lim of info(t).limits || []) {
            if (lim.value < gr.lo || lim.value > gr.hi) continue;
            const y = Math.round(ys(lim.value)) + .5; g.strokeStyle = window.SkipperAlarms?.color(lim.priority) || '#d9730d'; g.setLineDash([2, 4]);
            g.beginPath(); g.moveTo(left, y); g.lineTo(right, y); g.stroke(); g.setLineDash([]);
          }
          g.strokeStyle = COLORS[all.indexOf(t) % COLORS.length];
          drawRef(t, X, ys, plotTop, plotH);
          const pts = points(data.get(t), from); if (!pts.length) continue;
          trace(pts, tt => X(Math.max(tt, from)), ys, X(end));
        }
      }
      g.restore();
      g.strokeStyle = css('--line', '#d3d8de'); g.strokeRect(left + .5, plotTop + .5, right - left - 1, plotH - 1);
      // digital / state lanes
      lanes.forEach((t, li) => {
        const y = plotTop + plotH + 3 + li * laneH, c = COLORS[all.indexOf(t) % COLORS.length];
        g.fillStyle = css('--muted', '#66707a'); g.textAlign = 'right'; g.fillText(t.split('.').slice(-2).join('.').slice(-8), left - 4, y + laneH / 2);
        const pts = points(data.get(t), from);
        for (let i = 0; i < pts.length; i++) {
          const [tt, v, good] = pts[i]; const t1 = i + 1 < pts.length ? pts[i + 1][0] : end;
          const x0 = X(Math.max(tt, from)), x1 = X(Math.min(t1, end)); if (x1 <= x0 || !good || !v) continue;
          g.fillStyle = info(t).kind === 'digital' ? c : hashColor(v); g.fillRect(x0, y + 2, x1 - x0, laneH - 5);
        }
      });
      draw.geom = { left, right, from, to, top: plotTop, bottom: H - timeH }; showTip();
    }

    function refAt(tag) {
      const part = o.ref?.parts.find(p => hover >= p.start + p.shift && hover < p.end + p.shift);
      const p = part && at(refPoints(tag), hover - part.shift);
      return p ? ` <span style="color:var(--muted,#66707a)">(${esc(o.ref.label)}: ${esc(fmt(p[1]))})</span>` : '';
    }

    // The cursor and its values, where the mouse is; the chart itself is not drawn again.
    function showTip() {
      const gm = draw.geom; if (!gm) return;
      const x = hoverX; if (x === null || x < gm.left || x > gm.right) { hover = null; tipW = 0; line.hidden = tip.hidden = true; return; }
      hover = gm.from + (x - gm.left) / (gm.right - gm.left) * (gm.to - gm.from);
      line.hidden = false; line.style.left = x + 'px'; line.style.top = cv.offsetTop + gm.top + 'px'; line.style.height = gm.bottom - gm.top + 'px';
      const rows = tags().map((t, i) => { const p = at(points(data.get(t), from), hover); return `<div><span style="display:inline-block;width:8px;height:3px;background:${COLORS[i % COLORS.length]};vertical-align:middle"></span> ${esc(t)}: <b>${p ? esc(fmt(p[1])) : '–'}</b>${refAt(t)}</div>`; });
      const st = stepTag();
      if (st) { const p = at(points(data.get(st), from), hover); if (p && p[1]) { const si = stepInfo(ctx, st.split('.')[0], p[1]); rows.push(`<div>${esc(st)}: <b>${esc(si ? `${p[1]} ${si.text}` : p[1])}</b></div>`); } }
      tip.innerHTML = `<div style="font-weight:600">${esc(window.I18n?.dateTime ? window.I18n.dateTime(hover) : new Date(hover).toLocaleString())}</div>${rows.join('')}`;
      tip.hidden = false; tip.style.minWidth = ''; const tw = tipW = Math.max(tipW, tip.offsetWidth); tip.style.minWidth = tw + 'px';
      tip.style.left = (x + 12 + tw > root.clientWidth ? x - tw - 12 : x + 12) + 'px'; tip.style.top = '28px';
    }
    const esc = v => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
    cv.addEventListener('pointermove', e => { hoverX = e.offsetX; showTip(); });
    cv.addEventListener('pointerleave', () => { hoverX = null; showTip(); });

    async function load() {
      const my = ++seq; to = o.to || Date.now(); from = o.to ? o.from : to - o.span_s * 1000;
      [cat, ctx] = await Promise.all([loadCatalog(), loadContext()]);
      const list = [...new Set([...tags(), stepTag()].filter(Boolean))];
      if (list.length) {
        const width = Math.max(200, Math.round(root.clientWidth || 400) - 60);
        const get = (a, b) => getJson(`/api/trend/data?tags=${encodeURIComponent(list.join(','))}&from=${new Date(a).toISOString()}&to=${new Date(b).toISOString()}&width=${width}`)
          .then(d => new Map(d.series.map(s => [s.tag, Object.assign(s, { gaps: d.gaps })])));
        try {
          const [own, ref] = await Promise.all([get(from, to), o.ref ? get(o.ref.from, o.ref.to) : new Map()]);
          if (my !== seq) return;
          data = own; refData = ref;
          if (o.ref) o.onref?.(tags().filter(t => !LANE.has(cat.get(t)?.kind)).map(tag => ({ tag, unit: cat.get(tag)?.unit, points: points(data.get(tag), from), refPoints: refPoints(tag) })));
        } catch (e) { head.textContent = tr('trend.embed.error', { msg: e.message }, 'Trend: ' + e.message); return; }
      }
      header(); draw();
    }

    function schedule() {
      clearInterval(timer);
      if (o.live && !o.to) timer = setInterval(() => { if (!root.isConnected) { clearInterval(timer); return; } if (root.offsetParent !== null) load(); }, o.span_s <= 86400 ? 10000 : 60000);
    }
    const ro = window.ResizeObserver ? new ResizeObserver(() => draw()) : null;
    if (ro) ro.observe(root);
    load(); schedule();
    return {
      update(next) { Object.assign(o, next || {}); load(); schedule(); },
      destroy() { clearInterval(timer); if (ro) ro.disconnect(); root.remove(); },
      reload: load,
    };
  }

  const SVGNS = 'http://www.w3.org/2000/svg';
  // Live trends of display elements, by element id: a redraw of the display moves the
  // same trend into the new element instead of loading it again.
  const live = new Map();

  // Display element { type: 'trend', x, y, w, h, object?, tags: [], step?, span_s?, live? }.
  // Tags without a dot are attributes of `object`. Called by hmi-render.js drawElement().
  function svgElement(e, g, ctx) {
    const w = e.w || 360, h = e.h || 200;
    const tags = (e.tags || []).filter(Boolean);
    if (ctx.editor || !window.ResizeObserver) {
      const r = document.createElementNS(SVGNS, 'rect');
      for (const [k, v] of Object.entries({ width: w, height: h, rx: 4, fill: '#f7f8f9', stroke: '#9aa3ad', 'stroke-dasharray': '4 3' })) r.setAttribute(k, v);
      const pl = document.createElementNS(SVGNS, 'polyline');
      const pts = [0, .55, .55, .35, .35, .6, .6, .3].map((y, i) => `${8 + i * (w - 16) / 7},${h * (y + .1)}`).join(' ');
      for (const [k, v] of Object.entries({ points: pts, fill: 'none', stroke: COLORS[0], 'stroke-width': 1.5 })) pl.setAttribute(k, v);
      const t = document.createElementNS(SVGNS, 'text');
      for (const [k, v] of Object.entries({ x: 8, y: h - 8, 'font-size': 13, fill: '#66707a', 'font-family': 'system-ui, sans-serif' })) t.setAttribute(k, v);
      t.textContent = `${tr('nav.trend', undefined, 'Trend')} ${e.object ? e.object + ': ' : ''}${tags.join(', ') || '–'}${e.step ? ' · ' + e.step : ''}`;
      g.append(r, pl, t);
      return;
    }
    const key = JSON.stringify([tags, e.step, e.object, e.span_s, e.live, w, h]);
    let it = live.get(e.id);
    if (it && it.key !== key) { it.view.destroy(); it = null; }
    if (!it) {
      const div = document.createElement('div');
      div.className = 'on-display';
      div.style.cssText = `width:${w}px;height:${h}px;box-sizing:border-box;padding:4px 6px;background:var(--panel);border:1px solid var(--line);border-radius:4px;overflow:hidden`;
      const view = mount(div, { tags, step: e.step || null, object: e.object || '', span_s: e.span_s || 3600, live: e.live !== false, height: h - 36 });
      it = { key, div, view };
      live.set(e.id, it);
      for (const [id, x] of live) if (x !== it && !x.div.isConnected) { x.view.destroy(); live.delete(id); }
    }
    const fo = document.createElementNS(SVGNS, 'foreignObject');
    fo.setAttribute('width', w); fo.setAttribute('height', h);
    fo.appendChild(it.div);
    g.appendChild(fo);
  }

  // Faceplate control { type: 'trend', attrs: [], inline: true, step?, span_s?, height? }
  // (the "Graph" tab). Without inline it stays the "Open trend" button. Returns whether
  // it drew the trend. Called by hmi-render.js renderFaceplate().
  function faceplateControl(body, c, obj, ctx) {
    if (!c.inline) return false;
    const tags = (c.attrs || []).filter(Boolean);
    const box = document.createElement('div'); box.style.cssText = 'flex:1 1 100%;min-width:280px';
    body.appendChild(box);
    mount(box, { tags, step: c.step || null, object: obj, span_s: c.span_s || 3600, height: c.height || 200, live: !ctx.preview });
    return true;
  }

  window.SkipperTrend = { mount, svgElement, faceplateControl };
})();
