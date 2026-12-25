// Trend tool: the arrow keys. Left and right move in time, up zooms out and down zooms in.
(function () {
  'use strict';
  const PAN = .25, ZOOM = 1.5, MIN = 10000, MAX = 5 * 366 * 86400000;

  // The window { to, span, live } after a key, or null for another key. `anchor` is the moment
  // that stays in place while zooming (the middle without one); a live window stays live.
  function next(key, w, now, anchor) {
    if (key === 'ArrowLeft') return { to: w.to - w.span * PAN, span: w.span, live: false };
    if (key === 'ArrowRight') {
      const to = w.to + w.span * PAN;
      return w.live || to >= now ? { to: now, span: w.span, live: true } : { to, span: w.span, live: false };
    }
    if (key !== 'ArrowUp' && key !== 'ArrowDown') return null;
    const span = Math.max(MIN, Math.min(MAX, key === 'ArrowUp' ? w.span * ZOOM : w.span / ZOOM));
    if (w.live) return { to: now, span, live: true };
    const t = anchor ?? w.to - w.span / 2, to = t + (w.to - t) * span / w.span;
    return { to: Math.min(to, Math.max(now, w.to)), span, live: false };
  }

  if (typeof module !== 'undefined') { module.exports = { next }; return; }

  // Keys that belong to a field, a list or a dialog stay there.
  function elsewhere(e) {
    if (e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || document.querySelector('dialog[open]')) return true;
    const el = e.target.closest?.('input, select, textarea, [contenteditable]');
    return !!el && el.type !== 'checkbox';
  }

  // { window(): the window or null, anchor(), set(window, first), load() }. The chart moves at
  // once; its data follows at most four times a second while a key is held down.
  function init(h) {
    let timer = null, last = 0;
    document.addEventListener('keydown', e => {
      const w = elsewhere(e) ? null : h.window(); if (!w) return;
      const n = next(e.key, w, Date.now(), h.anchor()); if (!n) return;
      e.preventDefault();
      if (n.to === w.to && n.span === w.span) return;
      h.set(n, Date.now() - last > 1000); last = Date.now();
      timer ??= setTimeout(() => { timer = null; h.load(); }, 250);
    });
  }

  window.TrendKeys = { init };
})();
