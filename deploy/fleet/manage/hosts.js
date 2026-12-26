// The Proxmox servers on the page of the management VM: load, errors, linking a server and
// making a VM. Uses the helpers of manage.js, which is loaded after this.
'use strict';
const HOSTS = (() => {
  const at = id => document.getElementById(id);
  const percent = v => v == null ? '–' : v.toLocaleString(lang === 'nl' ? 'nl-NL' : 'en-GB', { maximumFractionDigits: v < 10 ? 1 : 0 }) + '%';
  const size = b => b == null ? '' : (b / 2 ** 30).toLocaleString(lang === 'nl' ? 'nl-NL' : 'en-GB', { maximumFractionDigits: 0 }) + ' GB';
  const svg = (tag, attrs, ...kids) => {
    const n = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
    n.append(...kids); return n;
  };

  /** One measure over the last day. The number above it follows the pointer. */
  function day(label, now, points, key) {
    const W = 300, H = 56, list = points.filter(p => p[key] != null);
    const value = el('span', { class: 'value' }, percent(now)), time = el('span', { class: 'muted small' }, t('host.now'));
    const box = el('div', { class: 'day' }, el('div', { class: 'day-head' }, el('span', {}, label), value, time));
    if (list.length < 2) return box;
    const from = list[0].at, span = list.at(-1).at - from || 1;
    const x = p => (p.at - from) / span * W, y = p => H - 2 - Math.min(100, p[key]) / 100 * (H - 4);
    const line = list.map(p => `${x(p).toFixed(1)},${y(p).toFixed(1)}`).join(' ');
    const cross = svg('line', { class: 'cross', x1: -9, x2: -9, y1: 0, y2: H });
    const plot = svg('svg', { viewBox: `0 0 ${W} ${H}`, preserveAspectRatio: 'none', role: 'img', 'aria-label': `${label}: ${percent(now)}` },
      svg('line', { class: 'grid', x1: 0, x2: W, y1: 2, y2: 2 }), svg('line', { class: 'grid', x1: 0, x2: W, y1: H - 2, y2: H - 2 }),
      svg('polygon', { points: `0,${H - 2} ${line} ${W},${H - 2}` }), svg('polyline', { points: line }), cross);
    plot.addEventListener('pointermove', ev => {
      const r = plot.getBoundingClientRect(), want = from + (ev.clientX - r.left) / r.width * span;
      const p = list.reduce((a, b) => Math.abs(b.at - want) < Math.abs(a.at - want) ? b : a);
      cross.setAttribute('x1', x(p)); cross.setAttribute('x2', x(p));
      value.textContent = percent(p[key]); time.textContent = when(p.at * 1000);
    });
    plot.addEventListener('pointerleave', () => { cross.setAttribute('x1', -9); cross.setAttribute('x2', -9); value.textContent = percent(now); time.textContent = t('host.now'); });
    box.append(plot, el('div', { class: 'muted small ends' }, el('span', {}, when(from * 1000)), el('span', {}, t('host.scale'))));
    return box;
  }

  function problem(p) {
    const text = t('problem.' + p.key, { ...p, value: typeof p.value === 'number' ? percent(p.value) : p.value ?? '', at: p.at ? when(p.at * 1000) : '', times: p.count > 1 ? ` (${p.count}×)` : '' });
    return el('li', { class: p.level }, el('span', { 'aria-hidden': 'true' }, p.level === 'bad' ? '✕ ' : '! '), text);
  }
  const amount = days => days >= 1 ? t('host.days', { n: Math.floor(days) }) : t('host.today');

  function card(h, open) {
    const name = el('h3', {}, el('a', { href: `https://${h.address}:8006/`, target: '_blank', rel: 'noopener' }, h.node), ' ', el('span', { class: 'muted small' }, h.address));
    const off = el('button', { class: 'sec small', 'data-host': h.address, on: () => askUnlink(h) }, t('host.unlink'));
    if (h.error) {
      return el('article', { class: 'host' }, el('div', { class: 'host-head' }, name, off), el('p', { class: 'bad' }, '✕ ' + t('host.' + h.error)),
        h.error === 'refused' && el('button', { class: 'sec small', on: () => askLink(h.address) }, t('host.again')));
    }
    const vms = h.vms.filter(v => v.running), more = (key, label, ...kids) => el('details', { 'data-more': h.address + key, open: open.has(h.address + key) }, el('summary', {}, label), ...kids);
    return el('article', { class: 'host' },
      el('div', { class: 'host-head' }, name,
        el('span', { class: h.problems.length ? '' : 'good' }, h.problems.length ? '' : '✓ ' + t('host.fine')), el('span', { class: 'spacer' }),
        el('button', { class: 'small', disabled: running(), 'data-host': h.address, on: () => askVm(h.address) }, t('vm.new')), off),
      h.problems.length > 0 && el('ul', { class: 'problems' }, ...h.problems.slice(0, 8).map(problem)),
      h.problems.length > 8 && more('p', t('host.more', { n: h.problems.length - 8 }), el('ul', { class: 'problems' }, ...h.problems.slice(8).map(problem))),
      el('div', { class: 'days' }, day(t('host.cpu'), h.cpu, h.day, 'cpu'), day(t('host.memory'), h.memory, h.day, 'memory')),
      el('ul', { class: 'stores' }, ...h.storage.map(s => el('li', {}, s.name === '/' ? t('host.system') : s.name, ' ',
        el('b', { class: s.used >= 95 || !s.active ? 'bad' : s.used >= 85 ? 'warn' : '' }, s.active ? percent(s.used) : t('host.away')), el('span', { class: 'muted small' }, s.total ? ` ${t('host.of')} ${size(s.total)}` : '')))),
      el('p', { class: 'muted small' }, t('host.about', { cores: h.cores ?? '?', memory: size(h.memory_total), load: h.load?.[0] ?? '–', up: h.uptime == null ? '–' : amount(h.uptime / 86400), version: h.proxmox })),
      h.old && el('p', { class: 'warn small' }, t('host.old'), ' ', el('button', { class: 'sec small', on: () => askLink(h.address) }, t('host.again'))),
      vms.length > 0 && more('v', t('host.vms', { n: vms.length }), el('div', { class: 'scroll' }, el('table', {}, el('thead', {}, el('tr', {}, ...['vms.name', 'host.cpu', 'host.memory'].map(k => el('th', {}, t(k))))),
        el('tbody', {}, ...vms.map(v => el('tr', {}, el('td', {}, v.name), el('td', {}, `${percent(v.cpu)} ${t('host.of')} ${v.cores} ${t('vm.cores').toLowerCase()}`), el('td', {}, percent(v.memory)))))))),
      h.disks.length > 0 && more('d', t('host.disks', { n: h.disks.length }), el('ul', { class: 'plain' }, ...h.disks.map(d => el('li', {}, `${d.name} ${d.model || ''}: ${d.health}`, typeof d.left === 'number' ? `, ${t('host.life', { n: d.left })}` : '')))),
      h.journal.length > 0 && more('j', t('host.journal', { n: h.journal.length }), el('p', { class: 'muted small' }, t('host.journal_about')),
        el('ul', { class: 'plain changes' }, ...h.journal.slice(0, 60).map(e => el('li', {}, el('span', { class: 'muted small' }, `${when(e.at * 1000)} ${e.from} `), e.text, e.count > 1 ? ` (${e.count}×)` : '')))));
  }

  function render() {
    const box = at('hosts'), open = new Set([...box.querySelectorAll('details[open]')].map(d => d.dataset.more));
    if (!state.hosts) return fill(box, el('p', { class: 'muted' }, t('host.loading')));
    const cluster = state.hosts.find(h => h.cluster)?.cluster;
    fill(box,
      cluster && el('p', { class: 'muted small' }, t('host.cluster', { name: cluster })),
      !state.hosts.length && el('p', {}, t('host.none')),
      ...state.hosts.map(h => card(h, open)),
      el('div', { class: 'row' }, ...(state.unlinked || []).map(a => el('button', { on: () => askLink(a) }, t('host.link_one', { address: a }))),
        el('button', { class: 'sec', on: () => askLink('') }, t('host.link'))));
  }

  // --- linking -----------------------------------------------------------------------

  const dialog = at('host-ask'), form = at('host-form');
  let send = null;
  /** A question with the fields of this page; `send` gets the password of the user when needed. */
  function show(title, body, go, f) {
    at('host-title').textContent = title; at('host-body').replaceChildren(...body); at('host-go').textContent = go;
    at('host-error').textContent = ''; at('host-own').value = ''; at('host-own-label').hidden = state.fresh;
    send = f;
    if (!dialog.open) dialog.showModal();
    (dialog.querySelector('#host-body input:not([value]), #host-body select') || at('host-go')).focus();
  }
  const field = (label, input) => el('label', {}, el('span', {}, label), input);
  const input = (id, o = {}) => el('input', { id, required: true, autocomplete: 'off', ...o });

  function askLink(address) {
    show(t('host.link'), [el('p', {}, t('host.link_about')), field(t('host.address'), input('h-address', address ? { value: address } : {})),
      field(t('host.root'), input('h-root', { type: 'password', autocomplete: 'new-password' }))], t('host.link_go'),
    async password => {
      const root = at('h-root').value;
      const d = await api('link', { address: at('h-address').value.trim(), root, password });
      if (!d.missed.length) return true;
      show(t('host.partly'), [el('p', {}, t('host.partly_about')), el('ul', {}, ...d.missed.map(m => el('li', {}, `${m.node}: ${has('error.host-' + m.code) ? t('error.host-' + m.code) : m.code}`)))], t('close'), async () => true);
      poll();
      return false;
    });
  }
  function askUnlink(h) {
    show(t('host.unlink_ask', { name: h.node }), [el('p', {}, t('host.unlink_about'))], t('host.unlink'), async password => {
      const d = await api('unlink', { address: h.address, password });
      if (d.clean) return true;
      show(t('host.unlinked'), [el('p', {}, t('host.unclean', { name: h.node }))], t('close'), async () => true);
      poll();
      return false;
    });
  }

  // --- a new VM -------------------------------------------------------------------------

  async function askVm(host, role = 'scherm') {
    show(t('vm.new'), [el('p', { class: 'muted' }, t('vm.asking'))], t('vm.look'), null);
    at('host-go').disabled = true;
    let f;
    try { f = await api('facts', { host }); } catch (e) { return failed(e); } finally { at('host-go').disabled = false; }
    const others = state.hosts.filter(h => !h.error), node = a => state.hosts.find(h => h.address === a)?.node;
    const pick = (id, list, value) => { const s = el('select', { id }, ...list.map(([v, label]) => el('option', { value: v, selected: v === value }, label))); return s; };
    const roles = pick('v-role', Object.keys(f.sizes).map(r => [r, has('role.' + r) ? `${r}: ${t('role.' + r)}` : r]), role);
    const number = (id, min) => input(id, { type: 'number', min });
    const fields = [
      field(t('vm.host'), pick('v-host', others.map(h => [h.address, `${h.node} (${t('host.cpu')} ${percent(h.cpu)}, ${size(h.memory_free)} ${t('vm.free')})`]), host)),
      field(t('vm.role'), roles),
      el('div', { class: 'two' }, field(t('vms.name'), input('v-name', { pattern: '[a-z][a-z0-9\\-]*[a-z0-9]' })), field(t('vms.address'), input('v-address', { value: f.address }))),
      el('div', { class: 'three' }, field(t('vm.cores'), number('v-cores', 1)), field(t('vm.memory'), number('v-memory', 512)), field(t('vm.disk'), number('v-disk', 10))),
      el('div', { class: 'two' }, field(t('vm.storage'), pick('v-storage', f.storage.map(([n, free]) => [n, `${n} (${free} GB ${t('vm.free')})`]))), field(t('vm.bridge'), pick('v-bridge', f.bridge.map(b => [b, b])))),
    ];
    const suggest = () => {
      const r = roles.value;
      at('v-name').value = f.names[r];
      ['cores', 'memory', 'disk'].forEach((k, i) => { at('v-' + k).value = f.sizes[r][i]; });
    };
    const vm = () => ({ host: at('v-host').value, name: at('v-name').value.trim(), address: at('v-address').value.trim(), storage: at('v-storage').value, bridge: at('v-bridge').value,
      cores: +at('v-cores').value, memory: +at('v-memory').value, disk: +at('v-disk').value });
    show(t('vm.new'), fields, t('vm.look'), async () => {
      const v = vm(), plan = await api('plan', { vm: v });
      confirmVm(v, plan, node(v.host), roles.value === 'update');
      return false;
    });
    at('host-own-label').hidden = true;   // looking changes nothing
    suggest();
    roles.addEventListener('change', suggest);
    at('v-host').addEventListener('change', () => askVm(at('v-host').value, roles.value));
  }
  function confirmVm(v, plan, node, update) {
    const setup = el('input', { type: 'checkbox', id: 'v-setup' });
    setup.checked = !plan.incomplete;
    show(t('ask.create', { name: v.name }), [
      el('p', {}, t('vm.summary', { ...v, node, storage: plan.storage, bridge: plan.bridge, gateway: plan.gateway, dns: plan.dns })),
      plan.warnings.length > 0 && el('ul', { class: 'problems' }, ...plan.warnings.map(w => el('li', { class: 'warn' }, '! ' + w))),
      el('label', { class: 'check' }, setup, ' ', t(update ? 'mirror.setup' : 'vm.setup')),
      el('p', { class: 'muted small' }, plan.incomplete ? t('vm.incomplete', { why: plan.incomplete }) : t(update ? 'mirror.make_text' : 'ask.create_text')),
    ].filter(Boolean), t('vm.make'), async password => {
      await api('start', { action: 'create', vm: v, setup: setup.checked, password });
      setTimeout(() => at('job').scrollIntoView({ block: 'center' }), 600);
      return true;
    });
  }

  function failed(e) {
    if (e.message === 'session') { dialog.close(); return showLogin(); }
    if (e.message === 'password') { at('host-own-label').hidden = false; at('host-own').focus(); return; }
    const own = e.data?.detail && ['plan', 'host-failed'].includes(e.message);
    at('host-error').textContent = e.message === 'wrong' ? t('error.wrong_password') : own ? e.data.detail : reason(e);
  }
  form.addEventListener('submit', async ev => {
    ev.preventDefault();
    if (!send) return;
    at('host-go').disabled = true; at('host-error').textContent = '';
    try {
      if (await send(at('host-own').value || undefined)) { dialog.close(); at('host-body').replaceChildren(); poll(); }
    } catch (e) { failed(e); } finally { at('host-go').disabled = false; at('host-own').value = ''; }
  });
  at('host-cancel').addEventListener('click', () => { dialog.close(); at('host-body').replaceChildren(); });
  return { render, close: () => dialog.close(), show, field, input, askVm };
})();
