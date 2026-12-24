// Trend tool: events (/events). One row per condition that has to do with a pen: the tag
// itself, another tag of its object, or a condition that uses the pen. A bar from begin to end
// with the reason in it; without a reason it is hatched. Data: /api/events.
(function () {
  'use strict';
  const S = { list: [] };
  const end = e => e.ended ?? Date.now();
  const why = e => e.reason ? (e.group ? `${e.group}: ${e.reason}` : e.reason) : T('event.no_reason');

  async function load(tags, from, to) {
    if (!tags.length) { S.list = []; return; }
    try {
      const p = new URLSearchParams({ tags: [...new Set(tags)].join(','), from: new Date(from).toISOString(), to: new Date(to).toISOString() });
      const r = await fetch('/api/events?' + p);
      S.list = r.ok ? (await r.json()).events : [];
    } catch { S.list = []; }
  }

  function rows(from, to) {
    const shown = S.list.filter(e => e.began < to && end(e) > from);
    return [...new Set(shown.map(e => e.tag))].sort().map(tag => ({ type: 'event', unit: tag, list: shown.filter(e => e.tag === tag) }));
  }

  // In the shape of a phase, for the click that zooms.
  function at(row, t) { const e = row.list.find(e => t >= e.began && t <= end(e)); return e ? { start: e.began, end: e.ended } : null; }

  function hatch(ctx, x, y, w, h) {
    ctx.save(); ctx.beginPath(); ctx.rect(x, y, w, h); ctx.clip(); ctx.beginPath();
    for (let i = x - h - (x - h) % 6; i < x + w; i += 6) { ctx.moveTo(i, y + h); ctx.lineTo(i + h, y); }
    ctx.lineWidth = 1; ctx.globalAlpha = .55; ctx.stroke(); ctx.restore();
  }

  // h: see trend-runs.js
  function draw(row, y, height, h) {
    const { ctx, L } = h;
    ctx.fillStyle = h.css('--muted'); ctx.textAlign = 'right'; ctx.font = '11px system-ui, sans-serif';
    let name = row.unit;
    while (name.length > 4 && ctx.measureText(name + '…').width > L.left - 12) name = name.slice(0, -1);
    ctx.fillText(name === row.unit ? name : name + '…', L.left - 6, y + height / 2 + 1);
    for (const e of row.list) {
      const x0 = Math.max(L.left, L.X(e.began)), x1 = Math.min(L.right, L.X(end(e))); if (x1 <= x0) continue;
      const w = Math.max(2, x1 - x0), over = h.hover !== null && h.hover >= e.began && h.hover <= end(e) && h.hoverRow === `event:${row.unit}`;
      if (e.reason) { ctx.fillStyle = h.color(e.group || e.reason); ctx.globalAlpha = over ? 1 : .8; ctx.fillRect(x0, y + 1, w, height); ctx.globalAlpha = 1; }
      else { ctx.strokeStyle = h.css('--bad'); hatch(ctx, x0, y + 1, w, height); ctx.strokeRect(x0 + .5, y + 1.5, Math.max(1, w - 1), height - 1); }
      if (over) {
        ctx.fillStyle = h.css('--bad'); ctx.globalAlpha = .07; ctx.fillRect(x0, L.mainTop, x1 - x0, L.mainH); ctx.globalAlpha = 1;
        ctx.strokeStyle = h.css('--text'); ctx.strokeRect(x0 + .5, y + 1.5, Math.max(1, w - 1), height - 1);
      }
      const label = `${why(e)} · ${h.fmtDur(end(e) - e.began)}`; ctx.font = '11px system-ui, sans-serif';
      const text = ctx.measureText(label).width;
      if (w > text + 10) {
        if (!e.reason) { ctx.fillStyle = h.css('--panel'); ctx.fillRect(x0 + 3, y + 3, text + 4, height - 4); }
        ctx.fillStyle = e.reason ? '#1d2329' : h.css('--text'); ctx.textAlign = 'left'; ctx.fillText(label, x0 + 5, y + height / 2 + 1);
      }
    }
  }

  function readout(t, h) {
    return S.list.filter(e => t >= e.began && t <= end(e)).map(e => `<tr><td><span class="sw" style="background:${e.reason ? h.color(e.group || e.reason) : 'var(--bad)'};height:8px;width:8px"></span> ${h.esc(e.tag)}</td><td colspan="3" style="white-space:normal;max-width:360px"><b>${h.esc(why(e))}</b> ${h.esc(T('event.readout', { start: h.fmtTime(e.began, true), dur: h.fmtDur(end(e) - e.began) }))}${e.comment ? '<br>' + h.esc(e.comment) : ''}</td></tr>`).join('');
  }

  window.TrendEvents = { load, rows, at, draw, readout };
})();
