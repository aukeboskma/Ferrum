// Screenshots: a camera button in the header of every screen, and the keys Print Screen and F8.
// Loaded by /session.js. The picture goes to the server; /screenshots shows them all.
//
// A web page cannot photograph the screen without asking for permission every time. So the
// page is drawn again: a copy of the document with its styles goes into an SVG, and the
// browser paints that on a canvas. Panes (iframes) are done one by one in the same way.
// Nothing outside Skipper can get into the picture.
(function () {
  'use strict';
  if (window.top !== window) { // a pane: the whole monitor is photographed
    addEventListener('keydown', ev => { if (ev.key === 'F8') { ev.preventDefault(); if (!ev.repeat) window.top.SkipperShot?.take(); } });
    addEventListener('keyup', ev => { if (ev.key === 'PrintScreen') window.top.SkipperShot?.take(); });
    return;
  }
  const XHTML = 'http://www.w3.org/1999/xhtml', SVG = 'http://www.w3.org/2000/svg';
  const MAX_SIDE = 4096, THUMB = 480;

  // ---------------------------------------------------------------- drawing
  // The rules of the page. Conditions on the screen are decided here: inside the picture the
  // browser would judge them again, with other answers.
  function css(win) {
    const out = [];
    const walk = rules => {
      for (const r of rules) {
        if (r.type === 4) { if (win.matchMedia(r.conditionText).matches) walk(r.cssRules); } // @media
        else if (r.type === 3) { if (r.styleSheet) walk(r.styleSheet.cssRules); }             // @import
        else out.push(r.cssText);
      }
    };
    for (const s of win.document.styleSheets) {
      if (s.disabled || (s.media.mediaText && !win.matchMedia(s.media.mediaText).matches)) continue;
      try { walk(s.cssRules); } catch { /* of another site: none in Skipper */ }
    }
    return out.join('\n');
  }

  const dataUrl = blob => new Promise((ok, no) => { const f = new FileReader(); f.onload = () => ok(f.result); f.onerror = no; f.readAsDataURL(blob); });
  const load = src => new Promise((ok, no) => { const i = new Image(); i.onload = () => ok(i); i.onerror = () => no(new Error('the browser cannot draw this page')); i.src = src; });

  // An iframe or canvas becomes a picture in the same place.
  const PLACE = ['position', 'left', 'top', 'right', 'bottom', 'width', 'height', 'transform', 'transform-origin', 'display', 'margin', 'border', 'border-radius', 'z-index', 'grid-area', 'flex', 'align-self', 'box-sizing', 'opacity'];
  function picture(win, el, src) {
    const img = document.createElementNS(XHTML, 'img'), s = win.getComputedStyle(el);
    for (const p of PLACE) img.style.setProperty(p, s.getPropertyValue(p));
    img.style.objectFit = 'fill'; img.style.maxWidth = 'none';
    img.setAttribute('src', src);
    return img;
  }

  // What the page shows but does not have in its HTML: typed text, scrolling, canvases.
  async function live(win, from, to, scale) {
    const a = [from, ...from.querySelectorAll('*')], b = [to, ...to.querySelectorAll('*')];
    const drop = [];
    for (let i = 0; i < a.length; i++) {
      const x = a[i], y = b[i], tag = x.localName;
      if (tag === 'script' || tag === 'style' || tag === 'link' || tag === 'noscript' || tag === 'template' || x.dataset?.noShot !== undefined) { drop.push(y); continue; }
      if (tag === 'iframe') {
        if (!x.clientWidth || !x.contentDocument) continue;
        const zoom = x.getBoundingClientRect().width / (x.offsetWidth || 1);
        const c = await draw(x.contentWindow, scale * zoom);
        y.replaceWith(picture(win, x, c.toDataURL()));
      } else if (tag === 'canvas') {
        if (x.width && x.height) y.replaceWith(picture(win, x, x.toDataURL()));
      } else if (tag === 'img') {
        const src = x.currentSrc || x.src;
        if (src && !src.startsWith('data:')) {
          y.removeAttribute('srcset'); y.removeAttribute('loading');
          const r = await fetch(src).catch(() => null);
          if (r?.ok) y.setAttribute('src', await dataUrl(await r.blob()));
        }
      } else if (tag === 'input') {
        if (x.type === 'checkbox' || x.type === 'radio') y.toggleAttribute('checked', x.checked);
        else y.setAttribute('value', x.type === 'password' ? '•'.repeat(x.value.length) : x.value);
      } else if (tag === 'textarea') y.textContent = x.value;
      else if (tag === 'option') y.toggleAttribute('selected', x.selected);
      else if (tag === 'dialog') {
        if (!x.open) { drop.push(y); continue; }
        // Above everything else in the page; in the picture it needs a place of its own.
        const r = x.getBoundingClientRect();
        y.style.cssText += `;position:fixed;inset:auto;left:${r.left}px;top:${r.top}px;width:${r.width}px;height:${r.height}px;max-width:none;max-height:none;margin:0;box-sizing:border-box;z-index:2147483000`;
        if (x.matches(':modal')) {
          const back = document.createElementNS(XHTML, 'div');
          back.style.cssText = `position:fixed;inset:0;z-index:2147482999;background:${win.getComputedStyle(x, '::backdrop').backgroundColor}`;
          y.before(back);
        }
      }
      if (i && (x.scrollTop || x.scrollLeft) && x !== win.document.body) scrolled(win, x, y);
    }
    drop.forEach(n => n.remove());
  }

  // A copy starts at the top: move what is in it instead.
  function scrolled(win, x, y) {
    for (const k of [...y.childNodes]) if (k.nodeType === 3 && k.data.trim()) { const s = document.createElementNS(XHTML, 'span'); k.replaceWith(s); s.append(k); }
    // Headings that stay in view while the rest scrolls.
    const all = [...x.querySelectorAll('*')], copy = [...y.querySelectorAll('*')].filter(n => !(n.localName === 'span' && !n.attributes.length && n.parentNode === y));
    if (all.length === copy.length) all.forEach((el, i) => {
      if (win.getComputedStyle(el).position !== 'sticky') return;
      const prev = el.previousElementSibling, up = el.parentElement.getBoundingClientRect();
      const natural = el.localName === 'th' || el.localName === 'td' || !prev ? up.top - (el.parentElement === x ? x.scrollTop : 0) : prev.getBoundingClientRect().bottom;
      const by = el.getBoundingClientRect().top - natural;
      copy[i].style.position = 'relative'; copy[i].style.top = (by > 0 ? by : 0) + 'px'; copy[i].style.bottom = 'auto';
    });
    for (const k of y.children) k.style.translate = `${-x.scrollLeft}px ${-x.scrollTop}px`;
  }

  async function draw(win, scale) {
    const doc = win.document, w = win.innerWidth, h = win.innerHeight;
    const root = doc.documentElement.cloneNode(true);
    const rules = css(win); // before anything changes
    await live(win, doc.documentElement, root, scale);
    const at = doc.scrollingElement;
    if (at && (at.scrollTop || at.scrollLeft)) { root.style.position = 'relative'; root.style.top = -at.scrollTop + 'px'; root.style.left = -at.scrollLeft + 'px'; }
    const style = document.createElementNS(XHTML, 'style');
    // Nothing halfway a transition. Scrollbars keep their place but would show a wrong position.
    style.textContent = rules + '\n*,*::before,*::after{transition:none!important;scrollbar-color:transparent transparent!important}';
    root.querySelector('head').replaceChildren(style);

    const svg = document.createElementNS(SVG, 'svg'), fo = document.createElementNS(SVG, 'foreignObject');
    for (const [k, v] of [['width', w], ['height', h]]) { svg.setAttribute(k, v); fo.setAttribute(k, v); }
    fo.append(root); svg.append(fo);
    // XML does not allow control characters, a value from a PLC may have them.
    // eslint-disable-next-line no-control-regex
    const xml = new XMLSerializer().serializeToString(svg).replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\ufffe\uffff]|&#x?0*(?:[0-8bcef]|1[0-9a-f]);/gi, '');
    const img = await load('data:image/svg+xml;charset=utf-8,' + encodeURIComponent(xml));

    const c = document.createElement('canvas');
    c.width = Math.max(1, Math.round(w * scale)); c.height = Math.max(1, Math.round(h * scale));
    const g = c.getContext('2d');
    const bg = [doc.body, doc.documentElement].map(e => win.getComputedStyle(e).backgroundColor).find(v => v && v !== 'rgba(0, 0, 0, 0)');
    g.fillStyle = bg || '#fff'; g.fillRect(0, 0, c.width, c.height);
    g.drawImage(img, 0, 0, c.width, c.height);
    return c;
  }

  // ---------------------------------------------------------------- what it is
  const plain = t => t.split(' · ').filter(x => x && x !== 'Skipper' && x !== env()).join(' · ');
  const env = () => document.getElementById('env-name')?.textContent.split(' · ')[0] || '';
  function title() {
    // Some screens have no title of their own: the chosen tab, or the heading.
    const own = plain(document.title) || [...document.querySelectorAll('nav .on, header h1')].map(n => n.textContent.trim()).find(t => t && t !== 'Skipper') || '';
    const panes = [...document.querySelectorAll('iframe[data-skipper-pane]')].map(f => plain(f.contentDocument?.title || '')).filter(Boolean);
    return [own, panes.join(', ')].filter(Boolean).join(': ') || T('shot.untitled');
  }

  // A strip below the picture: whoever receives it sees where and when it was made.
  function signed(c, scale, text) {
    const bar = Math.round(24 * scale), out = document.createElement('canvas');
    out.width = c.width; out.height = c.height + bar;
    const g = out.getContext('2d');
    g.drawImage(c, 0, 0);
    g.fillStyle = '#2b3138'; g.fillRect(0, c.height, out.width, bar);
    g.fillStyle = '#fff'; g.textBaseline = 'middle'; g.font = `${Math.round(13 * scale)}px system-ui, "Segoe UI", sans-serif`;
    g.fillText(text, Math.round(10 * scale), c.height + bar / 2, out.width - 20 * scale);
    return out;
  }
  const blob = (c, type, q) => new Promise((ok, no) => c.toBlob(b => b ? ok(b) : no(new Error('no picture')), type, q));
  const base64 = async b => (await dataUrl(b)).split(',')[1];
  function small(c) {
    const k = Math.min(1, THUMB / c.width), t = document.createElement('canvas');
    t.width = Math.round(c.width * k); t.height = Math.max(1, Math.round(c.height * k));
    const g = t.getContext('2d'); g.imageSmoothingQuality = 'high'; g.drawImage(c, 0, 0, t.width, t.height);
    return t;
  }

  // ---------------------------------------------------------------- sharing, also for /screenshots
  function fileName(ts, name) {
    const d = new Date(ts), p = n => String(n).padStart(2, '0');
    const what = name.normalize('NFKD').replace(/[^\w]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 60);
    return `skipper-${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}${what ? '-' + what : ''}.png`;
  }
  function save(url, name) { const a = document.createElement('a'); a.href = url; a.download = name; document.body.append(a); a.click(); a.remove(); }
  // Only on HTTPS (or localhost); otherwise the button is not there.
  const canCopy = () => !!(navigator.clipboard?.write && window.ClipboardItem);
  const copy = png => navigator.clipboard.write([new ClipboardItem({ 'image/png': png })]);

  // Mailing: for operators and engineers. The window comes from /screenshot-mail.js.
  let allowed = null, script = null;
  const canMail = () => allowed ||= fetch('/api/screenshots/mail').then(r => r.ok, () => false);
  async function mail(s) {
    script ||= new Promise((ok, no) => document.head.append(Object.assign(document.createElement('script'), { src: '/screenshot-mail.js', onload: ok, onerror: () => { script = null; no(new Error('no connection')); } })));
    await script;
    return window.SkipperShotMail.open(s);
  }

  // ---------------------------------------------------------------- button and panel
  const el = (tag, attrs, ...kids) => { const n = document.createElement(tag); Object.assign(n, attrs); n.append(...kids); return n; };
  let panel = null, busy = false, timer = 0;
  function close() { clearTimeout(timer); if (panel?.url) URL.revokeObjectURL(panel.url); panel?.remove(); panel = null; }
  function show(...kids) {
    close();
    if (!document.getElementById('shot-css')) document.head.append(el('style', { id: 'shot-css', textContent: `
      #shot-panel { position:fixed; right:16px; bottom:16px; width:320px; z-index:2147483600; background:var(--panel,#fff); color:var(--text,#1d2329); border:1px solid var(--line,#dde1e6); border-radius:10px; box-shadow:0 10px 32px rgb(var(--shade, 0 0 0) / .35); padding:12px; font:14px/1.4 system-ui,"Segoe UI",sans-serif; text-align:left; }
      #shot-panel .top { display:flex; align-items:center; gap:8px; margin-bottom:8px; } #shot-panel .top b { flex:1; }
      #shot-panel img { display:block; width:100%; max-height:200px; object-fit:contain; background:#2b3138; border:1px solid var(--line,#dde1e6); border-radius:6px; }
      #shot-panel input { width:100%; box-sizing:border-box; margin:8px 0; font:inherit; color:inherit; background:var(--bg,#f4f5f7); border:1px solid var(--line,#dde1e6); border-radius:6px; padding:5px 8px; }
      #shot-panel .row { display:flex; gap:6px; flex-wrap:wrap; }
      #shot-panel button, #shot-panel a { font:inherit; font-size:13px; color:inherit; background:none; border:1px solid var(--line,#dde1e6); border-radius:6px; padding:4px 10px; cursor:pointer; text-decoration:none; }
      #shot-panel .x { border:0; padding:0 4px; font-size:16px; } #shot-panel p { margin:6px 0; color:var(--bad,#b42318); overflow-wrap:anywhere; }` }));
    panel = el('div', { id: 'shot-panel', role: 'status' }, ...kids);
    panel.dataset.noShot = '';
    // Beside an open dialog nothing can be clicked: then the panel goes in it.
    const dlg = document.querySelector('dialog:modal');
    (dlg || document.body).append(panel);
    dlg?.addEventListener('close', () => { if (panel && dlg.contains(panel)) document.body.append(panel); }, { once: true });
  }
  const top = text => el('div', { className: 'top' }, el('b', { textContent: text }), el('button', { type: 'button', className: 'x', textContent: '✕', title: T('common.close'), onclick: close }));
  function later() {
    clearTimeout(timer);
    timer = setTimeout(() => { if (panel?.matches(':hover, :focus-within')) later(); else close(); }, 12000);
  }

  async function send(path, method, body) {
    const r = await fetch(path, { method, headers: { 'Content-Type': 'application/json' }, body: body && JSON.stringify(body) });
    if (!r.ok) throw new Error(await r.text() || r.status);
    return r.status === 204 ? null : r.json();
  }

  async function take() {
    if (busy) return;
    busy = true; close();
    const btn = document.getElementById('shot'); if (btn) btn.disabled = true;
    try {
      const ts = new Date(), name = title();
      const scale = Math.min(devicePixelRatio || 1, MAX_SIDE / Math.max(innerWidth, innerHeight));
      const c = signed(await draw(window, scale), scale, ['Skipper', document.getElementById('env-name')?.textContent, name, document.getElementById('who')?.textContent, I18n.dateTime(ts)].filter(Boolean).join('  ·  '));
      const png = await blob(c, 'image/png'), url = URL.createObjectURL(png);
      const flash = b => { const t = b.textContent; b.textContent = '✓'; setTimeout(() => { b.textContent = t; }, 1200); };
      const row = el('div', { className: 'row' });
      const fail = e => { row.before(el('p', { textContent: T('common.error', { msg: e.message }) })); };
      if (canCopy()) row.append(el('button', { type: 'button', textContent: T('shot.copy'), onclick: ev => copy(png).then(() => flash(ev.target), fail) }));
      row.append(el('button', { type: 'button', textContent: T('shot.download'), onclick: () => save(url, fileName(ts, name)) }));
      let saved = null;
      try {
        saved = await send('/api/screenshots', 'POST', { title: name, page: location.pathname + location.search, image: await base64(png), thumb: await base64(await blob(small(c), 'image/jpeg', .8)) });
      } catch (e) { // the picture itself is there: copy and download still work
        show(top(T('shot.not_saved')), el('img', { src: url, alt: '' }), el('p', { textContent: e.message }), row);
        panel.url = url; return;
      }
      const note = el('input', { maxLength: 300, placeholder: T('shot.note_ph') });
      note.setAttribute('aria-label', T('shot.note'));
      note.onchange = () => send('/api/screenshots/' + saved.id, 'PUT', { note: note.value }).catch(fail);
      note.onkeydown = ev => { ev.stopPropagation(); if (ev.key === 'Enter') { ev.preventDefault(); note.blur(); } };
      row.append(el('a', { href: '/screenshots?id=' + saved.id, textContent: T('shot.view') }),
        el('button', { type: 'button', textContent: T('shot.delete'), onclick: () => send('/api/screenshots/' + saved.id, 'DELETE').then(close, fail) }));
      const post = el('button', { type: 'button', textContent: T('shot.mail.button'), hidden: true, onclick: () => mail({ id: saved.id, title: name, note: note.value }).then(close, fail) });
      row.prepend(post); canMail().then(ok => { post.hidden = !ok; });
      show(top(T('shot.saved')), el('img', { src: url, alt: '' }), note, row);
      panel.url = url; later();
    } catch (e) {
      console.warn('screenshot:', e);
      show(top(T('shot.failed')), el('p', { textContent: e.message }));
    } finally { busy = false; if (btn) btn.disabled = false; }
  }

  addEventListener('keydown', ev => { if (ev.key === 'F8') { ev.preventDefault(); if (!ev.repeat) take(); } });
  addEventListener('keyup', ev => { if (ev.key === 'PrintScreen') take(); });
  window.SkipperShot = { take, copy, canCopy, canMail, mail, save, fileName };

  const logout = document.getElementById('logout');
  if (logout) {
    const b = el('button', { type: 'button', id: 'shot', title: 'Screenshot (F8)', onclick: take });
    b.dataset.i18nTitle = 'shot.take'; b.setAttribute('aria-label', 'Screenshot');
    b.innerHTML = '<svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true" style="width:17px;height:17px;flex:none"><path d="M3 8h4l2-3h6l2 3h4v11H3z"/><circle cx="12" cy="13" r="3.5"/></svg>';
    b.style.cssText = 'font:inherit;background:none;border:1px solid currentColor;border-radius:6px;padding:1px 7px;height:22px;cursor:pointer;color:inherit;opacity:.8;margin-left:6px;display:inline-flex;align-items:center;vertical-align:middle';
    logout.before(b);
    if (window.I18n?.has('shot.take')) b.title = T('shot.take'); // the texts were there first
  }
})();
