// The MQTT broker of the installation on the page System: how busy it is now, and lately.
// The page calls SystemBroker.show(overview) after every refresh. Uses trendBoxes, esc and
// span of the page.
//
//   <section id="sys-broker" hidden></section>
//   <script src="/system-broker.js"></script>   after the script of the page
(() => {
  'use strict';
  const root = document.getElementById('sys-broker');
  if (!root) return;
  const t = (key, args) => T('system.broker.' + key, args);
  const TRENDS = [['mqtt_clients', 'system.broker.clients'], ['mqtt_in_s', 'system.broker.in_s'], ['mqtt_out_s', 'system.broker.out_s'], ['mqtt_dropped_s', 'system.broker.dropped_s'], ['svc.mosquitto.cpu', 'system.broker.cpu'], ['svc.mosquitto.mem_mb', 'system.broker.mem']];
  root.innerHTML = `<h2><span id="sb-title"></span><select id="sb-range"></select></h2><p class="pad" id="sb-now"></p><div class="trends" id="sb-trends"></div>`;
  const range = root.querySelector('#sb-range');
  let node = null, drawn = 0;

  async function draw() {
    drawn = Date.now();
    const asked = node, html = await trendBoxes(asked, TRENDS, range.value);
    if (asked === node) root.querySelector('#sb-trends').innerHTML = html;
  }
  range.onchange = draw;

  function now(n) {
    const b = n.data.broker;
    if (n.age_s > 3 * n.interval_s + 5) return [T('system.stale', { age: span(n.age_s) }), 'err'];
    if (b.error) return [t('error', { msg: b.error }), 'err'];
    const num = (v, digits = 1) => v == null ? '–' : I18n.num(v, 0, digits);
    const parts = [t('now', { clients: num(b.clients, 0), in: num(b.in_s), out: num(b.out_s), in_kb: num(b.in_kbs), out_kb: num(b.out_kbs) }), t('kept', { retained: num(b.retained, 0), subscriptions: num(b.subscriptions, 0) })];
    if (b.dropped) parts.push(t('dropped', { count: num(b.dropped, 0) }));
    return [parts.join(' '), b.dropped_s > 0 ? 'warn' : ''];
  }

  function show(o) {
    const n = o.nodes.find(x => x.data.broker);
    root.hidden = !n;
    if (!n) return;
    if (!range.options.length) range.innerHTML = [[60, 'hour'], [1440, 'day'], [10080, 'week']].map(([m, k]) => `<option value="${m}">${esc(T('system.range_' + k))}</option>`).join('');
    root.querySelector('#sb-title').textContent = t('title', { node: n.node, version: n.data.broker.version || '' });
    const [text, cls] = now(n), el = root.querySelector('#sb-now');
    el.textContent = text; el.className = 'pad ' + cls;
    if (node !== n.node || Date.now() - drawn > 60e3) { node = n.node; draw(); }
  }
  window.SystemBroker = { show };
})();
