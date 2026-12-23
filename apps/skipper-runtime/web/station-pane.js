// A screen inside a pane of a workstation monitor (/station). Loaded by /session.js.
// Hides what the monitor already has (header, menu) and lets the displays that an operator
// chooses here open in another pane or on another monitor.
(() => {
  'use strict';
  const host = window.frameElement;
  const cfg = JSON.parse(host.dataset.pane);
  const css = document.createElement('style');
  // The operator screen has its own tabs (live, objects) in the header; keep only those.
  const live = location.pathname === '/';
  css.textContent = (live ? 'header h1, header #env-name, header .meta, header nav a, #lang, #logout { display:none !important; } header { border-top:0 !important; }' : 'body > header { display:none !important; }')
    + (location.pathname === '/hmi' ? ' .wrap > aside { display:none !important; }' + (cfg.tabs ? '' : ' #navbar { display:none !important; }') : '');
  document.head.append(css);

  if (location.pathname !== '/hmi') return;
  const bus = new BroadcastChannel('skipper-station');
  const waiting = new Map();
  bus.onmessage = ev => { const w = waiting.get(ev.data.done); if (w) { waiting.delete(ev.data.done); clearTimeout(w); } };

  function hook() {
    const open = window.open; // of hmi.html, with the history of hmi-nav.js
    window.SkipperPane = { show: name => open(name) };
    if (!cfg.opens) return;
    window.open = function (name, version) {
      // The first display of this pane, or the one it shows already.
      if (!docName || version || name === docName) return open(name, version);
      const id = Math.random().toString(36).slice(2);
      // Nobody there (monitor off or gone): open it here after all.
      waiting.set(id, setTimeout(() => { waiting.delete(id); open(name); }, 700));
      bus.postMessage({ id, station: cfg.station, to: cfg.opens, open: name });
      return Promise.resolve();
    };
  }
  if (document.readyState === 'complete') hook(); else addEventListener('load', hook);
})();
