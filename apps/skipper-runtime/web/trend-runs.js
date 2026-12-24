// Trend tool: phase timeline. One row per phase of the units in the trend (WW100100 Prod,
// WW100100 CIP), with a bar from the moment the phase went Running until it was no longer
// Running or Held. Holds are a stripe on the bar, an aborted or stopped end is red, alarms
// of the phase are triangles on its row. Hovering a bar marks start and end in the plot;
// clicking it zooms to the phase. Data: /api/trend/phases (state words in the historian).
(function () {
  'use strict';
  const ALARM_KEY = (unit, phase) => [`${unit}_${phase}.`, `${unit}.${phase}_`];
  const S = { list: [] };
  const hm = t => new Date(t).toLocaleTimeString(document.documentElement.lang || undefined, { hour: '2-digit', minute: '2-digit' });

  // Units of the pens: the object of each tag and, for a phase object, its unit.
  function unitsOf(tags) {
    const out = new Set();
    for (const t of tags) { const o = t.split('.')[0]; out.add(o); out.add(o.split('_')[0]); }
    return [...out].sort();
  }

  async function load(tags, from, to) {
    const units = unitsOf(tags);
    if (!units.length) { S.list = []; return; }
    try {
      const r = await fetch(`/api/trend/phases?units=${encodeURIComponent(units.join(','))}&from=${new Date(from).toISOString()}&to=${new Date(to).toISOString()}`);
      S.list = r.ok ? await r.json() : [];
    } catch { S.list = []; }
  }

  // Rows for the phases with a run in the window.
  function rows(from, to) {
    return S.list.filter(p => p.runs.some(r => r.start < to && (r.end ?? Infinity) > from)).map(p => ({ type: 'run', unit: p.unit, phase: p.phase, p }));
  }

  function runAt(row, t) { return row.p.runs.find(r => t >= r.start && t <= (r.end ?? Date.now())) || null; }

  function alarmsOf(row, alarms) {
    const keys = ALARM_KEY(row.unit, row.phase);
    return alarms.filter(a => keys.some(k => a.tag.startsWith(k)));
  }

  // h: { ctx, css, L, hover, hoverRow, color(name), fmtTime, fmtDur, alarmColor(prio), alarms }
  function draw(row, y, height, h) {
    const { ctx, L } = h;
    ctx.fillStyle = h.css('--muted'); ctx.textAlign = 'right'; ctx.font = '11px system-ui, sans-serif';
    ctx.fillText(`${row.unit} ${row.phase}`, L.left - 6, y + height / 2 + 1);
    const color = h.color(row.phase);
    for (const r of row.p.runs) {
      const end = r.end ?? Date.now();
      const x0 = Math.max(L.left, L.X(r.start)), x1 = Math.min(L.right, L.X(end)); if (x1 <= x0) continue;
      const hov = h.hover !== null && h.hover >= r.start && h.hover <= end && h.hoverRow === `run:${row.unit}:${row.phase}`;
      ctx.fillStyle = color; ctx.globalAlpha = hov ? 1 : .8; ctx.fillRect(x0, y + 1, Math.max(2, x1 - x0), height); ctx.globalAlpha = 1;
      for (const hd of r.holds) {
        const a = Math.max(x0, L.X(hd.start)), z = Math.min(x1, L.X(hd.end ?? end));
        ctx.fillStyle = h.css('--hold'); ctx.fillRect(a, y + height - 3, Math.max(2, z - a), 4);
      }
      // start and end marks: a start that lies before the window has no mark
      ctx.fillStyle = h.css('--text');
      if (r.start >= L.from) ctx.fillRect(Math.round(L.X(r.start)), y, 2, height + 2);
      if (r.end !== null && r.end <= L.to) { ctx.fillStyle = r.result === 'aborted' || r.result === 'stopped' ? h.css('--bad') : h.css('--text'); ctx.fillRect(Math.round(L.X(r.end)) - 2, y, 2, height + 2); }
      const label = `${hm(r.start)}${r.end !== null ? '–' + hm(r.end) : ''} · ${h.fmtDur(end - r.start)}`;
      ctx.font = '11px system-ui, sans-serif';
      if (x1 - x0 > ctx.measureText(label).width + 10) { ctx.fillStyle = '#1d2329'; ctx.textAlign = 'left'; ctx.fillText(label, x0 + 5, y + height / 2 + 1); }
      if (hov) {
        ctx.strokeStyle = h.css('--text'); ctx.strokeRect(x0 + .5, y + 1.5, x1 - x0 - 1, height - 1);
        ctx.fillStyle = color; ctx.globalAlpha = .08; ctx.fillRect(x0, L.mainTop, x1 - x0, L.mainH); ctx.globalAlpha = 1;
        ctx.strokeStyle = h.css('--text'); ctx.setLineDash([4, 3]);
        for (const t of [r.start, r.end]) if (t !== null && t >= L.from && t <= L.to) { const x = Math.round(L.X(t)) + .5; ctx.beginPath(); ctx.moveTo(x, L.mainTop); ctx.lineTo(x, L.mainTop + L.mainH); ctx.stroke(); }
        ctx.setLineDash([]);
      }
    }
    for (const a of alarmsOf(row, h.alarms)) {
      if (a.start < L.from || a.start > L.to) continue;
      const x = L.X(a.start); ctx.fillStyle = h.alarmColor(a.priority);
      ctx.beginPath(); ctx.moveTo(x, y + 1); ctx.lineTo(x + 5, y + 9); ctx.lineTo(x - 5, y + 9); ctx.closePath(); ctx.fill();
      ctx.strokeStyle = '#fff'; ctx.lineWidth = 1; ctx.stroke();
    }
  }

  // Readout lines at time t: the active phases with start and duration.
  function readout(t, h) {
    let out = '';
    for (const p of S.list) {
      const r = p.runs.find(r => t >= r.start && t <= (r.end ?? Date.now())); if (!r) continue;
      const held = r.holds.some(x => t >= x.start && t <= (x.end ?? Date.now()));
      out += `<tr><td><span class="sw" style="background:${h.color(p.phase)};height:8px;width:8px"></span> ${h.esc(p.unit + ' ' + p.phase)}</td><td colspan="3">${h.esc(T(held ? 'trend.run.held' : 'trend.run.active', { start: h.fmtTime(r.start, true), dur: h.fmtDur(t - r.start) }))}${r.end !== null ? ' · ' + h.esc(T('trend.run.until', { end: h.fmtTime(r.end), result: T('trend.run.result.' + (r.result || 'idle')) })) : ''}</td></tr>`;
    }
    return out;
  }

  window.TrendRuns = { load, rows, runAt, draw, readout, get list() { return S.list; } };
})();
