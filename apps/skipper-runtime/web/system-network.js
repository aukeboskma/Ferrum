// Switches and UPSes on the page System: one tile per device, and its ports or battery
// after a click. The page calls SystemNetwork.show(overview) after every refresh.
//
//   <section id="sys-network" hidden></section>
//   <script src="/system-network.js"></script>   after i18n.js
(() => {
  'use strict';
  const root = document.getElementById('sys-network');
  if (!root) return;
  const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const t = (key, args) => T('system.net.' + key, args);
  const num = (v, unit, digits = 0) => v == null ? '–' : I18n.num(v, 0, digits) + unit;
  const style = document.createElement('style');
  style.textContent = `
    #sys-network .ports { display:flex; flex-wrap:wrap; gap:3px; margin-top:6px; }
    #sys-network .ports i { width:13px; height:13px; border-radius:2px; border:1px solid var(--line); }
    #sys-network .ports i.up { background:var(--good); border-color:var(--good); opacity:.75; }
    #sys-network .ports i.bad { background:var(--bad); border-color:var(--bad); }
    #sys-network .ports i.off { opacity:.4; }
    #sys-network .charge { height:8px; border-radius:4px; background:var(--line); margin-top:6px; overflow:hidden; }
    #sys-network .charge i { display:block; height:100%; background:var(--good); }
    #sys-network .charge.battery i { background:var(--warn); } #sys-network .charge.low i { background:var(--bad); }
  `;
  document.head.append(style);
  root.innerHTML = `<h2><span id="sn-title"></span></h2><div class="tiles" id="sn-tiles"></div><div id="sn-detail"></div>`;
  let devices = [], selected = null;

  /** Every device once: after a switch-over the old server's report is still there. */
  function collect(o) {
    const by = new Map();
    for (const c of o.components.filter(c => c.component === 'network')) for (const d of c.data.devices || []) {
      const old = by.get(d.device);
      if (!old || c.age_s < old.age_s) by.set(d.device, { ...d, node: c.node, age_s: c.age_s, stale: c.age_s > 3 * c.interval_s + 5 });
    }
    return [...by.values()].sort((a, b) => a.device.localeCompare(b.device, undefined, { numeric: true }));
  }
  function state(d) {
    if (d.stale || !d.at) return 'unknown';
    if (!d.problems.length) return 'ok';
    return d.problems.every(p => p.kind === 'port_down') ? 'degraded' : 'fault';
  }
  const why = p => I18n.has('system.net.why.' + p.cause) ? t('why.' + p.cause) : p.text || p.what;
  function problem(p) {
    if (p.kind === 'net_silent') return t('silent', { why: why(p) });
    if (p.kind === 'port_down') return t('port_down', { port: p.what + (p.text ? ` (${p.text})` : '') });
    return p.kind === 'ups_fault' ? why(p) : t(p.kind);
  }
  const charge = u => u.charge_pct == null ? '' : `<div class="charge ${u.battery === 'low' || u.battery === 'depleted' ? 'low' : u.source === 'battery' ? 'battery' : ''}"><i style="width:${Math.min(100, Math.max(0, u.charge_pct))}%"></i></div>`;
  const portClass = p => p.up ? 'up' : p.watched ? 'bad' : p.enabled ? '' : 'off';

  function tile(d) {
    const st = state(d), u = d.ups, up = d.ports.filter(p => p.up).length;
    // What was last known of a silent device says nothing about now.
    const now = d.reachable && !d.stale;
    return `<div class="tile ${st}${selected === d.device ? ' sel' : ''}" data-device="${esc(d.device)}" tabindex="0" role="button">
      <span class="st ${st === 'ok' ? 'ok' : st === 'degraded' ? 'warn' : st === 'fault' ? 'err' : 'muted'}">${esc(T('system.state.' + st))}</span>
      <b>${esc(d.device)}</b><span class="role">${esc(t('role_' + (d.role || 'other')))}</span>
      ${now && d.name && d.name !== d.device ? `<div class="line">${esc(d.name)}</div>` : ''}
      ${now && u ? `<div class="line">${esc(t('source_' + u.source))} · ${esc(t('tile_ups', { charge: num(u.charge_pct, ' %'), minutes: num(u.minutes_left, ' min'), load: num(u.load_pct, ' %') }))}</div>${charge(u)}` : ''}
      ${now && !u && d.ports.length ? `<div class="line">${esc(t('tile_ports', { up, count: d.ports.length }))}</div><div class="ports">${d.ports.slice(0, 104).map(p => `<i class="${portClass(p)}" title="${esc(p.name + (p.alias ? ' · ' + p.alias : ''))}"></i>`).join('')}</div>` : ''}
      ${d.stale ? `<div class="prob err">${esc(t('stale', { node: d.node }))}</div>` : d.problems.slice(0, 5).map(p => `<div class="prob ${st === 'degraded' ? 'warn' : 'err'}">${esc(problem(p))}</div>`).join('')}
      ${!d.stale && d.problems.length > 5 ? `<div class="prob">${esc(t('and_more', { count: d.problems.length - 5 }))}</div>` : ''}
    </div>`;
  }

  const cell = (v, cls) => `<td${cls ? ` class="${cls}"` : ''}>${esc(v === '' || v == null ? '–' : v)}</td>`;
  const table = (heads, rows) => `<div class="scroll"><table><thead><tr>${heads.map(h => `<th>${esc(h)}</th>`).join('')}</tr></thead><tbody>${rows.map(r => `<tr>${r.join('')}</tr>`).join('')}</tbody></table></div>`;
  function detail(d) {
    const u = d.ups, days = s => s == null ? '–' : s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : `${Math.floor(s / 86400)} d`;
    const facts = [['address', d.address], ['name', d.name], ['description', d.description], ['location', d.location], ['uptime', days(d.uptime_s)], ['read_by', d.node], ['read_at', d.at ? I18n.time(d.at) : null]];
    if (u) facts.push(['source', t('source_' + u.source)], ['battery', t('battery_' + u.battery)], ['charge', num(u.charge_pct, ' %')], ['minutes', num(u.minutes_left, ' min')], ['load', num(u.load_pct, ' %')], ['input', num(u.input_v, ' V')], ['temperature', num(u.temperature, ' °C')]);
    let h = `<h3>${esc(d.device)}</h3>${d.reachable ? '' : `<p class="pad muted">${esc(t('last_known'))}</p>`}
      ${table([], facts.map(([k, v]) => [`<th style="width:1%">${esc(t(k))}</th>`, cell(v)]))}`;
    if (d.unknown_ports.length) h += `<p class="pad warn">${esc(t('unknown_ports', { ports: d.unknown_ports.join(', ') }))}</p>`;
    if (d.no_ups_data) h += `<p class="pad warn">${esc(t('no_ups_data'))}</p>`;
    if (d.ports.length) h += table(['port', 'connected_to', 'state', 'speed', 'in', 'out', 'errors'].map(k => t(k)), d.ports.map(p => [
      cell(p.name), cell(p.alias), cell(t(p.up ? 'up' : p.enabled ? 'down' : 'disabled') + (p.watched ? ' · ' + t('watched') : ''), p.up ? 'ok' : p.watched ? 'err' : 'muted'),
      cell(p.up ? num(p.mbit, ' Mbit/s') : null), cell(num(p.in_mbit, ' Mbit/s', 2)), cell(num(p.out_mbit, ' Mbit/s', 2)), cell(num(p.errors_min, '', 1), p.errors_min > 0 ? 'warn' : '')]));
    return h;
  }

  function draw() {
    root.hidden = !devices.length;
    document.getElementById('sn-title').textContent = t('title');
    const tiles = document.getElementById('sn-tiles'), focus = document.activeElement?.closest?.('#sn-tiles [data-device]')?.dataset.device;
    tiles.innerHTML = devices.map(tile).join('');
    for (const el of tiles.children) {
      el.onclick = () => { selected = selected === el.dataset.device ? null : el.dataset.device; draw(); };
      el.onkeydown = e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); el.onclick(); } };
      if (el.dataset.device === focus) el.focus({ preventScroll: true });
    }
    const d = devices.find(d => d.device === selected), box = document.getElementById('sn-detail');
    box.innerHTML = d ? detail(d) : '';
  }
  window.SystemNetwork = { show(o) { devices = collect(o); draw(); } };
})();
