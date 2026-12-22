// Alarm banner at the top of every operator screen: the most urgent alarm, the counts per
// priority, stepping through the list, acknowledging, and the whole list as a drop-down.
// Load after /alarms.js, at the end of the page:
//   <script src="/alarm-line.js"></script>
// A screen may set window.onAlarmObject = (object, row) => ... to open a faceplate.
(() => {
  'use strict';
  const A = window.FerrumAlarms;
  // Not inside another screen (tab of the development environment).
  if (!A || window.top !== window || new URLSearchParams(location.search).has('embed')) return;
  const mk = A.mk;
  document.head.append(mk('style', {}, `
  .al { position:relative; z-index:15; flex:none; display:flex; align-items:center; gap:8px; padding:4px 10px; font-size:13px; background:var(--panel, #fff); color:var(--text, #1d2329); border-bottom:1px solid var(--line, #dde1e6); }
  .al-counts { display:flex; gap:4px; flex:none; }
  .al-counts a { text-decoration:none; }
  .al-counts .zero { opacity:.3; }
  .al-cur { flex:1; min-width:0; display:flex; align-items:center; gap:12px; height:28px; padding:0 10px; border-radius:5px; border-left:8px solid var(--pc, transparent); background:color-mix(in srgb, var(--pc, #8a949e) 16%, var(--panel, #fff)); }
  .al-cur > * { white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
  .al-cur.unacked { background:color-mix(in srgb, var(--pc) 42%, var(--panel, #fff)); font-weight:600; }
  .al-cur.unacked::before { content:''; flex:none; width:10px; height:10px; border-radius:50%; background:var(--pc); outline:1px solid var(--text, #1d2329); animation:al-blink 1s steps(1) infinite; }
  .al-cur.none { color:var(--muted, #66707a); }
  .al-cur.lost { --pc:#c040c0; font-weight:600; }
  .al-cur .msg { flex:1; }
  .al-cur .sec { font-weight:400; opacity:.85; }
  .al-cur a { color:inherit; }
  @keyframes al-blink { 50% { opacity:.15; } }
  .al-step { display:flex; align-items:center; gap:2px; flex:none; font-variant-numeric:tabular-nums; }
  .al-step .fa-btn { padding:3px 7px; }
  .al > .fa-btn { padding:4px 10px; flex:none; }
  .al-panel { position:absolute; left:10px; right:10px; top:100%; height:min(50vh, 420px); display:flex; flex-direction:column; background:var(--panel, #fff); border:1px solid var(--line, #dde1e6); border-radius:0 0 8px 8px; box-shadow:0 10px 24px rgba(0,0,0,.25); }
  .al-panel .al-list { flex:1; min-height:0; }
  .al-panel .al-foot { display:flex; gap:16px; padding:8px 12px; border-top:1px solid var(--line, #dde1e6); }
  .al-panel a { color:var(--accent, #2457c5); }
  @media (max-width: 800px) { .al { flex-wrap:wrap; } .al-cur { order:-1; flex-basis:100%; } .al-cur .sec { display:none; } }
  `));

  const counts = mk('span', { class: 'al-counts' }), cur = mk('div', { class: 'al-cur', role: 'status', 'aria-live': 'polite' });
  const pos = mk('span'), step = mk('span', { class: 'al-step' });
  const bar = mk('div', { class: 'al', id: 'alarm-line' }, counts, cur);
  let index = 0, pinned = null, pinTimer = 0, panel = null, table = null, ackBtn, listBtn, shown = '';
  const id = a => a.tag + '\n' + a.alarm;

  function move(d) {
    const l = A.active(); if (!l.length) return;
    index = (index + d + l.length) % l.length; pinned = id(l[index]);
    // Back to the most urgent alarm when nobody steps any more.
    clearTimeout(pinTimer); pinTimer = setTimeout(() => { pinned = null; draw(); }, 30000);
    draw();
  }

  function draw() {
    const l = A.active();
    index = pinned ? l.findIndex(a => id(a) === pinned) : 0;
    if (index < 0) { index = 0; pinned = null; }
    const a = l[index];
    pos.textContent = l.length ? `${index + 1}/${l.length}` : '0';
    step.hidden = l.length < 2;
    ackBtn.hidden = !A.can.ack || !a || !A.unacked(a) || !A.connected;
    // Redraw the text only when it differs, so a click or a selection survives.
    const now = JSON.stringify([A.connected, A.ready, a]);
    if (now !== shown) {
      shown = now;
      cur.className = 'al-cur' + (!A.connected ? (A.ready ? ' lost' : ' none') : !a ? ' none' : A.unacked(a) ? ' unacked' : '');
      if (a && A.connected) cur.style.setProperty('--pc', A.PRIO[Math.min(4, a.priority)]); else cur.style.removeProperty('--pc');
      if (!A.connected) cur.replaceChildren(T(A.ready ? 'alarm.no_connection' : 'common.loading'));
      else if (!a) cur.replaceChildren(T('alarm.none'));
      else cur.replaceChildren(
        mk('span', { title: I18n.dateTime(a.raised_at) }, A.when(a.raised_at)),
        window.onAlarmObject ? mk('a', { href: '#', onclick: ev => { ev.preventDefault(); window.onAlarmObject(a.object, a); } }, a.object) : mk('span', {}, a.object),
        mk('span', { class: 'msg', title: a.tag }, I18n.text(a, 'message') || a.alarm),
        mk('span', { class: 'sec' }, A.phase(a)), mk('span', { class: 'sec' }, a.area || ''));
    }
    const n = [0, 0, 0, 0], u = [0, 0, 0, 0];
    for (const x of l) { const p = Math.min(4, Math.max(1, x.priority)) - 1; n[p]++; if (A.unacked(x)) u[p]++; }
    const sig = n.join() + '/' + u.join();
    if (counts.dataset.sig !== sig) {
      counts.dataset.sig = sig;
      counts.replaceChildren(...n.map((c, i) => mk('a', { class: `fa-prio fa-p${i + 1}${c ? '' : ' zero'}`, href: '/alarms?prio=' + (i + 1), title: T('alarm.prio_count', { prio: String(i + 1), count: c, unacked: u[i] }) }, String(c))));
    }
  }

  function toggle(open) {
    if (!open) { table?.destroy(); panel?.remove(); panel = table = null; listBtn.setAttribute('aria-expanded', 'false'); return; }
    if (panel) return;
    const box = mk('div', { class: 'al-list' });
    const shelf = mk('a', { href: '/alarms?view=shelved' });
    panel = mk('div', { class: 'al-panel' }, box, mk('div', { class: 'al-foot' }, mk('a', { href: '/alarms' }, T('alarm.open_page')), shelf));
    bar.append(panel);
    table = A.list(box, { onObject: window.onAlarmObject && ((o, a) => { toggle(false); window.onAlarmObject(o, a); }), onUpdate: () => { const n = A.shelved().length; shelf.hidden = !n; shelf.textContent = T('alarm.shelved_count', { count: n }); } });
    listBtn.setAttribute('aria-expanded', 'true');
  }

  function start() {
    step.append(mk('button', { class: 'fa-btn', title: T('alarm.previous'), onclick: () => move(-1) }, '▲'), pos, mk('button', { class: 'fa-btn', title: T('alarm.next'), onclick: () => move(1) }, '▼'));
    ackBtn = mk('button', { class: 'fa-btn', onclick: () => { const a = A.active()[index]; if (a) A.ack([a]); } }, T('alarm.ack'));
    listBtn = mk('button', { class: 'fa-btn', 'aria-expanded': 'false', onclick: () => toggle(!panel) }, T('alarm.list') + ' ▾');
    bar.append(ackBtn, step, listBtn);
    document.addEventListener('keydown', ev => { if (ev.key === 'Escape' && panel && !document.querySelector('dialog[open]')) toggle(false); });
    document.addEventListener('pointerdown', ev => { if (panel && !bar.contains(ev.target) && !ev.target.closest('dialog')) toggle(false); });
    (document.getElementById('navbar') || document.querySelector('header')).after(bar);
    A.onChange(draw); draw();
  }
  // The texts load asynchronously.
  const t = setInterval(() => { if (I18n.has('alarm.list')) { clearInterval(t); start(); } }, 50);
})();
