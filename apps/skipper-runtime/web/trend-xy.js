// Trend tool: two pens against each other, such as a temperature against a flow. It uses the
// pens, the window and the data of the trend; every point is one moment in the window at which
// both have a good value.
(function () {
  'use strict';
  const SAMPLES = 1000, R = 2.6, PAD = { l: 78, r: 16, t: 14, b: 44 };

  // [{ t, x, y }]: both pens at evenly spread moments; `lag` (ms) takes y that much later.
  function pairs(xAt, yAt, from, to, lag, n = SAMPLES) {
    const out = [];
    for (let i = 0; i < n; i++) {
      const t = from + (i + .5) * (to - from) / n; if (t + lag >= to || t + lag < from) continue;
      const x = xAt(t), y = yAt(t + lag);
      if (x !== null && y !== null) out.push({ t, x, y });
    }
    return out;
  }

  // The straight line that fits best, and the part of the spread in y that it explains (r2).
  function fit(points) {
    const n = points.length; if (n < 3) return null;
    let mx = 0, my = 0; for (const p of points) { mx += p.x / n; my += p.y / n; }
    let xx = 0, xy = 0, yy = 0;
    for (const p of points) { const a = p.x - mx, b = p.y - my; xx += a * a; xy += a * b; yy += b * b; }
    if (!(xx > 1e-12 * Math.max(1, mx * mx) * n) || !(yy > 1e-12 * Math.max(1, my * my) * n)) return null;
    const a = xy / xx; return { a, b: my - a * mx, r2: xy * xy / (xx * yy) };
  }

  if (typeof module !== 'undefined') { module.exports = { pairs, fit }; return; }

  const $ = s => document.querySelector(s);
  let h = null, box = null, cv = null, tip = null, points = [], geom = null, near = null;

  // {st, pk, penName, valueAt, laneKinds, colors, fmtNum, fmtTime, esc, css, niceStep, batchAt,
  //  stepInfo, changed(), goTo(t)} from trend.html.
  function init(helpers) {
    h = helpers; box = $('#xy-panel');
    box.innerHTML = `<div class="toolbar">
        <label class="small">X <select id="xy-x"></select></label><button class="btn small" id="xy-swap" title="${h.esc(T('trend.xy.swap'))}">⇄</button>
        <label class="small">Y <select id="xy-y"></select></label>
        <label class="small" title="${h.esc(T('trend.xy.lag_tip'))}">${h.esc(T('trend.xy.lag'))} <input id="xy-lag" type="number" min="0" step="any" style="width:70px"></label>
        <label class="small">${h.esc(T('trend.xy.by'))} <select id="xy-by">${['time', 'step', 'batch'].map(k => `<option value="${k}">${h.esc(T('trend.xy.by_' + k))}</option>`).join('')}</select></label>
        <span class="grow"></span><span class="small" id="xy-fit"></span></div>
      <div style="position:relative"><canvas id="xy-plot" style="display:block;width:100%"></canvas>
        <div id="xy-tip" hidden style="position:absolute;pointer-events:none;background:var(--panel);border:1px solid var(--line);border-radius:6px;padding:4px 8px;font-size:12px;box-shadow:0 2px 8px rgb(var(--shade, 0 0 0) / .15);white-space:nowrap"></div>
        <div class="empty" id="xy-empty" hidden></div></div>
      <div class="toolbar small muted" id="xy-legend" style="border-top:1px solid var(--line);border-bottom:0;flex-wrap:wrap"></div>`;
    cv = $('#xy-plot'); tip = $('#xy-tip');
    const set = (k, f) => e => { h.st.xy[k] = f(e.target.value); h.changed(); draw(); };
    $('#xy-x').onchange = set('x', v => v); $('#xy-y').onchange = set('y', v => v); $('#xy-by').onchange = set('by', v => v);
    $('#xy-lag').onchange = set('lag', v => Math.max(0, +v || 0));
    $('#xy-swap').onclick = () => { const o = h.st.xy; [o.x, o.y] = [o.y, o.x]; h.changed(); draw(); };
    cv.onpointermove = hover; cv.onpointerleave = () => { near = null; tip.hidden = true; draw(); };
    cv.onclick = () => { if (near) h.goTo(near.t); };
  }

  // Which pens; one that was removed makes way for another.
  function choose() {
    const o = h.st.xy, was = o.x + '|' + o.y, pens = h.st.pens.filter(p => !h.laneKinds.has(p.kind)), has = k => pens.some(p => h.pk(p) === k);
    if (!has(o.x)) o.x = pens.map(h.pk).find(k => k !== o.y) ?? null;
    if (!has(o.y)) o.y = pens.map(h.pk).find(k => k !== o.x) ?? null;
    if (o.x + '|' + o.y !== was) h.changed();
    for (const k of ['x', 'y']) { const s = $('#xy-' + k); s.replaceChildren(...pens.map(p => new Option(h.penName(p), h.pk(p)))); s.value = o[k] ?? ''; }
    $('#xy-by').value = o.by; if (document.activeElement !== $('#xy-lag')) $('#xy-lag').value = o.lag || 0;
    const find = k => pens.find(p => h.pk(p) === k);
    return [find(o.x), find(o.y)];
  }

  function axis(pen, values) {
    if (pen.min !== null && pen.max !== null && pen.max > pen.min) return [pen.min, pen.max];
    let lo = Infinity, hi = -Infinity; for (const v of values) { lo = Math.min(lo, v); hi = Math.max(hi, v); }
    if (lo === hi) { lo -= 1; hi += 1; }
    const pad = (hi - lo) * .04, nice = h.niceStep((hi - lo) / 6);
    return [lo >= 0 && lo - pad < 0 ? 0 : Math.floor((lo - pad) / nice) * nice, Math.ceil((hi + pad) / nice) * nice];
  }

  // Batch and step of a moment: of the unit of one of the pens, or else of the only batch then.
  function where(t, units) {
    let b = null; for (const u of units) if ((b = h.batchAt(u, t))) break;
    if (!b) { const all = h.st.batches.filter(b => t >= b.start && t <= (b.end ?? Date.now())); if (all.length === 1) b = all[0]; }
    const s = b && b.steps.findLast(s => s.start <= t && t <= (s.end ?? Infinity));
    const info = s && h.stepInfo(b.unit, s.step_no);
    return { batch: b ? `${b.unit} ${b.batch_id}` : null, step: s ? [s.step_no ?? s.element, info?.text].filter(x => x !== undefined && x !== null && x !== '').join(' ') : null };
  }

  function draw() {
    if (!h.st.xy) return;
    const [px, py] = choose(), { st, css } = h, from = st.to - st.span, to = st.to, o = st.xy;
    const at = p => { const s = st.data.get(h.pk(p)); return t => { const v = s && t <= Date.now() ? h.valueAt(s, t) : null; return v && v[2] && typeof v[1] === 'number' ? v[1] : null; }; };
    points = px && py ? pairs(at(px), at(py), from, to, (o.lag || 0) * 1000) : [];
    const none = !points.length; $('#xy-empty').hidden = !none; cv.hidden = none;
    $('#xy-legend').replaceChildren(); $('#xy-fit').textContent = '';
    if (none) { geom = null; tip.hidden = true; $('#xy-empty').textContent = T(px && py ? 'trend.xy.none' : 'trend.xy.two'); return; }

    const w = Math.max(300, box.clientWidth), H = Math.max(320, Math.min(640, Math.round(innerHeight * .6))), dpr = window.devicePixelRatio || 1;
    cv.style.height = H + 'px'; cv.width = Math.round(w * dpr); cv.height = Math.round(H * dpr);
    const g = cv.getContext('2d'); g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, w, H);
    const L = PAD.l, Rt = w - PAD.r, Tp = PAD.t, B = H - PAD.b;
    const [x0, x1] = axis(px, points.map(p => p.x)), [y0, y1] = axis(py, points.map(p => p.y));
    const X = v => L + (v - x0) / (x1 - x0) * (Rt - L), Y = v => B - (v - y0) / (y1 - y0) * (B - Tp);
    geom = { X, Y };
    g.fillStyle = css('--plot'); g.fillRect(L, Tp, Rt - L, B - Tp); g.font = '12px system-ui, sans-serif'; g.textBaseline = 'middle';
    const ticks = (a, b, n, f) => { const s = h.niceStep((b - a) / n); for (let v = Math.ceil(a / s - 1e-9) * s; v <= b + s / 1000; v += s) f(v, h.fmtNum(Math.abs(v) < s / 1000 ? 0 : v, s)); };
    g.strokeStyle = css('--grid'); g.fillStyle = css('--muted'); g.lineWidth = 1;
    g.textAlign = 'center'; ticks(x0, x1, 8, (v, s) => { const x = Math.round(X(v)) + .5; g.beginPath(); g.moveTo(x, Tp); g.lineTo(x, B); g.stroke(); g.fillText(s, x, B + 12); });
    g.textAlign = 'right'; ticks(y0, y1, 6, (v, s) => { const y = Math.round(Y(v)) + .5; g.beginPath(); g.moveTo(L, y); g.lineTo(Rt, y); g.stroke(); g.fillText(s, L - 6, y); });
    const title = p => h.penName(p) + (p.unit ? ` [${p.unit}]` : '');
    g.fillStyle = css('--text'); g.textAlign = 'center'; g.fillText(title(px), (L + Rt) / 2, H - 10);
    g.save(); g.translate(12, (Tp + B) / 2); g.rotate(-Math.PI / 2); g.fillText(title(py), 0, 0); g.restore();

    // Colours: older moments fainter, or one for each step or batch.
    const units = [...new Set([px, py].map(p => p.tag.split('.')[0]))], groups = new Map();
    if (o.by !== 'time') for (const p of points) { p.group = where(p.t, units)[o.by]; if (p.group !== null && !groups.has(p.group)) groups.set(p.group, h.colors[groups.size % h.colors.length]); }
    g.save(); g.beginPath(); g.rect(L, Tp, Rt - L, B - Tp); g.clip();
    for (const p of points) {
      if (o.by === 'time') { g.fillStyle = css('--accent'); g.globalAlpha = .12 + .78 * (p.t - from) / (to - from); }
      else { g.fillStyle = groups.get(p.group) || css('--muted'); g.globalAlpha = p.group === null ? .3 : .7; }
      g.beginPath(); g.arc(X(p.x), Y(p.y), R, 0, 7); g.fill();
    }
    g.globalAlpha = 1; const f = fit(points);
    if (f) {
      g.strokeStyle = css('--text'); g.setLineDash([6, 4]); g.beginPath(); g.moveTo(X(x0), Y(f.a * x0 + f.b)); g.lineTo(X(x1), Y(f.a * x1 + f.b)); g.stroke(); g.setLineDash([]);
      const n = v => I18n.num(v, Math.abs(v) >= 100 ? 1 : Math.abs(v) >= 1 ? 2 : 4);
      $('#xy-fit').textContent = T('trend.xy.fit', { formula: `Y = ${n(f.a)} × X ${f.b < 0 ? '−' : '+'} ${n(Math.abs(f.b))}`, pct: I18n.num(f.r2 * 100, 0) });
      $('#xy-fit').title = T('trend.xy.fit_tip');
    }
    if (near) { g.strokeStyle = css('--text'); g.lineWidth = 2; g.beginPath(); g.arc(X(near.x), Y(near.y), 6, 0, 7); g.stroke(); }
    g.restore(); g.strokeStyle = css('--line'); g.lineWidth = 1; g.strokeRect(L + .5, Tp + .5, Rt - L - 1, B - Tp - 1);

    const leg = $('#xy-legend'), dot = (c, text) => { const s = document.createElement('span'); s.innerHTML = `<span style="display:inline-block;width:10px;height:10px;border-radius:5px;background:${c};vertical-align:-1px"></span> ${h.esc(text)}`; leg.append(s); };
    if (o.by === 'time') {
      const s = document.createElement('span'); s.innerHTML = `${h.esc(h.fmtTime(from, true))} <span style="display:inline-block;width:120px;height:8px;border-radius:4px;vertical-align:0;background:linear-gradient(90deg, color-mix(in srgb, var(--accent) 12%, transparent), var(--accent))"></span> ${h.esc(h.fmtTime(to, true))}`; leg.append(s);
    } else {
      for (const [k, c] of [...groups].slice(0, 20)) dot(c, k);
      if (points.some(p => p.group === null)) dot('var(--muted)', T('trend.xy.no_batch'));
    }
    const help = document.createElement('span'); help.style.marginLeft = 'auto'; help.textContent = T('trend.xy.help'); leg.append(help);
  }

  function hover(e) {
    if (!geom) return;
    let best = 15 * 15; near = null;
    for (const p of points) { const a = geom.X(p.x) - e.offsetX, b = geom.Y(p.y) - e.offsetY, d = a * a + b * b; if (d < best) { best = d; near = p; } }
    cv.style.cursor = near ? 'pointer' : ''; draw();
    if (!near) { tip.hidden = true; return; }
    const [px, py] = choose(), w = where(near.t, [...new Set([px, py].map(p => p.tag.split('.')[0]))]);
    const line = (p, v) => `<div>${h.esc(h.penName(p))}: <b>${h.esc(h.fmtNum(v))}</b> ${h.esc(p.unit || '')}</div>`;
    tip.innerHTML = `<div><b>${h.esc(h.fmtTime(near.t, true))}</b></div>${line(px, near.x)}${line(py, near.y)}${w.batch ? `<div class="muted">${h.esc([w.batch, w.step].filter(Boolean).join(' · '))}</div>` : ''}`;
    tip.hidden = false; const x = geom.X(near.x);
    tip.style.left = (x + 14 + tip.offsetWidth > box.clientWidth ? x - tip.offsetWidth - 14 : x + 14) + 'px'; tip.style.top = Math.max(0, geom.Y(near.y) - 30) + 'px';
  }

  window.TrendXY = { init, draw };
})();
