// Workbench of the display editor, laid out like a classic SCADA graphics editor:
// a menu bar and toolbars on top, Tools and the element list on the left, the
// property grid with Toolbox, Objects and Layers tabs on the right, and a status
// bar at the bottom. Loaded after the editor script in hmi-edit.html; it uses the
// editor's globals (doc, sel, kind, draw, renderProps, ...) and only moves existing
// panels, so the editor keeps working without it.
'use strict';
(() => {
  const NS = 'http://www.w3.org/2000/svg';
  const mk = (name, attrs, ...kids) => h(name, attrs, ...kids);

  // ------------------------------------------------------------------ style
  document.head.append(mk('style', {}, `
  .mbar { display:flex; gap:0; padding:0 8px; background:var(--panel); border-bottom:1px solid var(--line); position:relative; z-index:20; user-select:none; }
  .mbar > .mi { padding:4px 10px; cursor:default; border-radius:4px; }
  .mbar > .mi:hover, .mbar > .mi.open { background:color-mix(in srgb, var(--accent) 12%, transparent); }
  .mdrop { position:absolute; top:100%; min-width:230px; background:var(--panel); border:1px solid var(--line); border-radius:6px; box-shadow:0 6px 18px rgb(var(--shade, 0 0 0) / .18); padding:4px 0; z-index:40; }
  .mdrop .it { display:flex; gap:12px; padding:4px 14px 4px 28px; cursor:default; white-space:nowrap; position:relative; }
  .mdrop .it:hover { background:var(--accent-fill, var(--accent)); color:#fff; }
  .mdrop .it.off { opacity:.45; pointer-events:none; }
  .mdrop .it .k { margin-left:auto; color:var(--muted); font-size:12px; padding-left:16px; }
  .mdrop .it:hover .k { color:#fff; }
  .mdrop .it .mic { position:absolute; left:6px; top:50%; transform:translateY(-50%); width:16px; height:16px; }
  .mdrop .it:hover .mic { background:#fff; border-radius:3px; }
  .mdrop .it.chk::before { content:'✓'; position:absolute; left:10px; }
  .mdrop hr { border:0; border-top:1px solid var(--line); margin:4px 0; }
  .tbar { display:flex; gap:2px; align-items:center; padding:3px 8px; background:var(--panel); border-bottom:1px solid var(--line); flex-wrap:wrap; }
  .tbar .sep { width:1px; height:20px; background:var(--line); margin:0 5px; }
  .tbar button.ib, .bar button.ib, #tools button.ib { width:30px; height:28px; padding:0; display:inline-flex; align-items:center; justify-content:center; border-color:transparent; background:none; }
  .tbar button.ib:hover, .bar button.ib:hover, #tools button.ib:hover { border-color:var(--line); background:var(--bg); }
  .tbar button.ib.on, #tools button.ib.on { background:color-mix(in srgb, var(--accent) 20%, transparent); border-color:var(--accent); color:inherit; }
  .tbar button.ib svg, .bar button.ib svg, #tools button.ib svg { width:20px; height:20px; }
  #tools button.ib { width:34px; height:32px; }
  #tools button.ib svg { width:22px; height:22px; }
  button.ib:disabled svg { filter:grayscale(1); opacity:.45; }
  .tbar label svg { width:18px; height:18px; flex:none; }
  .tbar label { display:inline-flex; gap:3px; align-items:center; color:var(--muted); font-size:12px; margin:0 2px; }
  .tbar select, .tbar input { height:24px; padding:1px 4px; }
  .tbar .zoom { width:62px; }
  #tools.ws-tools { display:flex; flex-wrap:wrap; gap:1px; padding:4px 6px 6px; }
  .left.ws { width:260px; }
  .left.ws .ws-h, .right.ws .ws-h { font-weight:600; font-size:12px; padding:5px 8px; background:var(--bg); border-bottom:1px solid var(--line); border-top:1px solid var(--line); }
  .left.ws .ws-h:first-child, .right.ws .ws-h:first-child { border-top:0; }
  .left.ws #p-tree { display:flex; flex-direction:column; flex:1; min-height:0; overflow:auto; }
  .left.ws #p-tree h3 { margin:6px 8px; }
  .right.ws { width:330px; display:flex; flex-direction:column; overflow:hidden; }
  .right.ws .ws-lang { display:flex; gap:4px; padding:5px 8px; }
  .right.ws .ws-lang select { flex:1; }
  .right.ws .tabs button { flex:1; }
  .right.ws .ws-pane { flex:1; overflow:auto; min-height:0; }
  .right.ws .ws-pane > .pane { overflow:visible; }
  .props.grid-on { padding:0 0 16px; }
  .props.grid-on > h4 { margin:0; padding:3px 8px 3px 22px; background:var(--bg); border-top:1px solid var(--line); border-bottom:1px solid var(--line); color:var(--text); text-transform:none; letter-spacing:0; font-size:12px; cursor:pointer; position:relative; }
  .props.grid-on > h4::before { content:'▾'; position:absolute; left:8px; color:var(--muted); }
  .props.grid-on > h4.shut::before { content:'▸'; }
  .props.grid-on > .row { grid-template-columns:42% 1fr; gap:0; margin:0; border-bottom:1px solid var(--line); }
  .props.grid-on > .row > label { padding:2px 8px 2px 22px; border-right:1px solid var(--line); align-self:stretch; display:flex; align-items:center; color:var(--text); }
  .props.grid-on > .row > :not(label) { margin:1px 2px; }
  .props.grid-on > .row input:not([type=checkbox]):not([type=color]), .props.grid-on > .row select { border-color:transparent; background:none; }
  .props.grid-on > .row input:focus, .props.grid-on > .row select:focus { border-color:var(--accent); background:var(--panel); }
  .props.grid-on > .help { margin:2px 8px 4px 22px; }
  .props.grid-on > :not(h4):not(.row):not(.help) { margin-left:8px; margin-right:8px; }
  .props.grid-on > .ws-hide { display:none !important; }
  .sbar { display:flex; background:var(--panel); border-top:1px solid var(--line); font-size:12px; color:var(--muted); }
  .sbar > span { padding:2px 10px; border-right:1px solid var(--line); white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
  .sbar > .grow { flex:1; }
  #ws-status .status.ws { position:static; background:none; color:inherit; padding:0; border-radius:0; font-size:12px; }
  dialog.ws-keys td:first-child { font-family:var(--mono); white-space:nowrap; }
  `));

  // ------------------------------------------------------------------ icons
  // Coloured icons (viewBox 0 0 20 20). Colour shows the role at a glance: blue = the
  // element or selection, red = the guide line or a destructive action, green = rotate,
  // zoom in and draw, amber = clipboard, grey = what stays put.
  const K = { b: '#2f6fd0', bl: '#cfe0fb', r: '#d4342c', g: '#239654', gl: '#c9ecd6', a: '#d99a1e', al: '#fbe7b8', k: '#3a4048', gr: '#9aa3ad', grl: '#e3e7eb', p: '#8a4fc4', pl: '#e6d6f6' };
  const box = (x, y, w, h, f, st) => `<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="1" fill="${f}" stroke="${st}" stroke-width="1.2"/>`;
  const ln = (d, c, w) => `<path d="${d}" fill="none" stroke="${c}" stroke-width="${w || 1.5}" stroke-linecap="round" stroke-linejoin="round"/>`;
  const sh = (d, f, st, w) => `<path d="${d}" fill="${f}" stroke="${st || 'none'}" stroke-width="${w || 1.2}" stroke-linejoin="round"/>`;
  const sel2 = (a1, a2) => box(...a1, K.bl, K.b) + box(...a2, K.bl, K.b);
  const P = {
    select: sh('M5 2l10 8-4.6.6 2.8 5.6-2.2 1.1-2.8-5.6L5 15z', '#fff', K.k, 1.3),
    line: ln('M3 17L17 3', K.k, 1.8) + `<circle cx="3" cy="17" r="1.8" fill="${K.b}"/><circle cx="17" cy="3" r="1.8" fill="${K.b}"/>`,
    pipe: ln('M2 15h8V5h8', '#7a1d18', 5) + ln('M2 15h8V5h8', K.r, 3),
    polygon: sh('M3 16L5 4l10 2 2 10z', K.pl, K.p, 1.4),
    rect: box(3, 5, 14, 10, K.bl, K.b),
    ellipse: `<ellipse cx="10" cy="10" rx="7.5" ry="5.5" fill="${K.bl}" stroke="${K.b}" stroke-width="1.2"/>`,
    text: `<text x="10" y="16" text-anchor="middle" font-family="Georgia, serif" font-weight="700" font-size="16" fill="${K.k}">T</text>`,
    value: box(1.5, 5.5, 17, 9, '#fff', K.k) + `<text x="16.5" y="12.8" text-anchor="end" font-family="system-ui" font-weight="700" font-size="7.5" fill="${K.b}">12,3</text>`,
    bar: box(7, 2, 6, 16, '#fff', K.k) + `<rect x="7.6" y="9" width="4.8" height="8.4" fill="${K.g}"/>`,
    trend: ln('M2.5 2.5v15h15', K.k, 1.3) + ln('M4 13l3.5-5 3 3 4.5-6', K.g, 1.8) + ln('M4 9.5h13', K.r, 1),
    alarm_line: box(1, 6, 18, 8, '#fff', K.k) + `<rect x="2.5" y="7.5" width="4" height="5" rx=".8" fill="${K.r}"/>` + ln('M8.5 10h8', K.k, 1.3),
    alarm_list: box(2, 2, 16, 16, '#fff', K.k) + `<rect x="3.5" y="4" width="2.5" height="2.5" fill="${K.r}"/><rect x="3.5" y="8.7" width="2.5" height="2.5" fill="${K.a}"/><rect x="3.5" y="13.4" width="2.5" height="2.5" fill="#e6c700"/>` + ln('M8 5.2h8M8 10h8M8 14.6h8', K.gr, 1.2),
    system_nodes: box(2, 2, 7, 7, K.grl, K.k) + box(11, 2, 7, 7, K.grl, K.k) + box(2, 11, 7, 7, K.grl, K.k) + box(11, 11, 7, 7, K.grl, K.k) + `<rect x="2.6" y="2.6" width="1.6" height="5.8" fill="${K.g}"/><rect x="11.6" y="2.6" width="1.6" height="5.8" fill="${K.g}"/><rect x="2.6" y="11.6" width="1.6" height="5.8" fill="${K.g}"/><rect x="11.6" y="11.6" width="1.6" height="5.8" fill="${K.a}"/>`,
    system_engines: box(2, 3, 16, 6, '#fff', K.k) + box(2, 11, 16, 6, '#fff', K.k) + `<circle cx="5" cy="6" r="1.4" fill="${K.g}"/><circle cx="5" cy="14" r="1.4" fill="${K.gr}"/>` + ln('M8.5 6h7M8.5 14h7', K.gr, 1.3),
    time_range: box(1.5, 4, 17, 12, '#fff', K.k) + box(1.5, 4, 17, 3.5, K.b, K.k) + `<circle cx="10" cy="12" r="3.2" fill="none" stroke="${K.k}" stroke-width="1.2"/><path d="M10 10.2V12l1.3.9" fill="none" stroke="${K.r}" stroke-width="1.2" stroke-linecap="round"/>`,
    alarm_history: box(2, 2, 16, 16, '#fff', K.k) + `<rect x="3.5" y="4" width="2.5" height="2.5" fill="${K.r}"/><rect x="3.5" y="8.7" width="2.5" height="2.5" fill="${K.a}"/><path d="M7.5 5.2h5M7.5 9.9h4" stroke="${K.k}" stroke-width="1.1"/><circle cx="14" cy="14" r="3.4" fill="#fff" stroke="${K.b}" stroke-width="1.2"/><path d="M14 12.3V14h1.4" fill="none" stroke="${K.b}" stroke-width="1.1"/>`,
    web: `<circle cx="10" cy="10" r="7.5" fill="#eaf2fd" stroke="${K.b}" stroke-width="1.4"/><ellipse cx="10" cy="10" rx="3.2" ry="7.5" fill="none" stroke="${K.b}" stroke-width="1.1"/><path d="M2.5 10h15M4 6h12M4 14h12" stroke="${K.b}" stroke-width="1"/>`,
    alarm_areas: box(2, 2, 7, 5, K.grl, K.k) + box(10, 8, 8, 4, '#fff', K.k) + box(10, 14, 8, 4, '#fff', K.k) + ln('M5.5 7v9h4.5M5.5 10h4.5', K.gr, 1.2) + `<circle cx="16" cy="10" r="1.3" fill="${K.r}"/>`,
    button: `<rect x="2" y="5" width="16" height="10" rx="2.5" fill="${K.grl}" stroke="${K.k}" stroke-width="1.2"/>` + ln('M3.5 13.5h13', '#fff', 1.2) + ln('M6 10h8', K.k, 1.6),
    menu: box(1.5, 3.5, 17, 13, '#fff', K.k) + `<rect x="2.1" y="4.1" width="15.8" height="4" fill="${K.k}"/><rect x="3.2" y="5" width="4" height="3.1" fill="#fff"/><rect x="3.2" y="9.6" width="4" height="2.4" fill="${K.b}"/><rect x="8.2" y="9.6" width="4" height="2.4" fill="${K.gr}"/>`,
    card: box(3, 2, 14, 16, '#fff', K.k) + `<rect x="3.6" y="2.6" width="12.8" height="3.6" fill="${K.b}"/>` + ln('M5.5 9.5h9M5.5 12.5h9M5.5 15.5h6', K.gr, 1.3),
    image: box(2, 3, 16, 14, '#e8f3ff', K.k) + sh('M2.6 16.4l5-6 3.5 4 2-2 4.3 4z', K.g) + `<circle cx="13.5" cy="7" r="1.8" fill="#f2c21b"/>`,
    // Align: blue boxes against a red guide line.
    al_left: sel2([4, 4, 12, 4], [4, 11, 7, 4]) + ln('M2.5 1.5v17', K.r, 1.6),
    al_hcenter: sel2([3, 4, 14, 4], [6, 11, 8, 4]) + ln('M10 1.5v17', K.r, 1.6),
    al_right: sel2([4, 4, 12, 4], [9, 11, 7, 4]) + ln('M17.5 1.5v17', K.r, 1.6),
    al_top: sel2([4, 4, 4, 12], [11, 4, 4, 7]) + ln('M1.5 2.5h17', K.r, 1.6),
    al_vcenter: sel2([4, 3, 4, 14], [11, 6, 4, 8]) + ln('M1.5 10h17', K.r, 1.6),
    al_bottom: sel2([4, 4, 4, 12], [11, 9, 4, 7]) + ln('M1.5 17.5h17', K.r, 1.6),
    dist_h: box(1.5, 5, 3, 10, K.grl, K.gr) + box(8.5, 5, 3, 10, K.bl, K.b) + box(15.5, 5, 3, 10, K.grl, K.gr) + ln('M5.5 17.5h2M12.5 17.5h2', K.r, 1.4),
    dist_v: box(5, 1.5, 10, 3, K.grl, K.gr) + box(5, 8.5, 10, 3, K.bl, K.b) + box(5, 15.5, 10, 3, K.grl, K.gr) + ln('M17.5 5.5v2M17.5 12.5v2', K.r, 1.4),
    same_w: box(3, 3, 14, 5, K.bl, K.b) + box(3, 12, 14, 5, K.bl, K.b) + ln('M1.5 10h17M1.5 10l2-1.5M1.5 10l2 1.5M18.5 10l-2-1.5M18.5 10l-2 1.5', K.r, 1.2),
    same_h: box(3, 3, 5, 14, K.bl, K.b) + box(12, 3, 5, 14, K.bl, K.b) + ln('M10 1.5v17M10 1.5l-1.5 2M10 1.5l1.5 2M10 18.5l-1.5-2M10 18.5l1.5-2', K.r, 1.2),
    // Order: the selection in blue, the others grey.
    front: box(2, 2, 10, 10, K.grl, K.gr) + box(8, 8, 10, 10, K.b, K.b),
    back: box(8, 8, 10, 10, K.grl, K.gr) + box(2, 2, 10, 10, K.b, K.b) + box(8, 8, 10, 10, 'none', K.gr).replace('fill="none"', 'fill="none" stroke-dasharray="2 1.5"'),
    forward: box(2, 9, 9, 9, K.grl, K.gr) + sh('M13 2l5 5h-3v6h-4V7H8z', K.b),
    backward: box(9, 2, 9, 9, K.grl, K.gr) + sh('M7 18l5-5H9V7H5v6H2z', K.b),
    group: `<rect x="1.5" y="1.5" width="17" height="17" rx="2" fill="none" stroke="${K.b}" stroke-width="1.2" stroke-dasharray="2.5 1.5"/>` + box(4, 4, 6, 6, K.bl, K.b) + `<circle cx="13" cy="13" r="3.2" fill="${K.bl}" stroke="${K.b}" stroke-width="1.2"/>`,
    ungroup: box(2, 2, 7, 7, K.bl, K.b) + `<circle cx="14" cy="14" r="3.5" fill="${K.bl}" stroke="${K.b}" stroke-width="1.2"/>` + ln('M11.5 3.5l5 5M16.5 3.5l-5 5', K.r, 1.5),
    rot_cw: box(6, 6, 8, 8, K.bl, K.b) + ln('M16 10a6 6 0 1 1-2.3-4.7', K.g, 1.8) + sh('M17.5 2.5v5h-5z', K.g),
    rot_ccw: box(6, 6, 8, 8, K.bl, K.b) + ln('M4 10a6 6 0 1 0 2.3-4.7', K.g, 1.8) + sh('M2.5 2.5v5h5z', K.g),
    flip_h: sh('M8.5 4L2 15h6.5z', K.b, K.b) + sh('M11.5 4L18 15h-6.5z', '#fff', K.b) + ln('M10 1.5v17', K.r, 1.3).replace('stroke-linecap="round"', 'stroke-dasharray="2 1.5"'),
    flip_v: sh('M4 8.5L15 2v6.5z', K.b, K.b) + sh('M4 11.5L15 18v-6.5z', '#fff', K.b) + ln('M1.5 10h17', K.r, 1.3).replace('stroke-linecap="round"', 'stroke-dasharray="2 1.5"'),
    zoom_in: `<circle cx="8.5" cy="8.5" r="6" fill="#fff" stroke="${K.k}" stroke-width="1.5"/>` + ln('M13 13l5 5', K.k, 2.6) + ln('M5.5 8.5h6M8.5 5.5v6', K.g, 2),
    zoom_out: `<circle cx="8.5" cy="8.5" r="6" fill="#fff" stroke="${K.k}" stroke-width="1.5"/>` + ln('M13 13l5 5', K.k, 2.6) + ln('M5.5 8.5h6', K.r, 2),
    fit: box(5.5, 5.5, 9, 9, K.bl, K.b) + ln('M2 6.5V2h4.5M13.5 2H18v4.5M18 13.5V18h-4.5M6.5 18H2v-4.5', K.k, 1.6),
    grid: box(2, 2, 16, 16, '#fff', K.k) + ln('M7.3 2v16M12.7 2v16M2 7.3h16M2 12.7h16', K.gr, 1),
    snap: sh('M4 2h4v7a2 2 0 0 0 4 0V2h4v7a6 6 0 0 1-12 0z', K.r, '#8f1d17', 1) + `<rect x="4" y="2" width="4" height="3" fill="${K.gr}"/><rect x="12" y="2" width="4" height="3" fill="${K.gr}"/>`,
    bold: `<text x="10" y="15.5" text-anchor="middle" font-family="system-ui" font-weight="900" font-size="15" fill="${K.k}">B</text>`,
    cut: ln('M6.5 12.5L15 2M13.5 12.5L5 2', K.gr, 1.6) + `<circle cx="5.5" cy="15" r="2.6" fill="none" stroke="${K.r}" stroke-width="1.8"/><circle cx="14.5" cy="15" r="2.6" fill="none" stroke="${K.r}" stroke-width="1.8"/>`,
    copy: box(2.5, 2, 9, 11, '#fff', K.b) + box(7.5, 6.5, 9, 11, K.bl, K.b),
    paste: `<rect x="3.5" y="3" width="13" height="15" rx="1.5" fill="${K.a}" stroke="#8a5a0c" stroke-width="1.1"/>` + box(6, 6, 8, 10, '#fff', '#8a5a0c') + `<rect x="7" y="1.5" width="6" height="3" rx="1" fill="${K.gr}" stroke="${K.k}" stroke-width="1"/>`,
    del: sh('M5 6h10l-1 12H6z', '#fde3e1', K.r, 1.3) + ln('M3 5h14M8 5V2.5h4V5M8.5 8.5v7M11.5 8.5v7', K.r, 1.4),
    fontsize: `<text x="1" y="16" font-family="system-ui" font-weight="700" font-size="15" fill="${K.k}">A</text><text x="12" y="16" font-family="system-ui" font-weight="700" font-size="9" fill="${K.k}">A</text>`,
    tcolor: `<text x="10" y="13.5" text-anchor="middle" font-family="system-ui" font-weight="700" font-size="13" fill="${K.k}">A</text><rect x="3" y="15.5" width="14" height="3" fill="${K.r}"/>`,
    fillc: sh('M4 9l6-6 6 6-6 6z', K.bl, K.b, 1.3) + sh('M16.5 12.5c1 1.6 1.5 2.5 1.5 3.2a1.5 1.5 0 0 1-3 0c0-.7.5-1.6 1.5-3.2z', K.b),
    strokec: ln('M3 15L13 5l2 2L5 17H3z', K.k, 1.3) + ln('M2 18.5h16', K.r, 2),
    undo: ln('M7 4L3 8l4 4', K.b, 2) + ln('M3 8h9a5 5 0 0 1 0 10H8', K.b, 2),
    redo: ln('M13 4l4 4-4 4', K.b, 2) + ln('M17 8H8a5 5 0 0 0 0 10h4', K.b, 2),
  };
  function icon(n) {
    const s = document.createElementNS(NS, 'svg'); s.setAttribute('viewBox', '0 0 20 20');
    s.innerHTML = P[n] || box(3, 3, 14, 14, K.grl, K.gr);
    return s;
  }
  const ib = (name, titleKey, fn, extra) => { const b = mk('button', Object.assign({ class: 'ib', type: 'button', 'data-i18n-title': titleKey, title: T(titleKey), onclick: fn }, extra || {}), icon(name)); return b; };

  // ------------------------------------------------------------------ editor state
  let showGrid = localStorage.getItem('skipper.hmi.grid') !== '0';
  let editLang = '';
  const selList = () => (doc && kind !== 'faceplate' ? items().filter(e => sel.has(e.id)) : []);
  const commit = (fn, full) => { if (!doc || kind === 'faceplate') return; checkpoint(); fn(); if (full) { draw(); renderLayers(); } else draw(); renderProps(); updateState(); };
  const moveBy = (e, dx, dy) => { if (e.type === 'line') e.points = e.points.map(p => [p[0] + dx, p[1] + dy]); else { e.x = (e.x || 0) + dx; e.y = (e.y || 0) + dy; } };

  // ------------------------------------------------------------------ arrange
  function align(how) {
    const bbs = selList().map(e => [e, H.bbox(e)]); if (bbs.length < 2) return;
    const minX = Math.min(...bbs.map(([, b]) => b.x)), maxX = Math.max(...bbs.map(([, b]) => b.x + b.w));
    const minY = Math.min(...bbs.map(([, b]) => b.y)), maxY = Math.max(...bbs.map(([, b]) => b.y + b.h));
    commit(() => bbs.forEach(([e, b]) => {
      const to = { left: [minX, b.y], hcenter: [(minX + maxX) / 2 - b.w / 2, b.y], right: [maxX - b.w, b.y], top: [b.x, minY], vcenter: [b.x, (minY + maxY) / 2 - b.h / 2], bottom: [b.x, maxY - b.h] }[how];
      moveBy(e, Math.round(to[0] - b.x), Math.round(to[1] - b.y));
    }));
  }
  function distribute(axis) {
    const bbs = selList().map(e => [e, H.bbox(e)]); if (bbs.length < 3) return toast(T('hmie.ui.need3'), true);
    const X = axis === 'x', o = bbs.sort((p, q) => X ? p[1].x - q[1].x : p[1].y - q[1].y);
    const lo = Math.min(...o.map(([, b]) => X ? b.x : b.y)), hi = Math.max(...o.map(([, b]) => X ? b.x + b.w : b.y + b.h));
    const gap = (hi - lo - o.reduce((a, [, b]) => a + (X ? b.w : b.h), 0)) / (o.length - 1);
    commit(() => { let at = lo; for (const [e, b] of o) { if (X) moveBy(e, Math.round(at - b.x), 0); else moveBy(e, 0, Math.round(at - b.y)); at += (X ? b.w : b.h) + gap; } });
  }
  function sameSize(k) { const l = selList(); if (l.length < 2) return; const ref = l[0]; commit(() => { for (const e of l) if (e !== ref && e.type !== 'line' && e.type !== 'text' && ref[k] !== undefined) e[k] = ref[k]; }); }
  function order(how) {
    if (!sel.size) return;
    commit(() => {
      const a = items(), picked = a.filter(e => sel.has(e.id)), rest = a.filter(e => !sel.has(e.id));
      if (how === 'front') a.splice(0, a.length, ...rest, ...picked);
      else if (how === 'back') a.splice(0, a.length, ...picked, ...rest);
      else if (how === 'forward') { for (let i = a.length - 2; i >= 0; i--) if (sel.has(a[i].id) && !sel.has(a[i + 1].id)) [a[i], a[i + 1]] = [a[i + 1], a[i]]; }
      else for (let i = 1; i < a.length; i++) if (sel.has(a[i].id) && !sel.has(a[i - 1].id)) [a[i], a[i - 1]] = [a[i - 1], a[i]];
    });
  }
  // Rotating and flipping: lines turn their points around the centre of the selection,
  // other elements turn in place (`rot`, `flip`). Texts only move.
  function turn(how) {
    const l = selList(); if (!l.length) return;
    const bbs = l.map(e => H.bbox(e));
    const cx = (Math.min(...bbs.map(b => b.x)) + Math.max(...bbs.map(b => b.x + b.w))) / 2, cy = (Math.min(...bbs.map(b => b.y)) + Math.max(...bbs.map(b => b.y + b.h))) / 2;
    const pt = ([x, y]) => {
      if (how === 'cw') return [Math.round(cx - (y - cy)), Math.round(cy + (x - cx))];
      if (how === 'ccw') return [Math.round(cx + (y - cy)), Math.round(cy - (x - cx))];
      if (how === 'h') return [Math.round(2 * cx - x), y];
      return [x, Math.round(2 * cy - y)];
    };
    commit(() => l.forEach((e, i) => {
      if (e.type === 'line') { e.points = e.points.map(pt); return; }
      const b = bbs[i], c = pt([b.x + b.w / 2, b.y + b.h / 2]);
      if (e.type !== 'text') {
        const r = +(e.rot || 0);
        if (how === 'cw') e.rot = (r + 90) % 360; else if (how === 'ccw') e.rot = (r + 270) % 360;
        else if (how === 'h') e.flip = !e.flip || undefined;
        else { e.flip = !e.flip || undefined; e.rot = (r + 180) % 360; }
        if (!e.rot) delete e.rot; if (!e.flip) delete e.flip;
      }
      moveBy(e, Math.round(c[0] - b.w / 2 - b.x), Math.round(c[1] - b.h / 2 - b.y));
    }));
  }
  function cut() { if (!sel.size) return; copySel(); deleteSel(); }
  function zoomTo(pct) {
    if (!vb) return; const r = $('#svg').getBoundingClientRect(); const w = r.width * 100 / pct, hh = r.height * 100 / pct;
    vb = [vb[0] + vb[2] / 2 - w / 2, vb[1] + vb[3] / 2 - hh / 2, w, hh]; $('#svg').setAttribute('viewBox', vb.join(' ')); drawOverlay();
  }
  const zoomPct = () => vb ? Math.round($('#svg').getBoundingClientRect().width / vb[2] * 100) : 100;

  // ------------------------------------------------------------------ format (applies to the selection)
  // Which property of an element a format control sets.
  const FMT = {
    fill: e => ({ rect: 'fill', ellipse: 'fill', button: 'fill', bar: 'fill', value: 'bg', line: e.closed ? 'fill' : null }[e.type]),
    stroke: e => (['rect', 'ellipse', 'line'].includes(e.type) ? 'stroke' : null),
    color: e => ({ text: 'color', value: 'color', symbol: 'label.color' }[e.type]),
    size: e => ({ text: 'size', value: 'size', button: 'size', symbol: 'label.size' }[e.type]),
    bold: e => ({ text: 'bold', value: 'bold', symbol: 'label.bold' }[e.type]),
    sw: e => (['rect', 'ellipse', 'line'].includes(e.type) ? 'sw' : null),
    dash: e => (['rect', 'ellipse', 'line'].includes(e.type) ? 'dash' : null),
  };
  function setFormat(what, v) {
    const l = selList().filter(e => FMT[what](e)); if (!l.length) return;
    commit(() => l.forEach(e => {
      const k = FMT[what](e);
      if (what === 'bold') v = !getK(e, k);
      setK(e, k, v === '' || v === false ? undefined : v);
    }));
  }
  function syncFormat() {
    const fb = $('#ws-fmt'); if (!fb) return;
    const l = selList();
    const cur = what => { const e = l.find(x => FMT[what](x)); return e ? getK(e, FMT[what](e)) : undefined; };
    for (const what of ['fill', 'stroke', 'color']) { const c = cur(what); const i = fb.querySelector(`[data-f=${what}]`); i.dataset.value = c || ''; i.classList.toggle('th-none', !c); i.style.background = c ? SkipperTheme.css(c) : ''; i.disabled = !l.some(e => FMT[what](e)); }
    const s = fb.querySelector('[data-f=size]'); s.value = cur('size') ?? ''; s.disabled = !l.some(e => FMT.size(e));
    const w = fb.querySelector('[data-f=sw]'); w.value = String(cur('sw') ?? ''); w.disabled = !l.some(e => FMT.sw(e));
    const d = fb.querySelector('[data-f=dash]'); d.value = cur('dash') ? (['6 4', '2 3', '10 4 2 4'].includes(cur('dash')) ? cur('dash') : 'x') : ''; d.disabled = !l.some(e => FMT.dash(e));
    const b = fb.querySelector('[data-f=bold]'); b.classList.toggle('on', !!cur('bold')); b.disabled = !l.some(e => FMT.bold(e));
  }

  // ------------------------------------------------------------------ menu bar
  const isDisp = () => doc && kind === 'display', onCanvas = () => doc && kind !== 'faceplate';
  const MENUS = () => [
    ['graphic', [
      ['new', 'Ctrl+N', () => $('#b-new').click()],
      ['save', 'Ctrl+S', openSave, () => !!doc],
      ['release', '', () => $('#b-release').click(), () => !!doc],
      ['packages', '', () => open('/packages', '_blank')],
      ['versions', '', () => $('#b-versions').click(), () => !!doc],
      ['preview', '', () => $('#b-preview').click(), isDisp],
      null,
      ['props_doc', '', () => { sel.clear(); drawOverlay(); renderProps(); setTab('props'); }, onCanvas],
    ]],
    ['edit', [
      ['undo', 'Ctrl+Z', doUndo, () => undo.length > 0],
      ['redo', 'Ctrl+Y', doRedo, () => redo.length > 0],
      null,
      ['cut', 'Ctrl+X', cut, () => sel.size > 0],
      ['copy', 'Ctrl+C', () => { copySel(); toast(T('hmie.copied', { count: sel.size })); }, () => sel.size > 0],
      ['paste', 'Ctrl+V', () => paste(true), onCanvas],
      ['duplicate', 'Ctrl+D', () => { copySel(true); paste(); }, () => sel.size > 0],
      ['delete', 'Del', deleteSel, () => sel.size > 0],
      null,
      ['select_all', 'Ctrl+A', () => { sel = new Set(items().filter(editable).map(e => e.id)); drawOverlay(); renderProps(); }, onCanvas],
      ['find', 'Ctrl+H', openFind, isDisp],
    ]],
    ['view', [
      ['show_grid', '', () => { showGrid = !showGrid; localStorage.setItem('skipper.hmi.grid', showGrid ? '1' : '0'); drawOverlay(); syncBar(); }, onCanvas, () => showGrid],
      ['snap', '', () => { $('#snap').checked = !$('#snap').checked; syncBar(); }, onCanvas, () => $('#snap').checked],
      null,
      ['zoom_in', 'Ctrl++', () => zoomAt(1.25), onCanvas],
      ['zoom_out', 'Ctrl+-', () => zoomAt(0.8), onCanvas],
      ['zoom_100', '', () => zoomTo(100), onCanvas],
      ['fit', 'Ctrl+0', fit, onCanvas],
      null,
      ['tab_props', '', () => setTab('props')], ['tab_toolbox', '', () => setTab('toolbox')], ['tab_objects', '', () => setTab('objects')], ['tab_layers', '', () => setTab('layers')],
    ]],
    ['arrange', [
      ['group', 'Ctrl+G', groupSel, () => isDisp() && sel.size > 1],
      ['ungroup', 'Ctrl+Shift+G', ungroupSel, () => isDisp() && selList().some(e => e.group)],
      null,
      ['front', 'Ctrl+Shift+]', () => order('front'), () => sel.size > 0], ['forward', 'Ctrl+]', () => order('forward'), () => sel.size > 0],
      ['backward', 'Ctrl+[', () => order('backward'), () => sel.size > 0], ['back', 'Ctrl+Shift+[', () => order('back'), () => sel.size > 0],
      null,
      ...['left', 'hcenter', 'right', 'top', 'vcenter', 'bottom'].map(a => ['al_' + a, '', () => align(a), () => sel.size > 1]),
      null,
      ['dist_h', '', () => distribute('x'), () => sel.size > 2], ['dist_v', '', () => distribute('y'), () => sel.size > 2],
      ['same_w', '', () => sameSize('w'), () => sel.size > 1], ['same_h', '', () => sameSize('h'), () => sel.size > 1],
      null,
      ['rot_cw', '', () => turn('cw'), () => sel.size > 0], ['rot_ccw', '', () => turn('ccw'), () => sel.size > 0],
      ['flip_h', '', () => turn('h'), () => sel.size > 0], ['flip_v', '', () => turn('v'), () => sel.size > 0],
    ]],
    ['format', [
      ['bold', 'Ctrl+B', () => setFormat('bold'), () => selList().some(e => FMT.bold(e))],
      ['bigger', 'Ctrl+Shift+>', () => fontStep(1), () => selList().some(e => FMT.size(e))],
      ['smaller', 'Ctrl+Shift+<', () => fontStep(-1), () => selList().some(e => FMT.size(e))],
      null,
      ['solid', '', () => setFormat('dash', ''), () => selList().some(e => FMT.dash(e))],
      ['dashed', '', () => setFormat('dash', '6 4'), () => selList().some(e => FMT.dash(e))],
      ['dotted', '', () => setFormat('dash', '2 3'), () => selList().some(e => FMT.dash(e))],
      null,
      ['to_theme', '', () => HmiEditTheme.convert(), () => !!doc],
      ['theme', '', () => HmiEditTheme.edit()],
    ]],
    ['special', [
      ['layout', '', () => open('/hmi/layout', '_blank')],
      ['matrix', '', () => $('#b-matrix').click(), isDisp],
      ['auto_names', '', autoNameAll, isDisp],
      ['check_refs', '', checkRefs, isDisp],
    ]],
    ['help', [
      ['keys', 'F1', showKeys],
      ['manual', '', () => open('/help?screen=/hmi/edit', 'skipper-help')],
    ]],
  ];
  function fontStep(d) {
    const l = selList().filter(e => FMT.size(e)); if (!l.length) return;
    commit(() => l.forEach(e => { const k = FMT.size(e); const cur = +getK(e, k) || (e.type === 'symbol' ? 12 : 14); setK(e, k, Math.max(6, cur + d * (cur >= 24 ? 4 : 2))); }));
  }
  // Menu items show the toolbar icon of the same command.
  const MENU_ALIAS = { delete: 'del', show_grid: 'grid', zoom_100: 'zoom_in', matrix: 'grid' };
  const MENU_ICON = key => { const n = MENU_ALIAS[key] || key; if (!P[n] || key === 'zoom_100' || key === 'matrix') return null; const i = icon(n); i.classList.add('mic'); return i; };
  let openMenu = null;
  function closeMenu() { openMenu?.drop.remove(); openMenu?.mi.classList.remove('open'); openMenu = null; }
  function showMenu(mi, id) {
    closeMenu();
    const def = MENUS().find(m => m[0] === id); const drop = mk('div', { class: 'mdrop' });
    for (const it of def[1]) {
      if (!it) { drop.append(mk('hr')); continue; }
      const [key, keys, run, enabled, checked] = it;
      const on = !enabled || enabled();
      drop.append(mk('div', { class: 'it' + (on ? '' : ' off') + (checked?.() ? ' chk' : ''), onclick: () => { closeMenu(); run(); } }, MENU_ICON(key), T('hmie.ui.m.' + key), keys ? mk('span', { class: 'k' }, keys) : null));
    }
    drop.style.left = mi.offsetLeft + 'px';
    mi.parentElement.append(drop); mi.classList.add('open'); openMenu = { mi, drop, id };
  }
  const mbar = mk('div', { class: 'mbar', id: 'ws-menu' });
  for (const id of ['graphic', 'edit', 'view', 'arrange', 'format', 'special', 'help']) {
    const mi = mk('div', { class: 'mi', 'data-i18n': 'hmie.ui.menu.' + id }, id);
    mi.onclick = ev => { ev.stopPropagation(); if (openMenu?.id === id) closeMenu(); else showMenu(mi, id); };
    mi.onmouseenter = () => { if (openMenu && openMenu.id !== id) showMenu(mi, id); };
    mbar.append(mi);
  }
  addEventListener('click', ev => { if (openMenu && !openMenu.drop.contains(ev.target)) closeMenu(); });
  $('.bar').before(mbar);

  // ------------------------------------------------------------------ toolbars
  const sep = () => mk('span', { class: 'sep' });
  const editBar = mk('span', { class: 'canvas-only', style: 'display:contents' },
    ib('cut', 'hmie.ui.m.cut', cut), ib('copy', 'hmie.ui.m.copy', () => { if (sel.size) { copySel(); toast(T('hmie.copied', { count: sel.size })); } }), ib('paste', 'hmie.ui.m.paste', () => paste(true)), ib('del', 'hmie.ui.m.delete', () => sel.size && deleteSel()));
  $('#b-undo').before(editBar);
  for (const [id, n] of [['#b-undo', 'undo'], ['#b-redo', 'redo']]) { const b = $(id); b.classList.add('ib'); b.replaceChildren(icon(n)); }
  const fontSizes = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 40, 48];
  const colorButton = what => { const b = mk('button', { type: 'button', 'data-f': what, class: 'th-sw', style: 'width:30px', onclick: () => HmiEditTheme.pick(b, b.dataset.value, v => setFormat(what, v)) }); return b; };
  const fmt = mk('div', { class: 'tbar canvas-only', id: 'ws-fmt' },
    mk('label', { 'data-i18n-title': 'hmie.ui.m.fontsize', title: T('hmie.ui.m.fontsize') }, icon('fontsize'), mk('input', { 'data-f': 'size', type: 'number', min: 4, max: 200, list: 'ws-sizes', style: 'width:54px', onchange: ev => setFormat('size', ev.target.value === '' ? '' : +ev.target.value) })),
    mk('datalist', { id: 'ws-sizes' }, fontSizes.map(s => mk('option', { value: s }))),
    ib('bold', 'hmie.ui.m.bold', () => setFormat('bold'), { 'data-f': 'bold' }),
    sep(),
    mk('label', { 'data-i18n-title': 'hmie.ui.f.color', title: T('hmie.ui.f.color') }, icon('tcolor'), colorButton('color')),
    mk('label', { 'data-i18n-title': 'hmie.ui.f.fill', title: T('hmie.ui.f.fill') }, icon('fillc'), colorButton('fill')),
    mk('label', { 'data-i18n-title': 'hmie.ui.f.stroke', title: T('hmie.ui.f.stroke') }, icon('strokec'), colorButton('stroke')),
    sep(),
    mk('select', { 'data-f': 'sw', 'data-i18n-title': 'hmie.ui.f.sw', title: T('hmie.ui.f.sw'), onchange: ev => setFormat('sw', ev.target.value === '' ? '' : +ev.target.value) }, mk('option', { value: '' }, '—'), [0.5, 1, 1.5, 2, 3, 4, 6, 8, 10].map(v => mk('option', { value: String(v) }, v + ' px'))),
    mk('select', { 'data-f': 'dash', 'data-i18n-title': 'hmie.ui.f.dash', title: T('hmie.ui.f.dash'), onchange: ev => ev.target.value !== 'x' && setFormat('dash', ev.target.value) },
      mk('option', { value: '' }, '────'), mk('option', { value: '6 4' }, '─ ─ ─'), mk('option', { value: '2 3' }, '·······'), mk('option', { value: '10 4 2 4' }, '─ · ─ ·'), mk('option', { value: 'x', hidden: true }, '…')));
  const arr = mk('div', { class: 'tbar canvas-only', id: 'ws-arr' },
    ...['left', 'hcenter', 'right', 'top', 'vcenter', 'bottom'].map(a => ib('al_' + a, 'hmie.ui.m.al_' + a, () => align(a))),
    sep(), ib('dist_h', 'hmie.ui.m.dist_h', () => distribute('x')), ib('dist_v', 'hmie.ui.m.dist_v', () => distribute('y')), ib('same_w', 'hmie.ui.m.same_w', () => sameSize('w')), ib('same_h', 'hmie.ui.m.same_h', () => sameSize('h')),
    sep(), ib('front', 'hmie.ui.m.front', () => order('front')), ib('forward', 'hmie.ui.m.forward', () => order('forward')), ib('backward', 'hmie.ui.m.backward', () => order('backward')), ib('back', 'hmie.ui.m.back', () => order('back')),
    sep(), ib('group', 'hmie.ui.m.group', () => isDisp() && groupSel()), ib('ungroup', 'hmie.ui.m.ungroup', () => isDisp() && ungroupSel()),
    sep(), ib('rot_cw', 'hmie.ui.m.rot_cw', () => turn('cw')), ib('rot_ccw', 'hmie.ui.m.rot_ccw', () => turn('ccw')), ib('flip_h', 'hmie.ui.m.flip_h', () => turn('h')), ib('flip_v', 'hmie.ui.m.flip_v', () => turn('v')),
    sep(), ib('zoom_out', 'hmie.ui.m.zoom_out', () => zoomAt(0.8)),
    mk('select', { class: 'zoom', id: 'ws-zoom', onchange: ev => { if (ev.target.value === 'fit') fit(); else zoomTo(+ev.target.value); } }, [25, 50, 75, 100, 150, 200, 300, 400].map(z => mk('option', { value: z }, z + '%')), mk('option', { value: 'fit', 'data-i18n': 'hmi.fit' }, 'Fit'), mk('option', { value: 'cur', hidden: true })),
    ib('zoom_in', 'hmie.ui.m.zoom_in', () => zoomAt(1.25)), ib('fit', 'hmie.ui.m.fit', fit),
    sep(), ib('grid', 'hmie.ui.m.show_grid', () => { showGrid = !showGrid; localStorage.setItem('skipper.hmi.grid', showGrid ? '1' : '0'); drawOverlay(); syncBar(); }, { id: 'ws-grid' }),
    ib('snap', 'hmie.ui.m.snap', () => { $('#snap').checked = !$('#snap').checked; syncBar(); }, { id: 'ws-snap' }),
    $('#grid'));
  $('.bar').after(fmt, arr);
  // Grid controls now live in the arrange bar; the old checkbox stays as state.
  $('#snap').closest('label').style.display = 'none'; $('#z-fit').remove();
  function syncBar() { $('#ws-grid').classList.toggle('on', showGrid); $('#ws-snap').classList.toggle('on', $('#snap').checked); }

  // ------------------------------------------------------------------ panels
  const left = $('.left'), right = $('.right');
  left.classList.add('ws'); right.classList.add('ws');
  $('#ltabs').style.display = 'none';
  const tools = $('#tools'); tools.classList.add('ws-tools');
  const matrixBtn = $('#b-matrix').parentElement;
  const toolbox = $('#p-add');
  const pTree = $('#p-tree');
  left.prepend(mk('div', { class: 'ws-h', 'data-i18n': 'hmie.ui.tools' }, 'Tools'), tools, mk('div', { class: 'ws-h', 'data-i18n': 'hmie.tree.tab' }, 'Elements'));
  pTree.hidden = false; left.append(pTree);
  // Right: edit language, then tabs.
  const props = $('#props'); props.classList.add('grid-on');
  const langSel = mk('select', { id: 'ws-lang', onchange: ev => { editLang = ev.target.value; renderProps(); statusLine(); } });
  const tabsDef = [['props', 'hmie.ui.tab.props'], ['toolbox', 'hmie.ui.tab.toolbox'], ['objects', 'nav.objects'], ['layers', 'hmi.layers']];
  const tabs = mk('div', { class: 'tabs', id: 'ws-tabs' }, tabsDef.map(([t, k]) => mk('button', { 'data-t': t, 'data-i18n': k, onclick: () => setTab(t) }, t)));
  const paneProps = mk('div', { class: 'ws-pane', 'data-p': 'props' }, props);
  const paneTool = mk('div', { class: 'ws-pane', 'data-p': 'toolbox' }, matrixBtn, toolbox);
  const paneObj = mk('div', { class: 'ws-pane', 'data-p': 'objects' }, $('#p-objects'));
  const paneLay = mk('div', { class: 'ws-pane', 'data-p': 'layers' }, $('#p-layers'));
  right.textContent = '';
  right.append(mk('div', { class: 'ws-h', 'data-i18n': 'hmie.ui.languages' }, 'Languages'), mk('div', { class: 'ws-lang' }, langSel), tabs, paneProps, paneTool, paneObj, paneLay);
  // The toolbox keeps the symbol library (heading, search and list) that renderTools() fills.
  toolbox.querySelector('h3')?.remove(); // "Draw" heading: the tools moved to the left
  for (const id of ['p-add', 'p-objects', 'p-layers']) $('#' + id).hidden = false;
  let curTab = localStorage.getItem('skipper.hmi.tab') || 'props';
  function setTab(t) {
    if (t === 'toolbox' && kind !== 'display') t = 'props';
    curTab = t; localStorage.setItem('skipper.hmi.tab', t);
    tabs.querySelectorAll('button').forEach(b => b.classList.toggle('on', b.dataset.t === t));
    right.querySelectorAll('.ws-pane').forEach(p => p.hidden = p.dataset.p !== t);
    tabs.querySelectorAll('[data-t=toolbox],[data-t=objects],[data-t=layers]').forEach(b => b.hidden = kind !== 'display');
  }
  window.wsSetTab = setTab;
  // The editor asks for its old left tabs; the element list is always visible now.
  curLeftTab = 'tree';
  setLeftTab = t => { curLeftTab = 'tree'; if (t === 'objects' || t === 'layers') setTab(t); else setTab(curTab); renderTree(); };

  // Status bar.
  const canvas = $('#canvas');
  const sb = mk('div', { class: 'sbar canvas-only', id: 'ws-status' }, mk('span', { class: 'grow', id: 'ws-sel' }), mk('span', { id: 'ws-lang-s' }), mk('span', { id: 'ws-zoom-s' }), mk('span', { id: 'ws-xy', style: 'min-width:110px' }), mk('span', { id: 'ws-geo', style: 'min-width:220px' }));
  const st = $('#status'); st.classList.add('ws'); sb.querySelector('#ws-xy').append(st);
  $('#wrap-canvas').after(sb);
  void canvas;
  function statusLine() {
    const l = selList();
    $('#ws-sel').textContent = l.length ? T('hmie.ui.n_sel', { count: l.length }) + ' ' + l.slice(0, 6).map(e => elementName(e)).join(', ') + (l.length > 6 ? '…' : '') : (doc ? (kind === 'symbol' ? doc.title || name : doc.title || name) || '' : '');
    $('#ws-lang-s').textContent = editLang || I18n.lang;
    const z = zoomPct(); $('#ws-zoom-s').textContent = z + '%';
    const zs = $('#ws-zoom'); if (zs) { if ([...zs.options].some(o => o.value === String(z))) zs.value = String(z); else { zs.options[zs.options.length - 1].textContent = z + '%'; zs.value = 'cur'; } }
    if (l.length === 1) {
      const e = l[0], b = H.bbox(e);
      $('#ws-geo').textContent = e.type === 'line' ? T('hmie.ui.geo_line', { x1: e.points[0][0], y1: e.points[0][1], x2: e.points.at(-1)[0], y2: e.points.at(-1)[1] }) : T('hmie.ui.geo', { x: Math.round(b.x), y: Math.round(b.y), w: Math.round(b.w), h: Math.round(b.h), angle: e.rot || 0 });
    } else $('#ws-geo').textContent = '';
  }

  // ------------------------------------------------------------------ visible grid
  function drawGrid() {
    const ov = $('#overlay'); if (!ov) return;
    $('#svg').querySelector('.ws-grid')?.remove();
    if (!showGrid || !doc || kind === 'faceplate') return;
    const g = grid(), px = $('#svg').getBoundingClientRect().width / (vb?.[2] || 1);
    let step = g; while (step * px < 6) step *= 5;
    const W = kind === 'symbol' ? doc.w : doc.width, Hh = kind === 'symbol' ? doc.h : doc.height;
    const defs = document.createElementNS(NS, 'g'); defs.classList.add('ws-grid'); defs.setAttribute('pointer-events', 'none');
    const pid = 'ws-gp';
    defs.innerHTML = `<defs><pattern id="${pid}" width="${step}" height="${step}" patternUnits="userSpaceOnUse"><path d="M ${step} 0 L 0 0 0 ${step}" fill="none" stroke="#5a6470" stroke-opacity=".28" stroke-width="${1 / px}"/></pattern></defs><rect x="0" y="0" width="${W}" height="${Hh}" fill="url(#${pid})"/>`;
    // Just above the background, under the elements.
    const bg = $('#svg').querySelector('.hmi-bg'); if (bg) bg.after(defs); else ov.prepend(defs);
  }

  // ------------------------------------------------------------------ automatic names
  const BASE = { rect: 'Rectangle', ellipse: 'Ellipse', text: 'Text', value: 'Value', bar: 'Bar', alarm_line: 'AlarmLine', alarm_list: 'AlarmList', alarm_areas: 'AlarmAreas', system_nodes: 'Servers', system_engines: 'Engines', time_range: 'TimeRange', alarm_history: 'AlarmHistory', web: 'WebPage', button: 'Button', menu: 'Menu', card: 'Card', image: 'Image' };
  const baseName = e => e.type === 'line' ? (e.pipe ? 'Pipe' : e.closed ? 'Polygon' : 'Line') : e.type === 'symbol' ? (e.object ? e.object + '_' : '') + 'Symbol' : BASE[e.type] || 'Element';
  function nextName(e, taken) {
    const b = baseName(e); let n = 1;
    for (const x of taken) { const m = x.startsWith(b) && /^\d+$/.test(x.slice(b.length)) ? +x.slice(b.length) : 0; if (m >= n) n = m + 1; }
    const nm = b + n; taken.add(nm); return nm;
  }
  function nameNew(list) {
    if (kind !== 'display') return;
    const taken = new Set(doc.elements.filter(e => !list.includes(e)).map(e => e.name).filter(Boolean));
    for (const e of list) { if (!e.name || taken.has(e.name)) e.name = nextName(e, taken); else taken.add(e.name); }
  }
  function autoNameAll() { const l = doc.elements.filter(e => !e.name); if (!l.length) return toast(T('hmie.ui.all_named')); commit(() => nameNew(l)); toast(T('hmie.ui.named', { count: l.length })); }
  function checkRefs() {
    const bad = doc.elements.filter(e => (e.object && objects.size && !objects.has(e.object)) || (e.tag && tags.size && !tags.has(e.tag)));
    if (!bad.length) return toast(T('hmie.ui.refs_ok'));
    sel = new Set(bad.map(e => e.id)); drawOverlay(); renderProps(); toast(T('hmie.unknown_refs', { count: bad.length, list: bad.slice(0, 5).map(e => e.object || e.tag).join(', ') }), true);
  }

  // ------------------------------------------------------------------ shortcuts
  function showKeys() {
    const rows = [['Ctrl+Z / Ctrl+Y', 'undo'], ['Ctrl+X / C / V', 'cut'], ['Ctrl+D', 'duplicate'], ['Ctrl+A', 'select_all'], ['Ctrl+G / Ctrl+Shift+G', 'group'], ['Ctrl+H', 'find'], ['Ctrl+] / Ctrl+[', 'forward'], ['Ctrl+B', 'bold'], ['Ctrl++ / Ctrl+- / Ctrl+0', 'zoom_in'], ['← ↑ → ↓ (Shift)', 'nudge'], ['Shift', 'shift'], ['Ctrl+klik', 'ctrlclick'], ['Spatie / Alt + slepen', 'pan'], ['Dubbelklik / Enter', 'finish']];
    const d = mk('dialog', { class: 'ws-keys' }, mk('h3', {}, T('hmie.ui.m.keys')), mk('table', {}, rows.map(([k, t]) => mk('tr', {}, mk('td', {}, k), mk('td', {}, T('hmie.ui.k.' + t))))), mk('div', { style: 'text-align:right;margin-top:10px' }, mk('button', { onclick: () => d.close() }, T('common.close'))));
    d.onclose = () => d.remove(); document.body.append(d); d.showModal();
  }
  addEventListener('keydown', ev => {
    if (ev.target.closest('input, textarea, select')) return;
    if (ev.key === 'F1') { ev.preventDefault(); showKeys(); return; }
    if (!doc || kind === 'faceplate') return;
    const mod = ev.ctrlKey || ev.metaKey; if (!mod) return;
    const k = ev.key;
    const run = fn => { ev.preventDefault(); fn(); };
    if (k.toLowerCase() === 'x') return run(cut);
    if (k === ']' || k === '}') return run(() => order(ev.shiftKey ? 'front' : 'forward'));
    if (k === '[' || k === '{') return run(() => order(ev.shiftKey ? 'back' : 'backward'));
    if (k.toLowerCase() === 'b') return run(() => setFormat('bold'));
    if (k === '+' || k === '=') return run(() => zoomAt(1.25));
    if (k === '-') return run(() => zoomAt(0.8));
    if (k === '0') return run(fit);
    if (k.toLowerCase() === 'n') return run(() => $('#b-new').click());
    if (ev.shiftKey && (k === '>' || k === '.')) return run(() => fontStep(1));
    if (ev.shiftKey && (k === '<' || k === ',')) return run(() => fontStep(-1));
  });

  // ------------------------------------------------------------------ hooks into the editor
  const wrap = (fnName, after) => { const orig = window[fnName]; window[fnName] = function (...a) { const r = orig.apply(this, a); after(r, a); return r; }; };
  // Tools as icons with the name as tooltip.
  wrap('renderTools', () => {
    const list = TOOLS(kind);
    [...tools.querySelectorAll('button')].forEach((b, i) => {
      const t = list[i]?.[0]; if (!t) return;
      const ic = t === 'line' && kind === 'display' ? 'pipe' : t;
      b.title = list[i][1]; b.classList.add('ib'); b.replaceChildren(icon(ic));
    });
  });
  wrap('drawOverlay', () => { drawGrid(); statusLine(); syncFormat(); });
  wrap('addElement', r => { if (r && kind === 'display' && !r.name) { nameNew([r]); renderProps(); renderTree(); } });
  wrap('paste', () => { if (kind === 'display') { nameNew(doc.elements.filter(e => sel.has(e.id))); renderProps(); renderTree(); } });
  wrap('showKind', () => { setTab(curTab); syncBar(); statusLine(); });
  // Property grid: the headings fold, and stay folded while you click around.
  const shut = new Set(JSON.parse(localStorage.getItem('skipper.hmi.shut') || '[]'));
  wrap('renderProps', () => {
    let cur = null;
    for (const n of [...props.children]) {
      if (n.tagName === 'H4') {
        cur = n.textContent.replace(/ · .*$/, '').replace(/\d+/g, '#');
        n.classList.toggle('shut', shut.has(cur));
        const key = cur; n.onclick = () => { shut.has(key) ? shut.delete(key) : shut.add(key); localStorage.setItem('skipper.hmi.shut', JSON.stringify([...shut])); renderProps(); };
      } else if (cur && shut.has(cur)) n.classList.add('ws-hide');
    }
    statusLine(); syncFormat();
  });
  // Edit language: text fields write the translation (<field>_i18n.<lang>), with the base
  // text as placeholder.
  const TRANSLATABLE = new Set(['text', 'title', 'onText', 'offText', 'description']);
  wrap('datalists', () => {});
  const baseField = window.field;
  window.field = function (target, spec, onChange, help) {
    const [key, label, type, extra] = spec;
    if (editLang && (type === 'text' || type === 'area' || type === undefined) && TRANSLATABLE.has(key.split('.').pop())) {
      const base = getK(target, key);
      const rows = baseField(target, [key + '_i18n.' + editLang, `${label} (${editLang})`, type, Object.assign({}, typeof extra === 'object' ? extra : {}, { placeholder: base ?? '' })], onChange, help);
      if (type === 'area') rows[0].querySelector('textarea').placeholder = base ?? '';
      return rows;
    }
    return baseField(target, spec, onChange, help);
  };
  function fillLangs() {
    langSel.replaceChildren(mk('option', { value: '' }, T('hmie.ui.base_text')), ...I18n.languages.map(l => mk('option', { value: l.code }, `${l.name || l.code} (${l.code})`)));
    langSel.value = editLang;
  }
  // Translations are ready once the editor started; fill the language list then.
  const t0 = setInterval(() => { if (I18n.languages.length && T('hmie.ui.base_text') !== 'hmie.ui.base_text') { clearInterval(t0); fillLangs(); setTab(curTab); syncBar(); statusLine(); } }, 200);
  setTab(curTab); syncBar();
})();
