// The page of the management VM. The server decides what may be done (skipper_manage.py);
// this only shows and asks. Text from the server is always set as text, never as HTML.
'use strict';
const $ = s => document.querySelector(s);
const stored = (k, v) => { try { return v === undefined ? localStorage.getItem(k) : localStorage.setItem(k, v); } catch { return null; } };
let lang = stored('lang') || (navigator.language.startsWith('nl') ? 'nl' : 'en');
if (!TEXTS[lang]) lang = 'en';
const has = k => k in TEXTS[lang];
const t = (k, p = {}) => (TEXTS[lang][k] ?? k).replace(/\{(\w+)\}/g, (_, x) => p[x] ?? '');
const when = iso => { const d = new Date(iso); return isNaN(d) ? '' : d.toLocaleString(lang === 'nl' ? 'nl-NL' : 'en-GB', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }); };

function el(tag, attrs = {}, ...kids) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === 'on') n.addEventListener('click', v);
    else if (v === true) n.setAttribute(k, '');
    else if (v !== undefined && v !== false && v !== null) n.setAttribute(k, v);
  }
  n.append(...kids.filter(x => x !== null && x !== undefined && x !== false));
  return n;
}
/** Replaces the content only when it changed, so that focus, selection and scroll stay. */
function fill(box, ...kids) {
  const next = el('div', {}, ...kids);
  const key = next.innerHTML;
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.replaceChildren(...next.childNodes);
}

async function api(path, body) {
  let r;
  try {
    r = await fetch('/api/' + path, body === undefined ? { cache: 'no-store' }
      : { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Skipper': '1' }, body: JSON.stringify(body) });
  } catch { throw Object.assign(new Error('restarting'), { offline: true }); }
  const d = await r.json().catch(() => ({}));
  if (!r.ok) throw Object.assign(new Error(d.error || r.status), { status: r.status, data: d, offline: r.status === 503 });
  return d;
}
const reason = e => e.message === 'locked' ? t('error.locked', { minutes: Math.ceil((e.data.seconds || 300) / 60) })
  : has('error.' + e.message) ? t('error.' + e.message) : t('error.other', { error: e.message });

let state = null, looking = false, timer = 0, page = null;
let log = { job: null, next: 0, text: '' };

// --- logging in ---------------------------------------------------------------------

function showLogin() {
  state = null;
  $('#main').hidden = true; $('#logout').hidden = true; $('#who').textContent = '';
  if ($('#ask').open) $('#ask').close();
  HOSTS.close();
  if ($('#login').hidden) { $('#login').hidden = false; $('#user').focus(); }
}
$('#login').addEventListener('submit', async ev => {
  ev.preventDefault();
  $('#login-error').textContent = '';
  try {
    await api('login', { user: $('#user').value.trim(), password: $('#password').value });
    $('#login').hidden = true;
    poll();
  } catch (e) { $('#login-error').textContent = reason(e); }
  $('#password').value = '';
});
$('#logout').addEventListener('click', async () => { await api('logout', {}).catch(() => {}); showLogin(); });

// --- keeping up -----------------------------------------------------------------------

const running = () => !!state?.job && !('exit' in state.job);
let round = 0;
async function poll() {
  clearTimeout(timer);
  const mine = ++round;
  try {
    const s = await api('state');
    if (mine !== round) return;
    // An update of this machine also brings a new page.
    page ??= s.page;
    if (s.page !== page && !document.querySelector('dialog[open]')) return location.reload();
    state = s;
    $('#offline').hidden = true;
    await readLog();
  } catch (e) {
    if (mine !== round) return;
    if (e.status === 401) return showLogin();
    $('#offline').hidden = !e.offline || !state;
    if (!e.offline) console.error(e);
  }
  if (state) render();
  timer = setTimeout(poll, running() || !state?.vms ? 2000 : 10000);
}
async function readLog() {
  const job = state.job;
  if (!job) return;
  if (log.job !== job.id) log = { job: job.id, next: 0, text: '' };
  for (;;) {
    const d = await api(`log?job=${job.id}&from=${log.next}`);
    log.next = d.next; log.text = (log.text + d.text).slice(-400000);
    if (d.text.length < 150000) return;
  }
}

// --- showing -----------------------------------------------------------------------------

function render() {
  $('#login').hidden = true; $('#main').hidden = false; $('#logout').hidden = false;
  $('#who').textContent = state.user;
  renderUpdate(); renderJob(); renderVms(); HOSTS.render(); MIRROR.render(); renderCare(); renderHistory();
}
const go = (label, action, o = {}) => el('button', { class: o.cls, disabled: running(), 'data-commit': o.commit, on: () => ask(action, o) }, label);

/** Text of a changelog entry: `code` stays recognisable, links become their text. */
function plain(text) {
  return text.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/\*\*/g, '').split('`').map((x, i) => i % 2 ? el('code', {}, x) : x);
}
function updateState() {
  const s = state.source || {}, v = state.vms || {};
  const old = (v.vms || []).filter(x => x.version && v.newest && x.version !== v.newest).map(x => x.name);
  if (s.behind > 0) return { kind: 'new', old };
  // Fetched, but the last build failed or was interrupted. A version ends with its commit.
  if (s.build && v.vms && !(v.newest || '').endsWith('g' + s.build)) return { kind: 'unbuilt', old };
  if (old.length) return { kind: 'waiting', old };
  return { kind: s.commit && v.vms ? 'none' : 'unknown', old };
}
function renderUpdate() {
  const s = state.source || {}, { kind, old } = updateState(), p = { origin: s.origin || '' };
  const list = s.changes || [], open = $('#update details')?.open ?? true;
  fill($('#update'),
    el('h2', {}, t('update.title')),
    el('p', { class: 'lead' + (kind === 'none' ? ' good' : '') }, t('update.' + kind)),
    kind === 'new' && el('p', { class: 'muted' }, t('update.from', { ...p, date: when(s.date) })),
    kind === 'waiting' && el('p', {}, t('update.not_on', { names: old.join(', ') })),
    kind === 'new' && (list.length
      ? el('details', { open }, el('summary', {}, t('update.changes', { n: list.length })), el('ul', { class: 'changes' }, ...list.map(c => el('li', {}, ...plain(c.text)))))
      : el('p', {}, t('update.no_changes'))),
    s.error && el('p', { class: ['no-connection', 'old-mirror'].includes(s.error) ? 'warn' : 'bad' }, t('update.' + s.error, { ...p, mirrored: s.mirrored ? when(s.mirrored) : t('update.never') }), s.error === 'git' ? ' ' + (s.message || '') : ''),
    s.origin && el('p', { class: 'muted small' }, t('update.checked', { ...p, date: s.checked ? when(s.checked) : t('update.never') })),
    el('div', { class: 'row' },
      (kind === 'new' || kind === 'unbuilt') && go(t('update.all'), 'update', { commit: s.commit }),
      (kind === 'new' || kind === 'unbuilt') && go(t('update.prepare'), 'prepare', { commit: s.commit, cls: 'sec' }),
      kind === 'waiting' && go(t('update.rollout'), 'rollout'),
      el('button', { class: 'sec', disabled: looking || running(), on: look }, t(looking ? 'update.looking' : 'update.look'))));
}
async function look() {
  looking = true; renderUpdate();
  try { await api('check', {}); } catch (e) { if (e.status === 401) return showLogin(); }
  finally { looking = false; }
  poll();
}

/** Without the colours and links of a terminal, and of a line that rewrites itself only the last version. */
const readable = x => x.replace(/\x1b\[[0-9;]*m|\x1b\]8;.*?(\x1b\\|\x07)/g, '').split('\n').map(l => l.replace(/\r+$/, '').split('\r').pop()).join('\n');
function renderJob() {
  const job = state.job, box = $('#job');
  box.hidden = !job;
  if (!job) return;
  const kind = running() ? 'running' : job.exit === 0 ? 'ok' : job.solved ? 'solved' : job.exit === -1 ? 'stopped' : 'failed';
  const shown = job.id + lang + (kind === 'solved');
  if (box.dataset.job !== shown) {
    box.dataset.job = shown;
    const pre = el('pre', { tabindex: '0', 'aria-label': t('job.log') });
    box.replaceChildren(el('div', { id: 'job-head' }), el('details', { open: running() || kind === 'failed' }, el('summary', {}, t('job.log')), pre));
  }
  const names = job.names?.length ? ' ' + job.names.join(', ') : '';
  fill($('#job-head'),
    el('p', { class: 'lead ' + ({ ok: 'good', failed: 'bad', stopped: 'bad' }[kind] || ''), role: 'status' }, t('job.' + kind, { action: t('action.' + job.action) + names })),
    el('p', { class: 'muted small' }, t('job.by', { by: job.by, at: when(job.at) }), kind === 'running' ? ' ' + t('job.stay') : ''),
    kind === 'failed' && el('p', {}, t('job.see_log')),
    kind === 'solved' && el('p', {}, t('job.solved_by', { action: t('action.' + job.solved.action), by: job.solved.by, at: when(job.solved.at) })),
    kind !== 'running' && el('div', { class: 'row' }, el('button', { class: 'sec small', on: closeJob }, t('job.close'))),
    job.steps.length > 1 && el('ol', { class: 'steps' }, ...job.steps.map((s, i) => {
      const done = i < job.step || (i === job.step && kind === 'ok'), here = i === job.step && !done;
      return el('li', { class: done ? 'good' : here ? (kind === 'running' ? '' : 'bad') : 'muted' }, `${done ? '✓' : here ? (kind === 'running' ? '●' : '✕') : '○'} ${t('step.' + s)}`);
    })));
  const pre = box.querySelector('pre'), text = readable(log.text);
  if (pre.textContent !== text) {
    const bottom = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 40;
    pre.textContent = text;
    if (bottom) pre.scrollTop = pre.scrollHeight;
  }
}

async function closeJob() {
  try { await api('close', { job: state.job.id }); } catch (e) { if (e.status === 401) return showLogin(); }
  poll();
}

function renderVms() {
  const v = state.vms, box = $('#vms');
  if (!v) return fill(box, el('p', { class: 'muted' }, t('vms.loading')));
  if (v.error !== undefined) return fill(box, el('p', { class: 'bad' }, t('vms.failed') + ' ' + v.error));
  if (!v.vms.length) return fill(box, el('p', {}, t('vms.none')));
  const waiting = v.vms.filter(x => x.reboot && !x.single_database).map(x => x.name);
  const row = x => el('tr', {},
    el('td', { class: 'nw' }, ['plc', 'hmi', 'ide'].includes(x.role) && x.state !== 'problem'
      ? el('a', { href: `https://${x.address}:8443/`, target: '_blank', rel: 'noopener' }, x.name) : el('b', {}, x.name)),
    el('td', {}, x.role), el('td', { class: 'nw' }, x.address),
    el('td', {}, el('span', { class: x.state === 'problem' ? 'bad' : x.state === 'ok' || x.state === 'active' ? 'good' : '' }, x.state === 'problem' ? x.text : t('state.' + x.state)),
      x.reboot && el('span', { class: 'warn' }, ', ' + t('vms.reboot')),
      x.connections && el('div', { class: 'small ' + (x.connections[0] >= x.connections[1] * .8 ? 'warn' : 'muted') },
        t('vms.connections', { used: x.connections[0], max: x.connections[1], free: Math.max(0, x.connections[1] - x.connections[0]) }))),
    el('td', { class: 'nw' }, x.version || '', x.version && v.newest && x.version !== v.newest && el('span', { class: 'warn' }, ` (${t('vms.old')})`)),
    el('td', { class: 'act' },
      x.reboot && go(t('vms.restart'), 'restart', { names: [x.name], database: x.single_database, cls: 'sec small' }),
      x.state === 'active' && go(t('vms.switch'), 'switch', { names: [x.pair], cls: 'sec small' }),
      go(t('vms.ubuntu'), 'os-update', { names: [x.name], database: x.single_database, cls: 'sec small' })));
  fill(box, el('table', {}, el('thead', {}, el('tr', {}, ...['name', 'role', 'address', 'state', 'version'].map(k => el('th', {}, t('vms.' + k))), el('th', {}))),
    el('tbody', {}, ...v.vms.map(row))),
  waiting.length > 1 && el('div', { class: 'row' }, go(t('vms.restart_all', { names: waiting.join(', ') }), 'restart', { cls: 'sec' })),
  state.own?.reboot && el('div', { class: 'row' }, el('span', { class: 'warn' }, t('vms.own', { name: state.own.name })), go(t('vms.restart'), 'restart-self', { cls: 'sec small' })),
  !v.encrypted && v.vms.some(x => x.version) && el('p', { class: 'warn small' }, t('vms.plain')));
}

function renderCare() {
  // The name of a backup is its time: 2026-12-23_023000
  const m = /^(\d{4}-\d\d-\d\d)_(\d\d)(\d\d)(\d\d)$/.exec(state.backup || '');
  const task = (k, action, p) => el('div', { class: 'task' }, el('div', {}, el('b', {}, t('care.' + k)), el('p', { class: 'muted small' }, t(`care.${k}_about`, p))), go(t('go.' + k), action, { cls: 'sec' }));
  fill($('#care'),
    task('ubuntu', 'os-update'),
    task('backup', 'backup', { date: m ? when(`${m[1]}T${m[2]}:${m[3]}:${m[4]}`) : t('care.backup_none') }),
    task('apply', 'apply'),
    (state.vms?.vms || []).some(x => x.role === 'plc-sim') && task('demo', 'demo'),
    el('p', { class: 'muted small task' }, t('care.terminal')));
}

function renderHistory() {
  if (!state.history.length) return fill($('#history'), el('p', { class: 'muted' }, t('history.none')));
  const result = h => 'ok' in h ? (h.ok ? ['good', 'ok'] : ['bad', 'failed']) : running() && h.id === state.job.id ? ['', 'running'] : ['warn', 'open'];
  fill($('#history'), el('table', {},
    el('thead', {}, el('tr', {}, ...['at', 'by', 'what', 'result'].map(k => el('th', {}, t('history.' + k))))),
    el('tbody', {}, ...state.history.map(h => {
      const [cls, key] = result(h);
      return el('tr', {}, el('td', { class: 'nw' }, when(h.at)),
        el('td', {}, h.by === '?' ? t('history.unknown') : h.where === 'timer' ? t('history.timer') : h.by, h.where !== 'timer' && el('span', { class: 'muted small' }, ` (${t('history.' + h.where, { address: h.address })})`)),
        el('td', {}, has('action.' + h.action) ? t('action.' + h.action) : h.action, h.detail ? ' ' + h.detail : ''),
        el('td', { class: cls }, t('history.' + key)));
    }))));
}

// --- asking before doing ------------------------------------------------------------------

let asked = null;
function ask(action, o = {}) {
  const name = o.names?.[0], one = ['os-update', 'restart'].includes(action) && name;
  asked = { action, names: o.names || [], commit: o.commit };
  const key = one ? `ask.${action}_one` : 'ask.' + action;
  $('#ask-title').textContent = t(key, { name });
  $('#ask-text').replaceChildren(el('p', {}, t(o.database ? `ask.${action}_database_text` : key + '_text', { name })));
  $('#ask-go').textContent = t(one && action === 'os-update' ? 'vms.ubuntu' : 'action.' + action);
  $('#ask-error').textContent = ''; $('#ask-password').value = '';
  $('#ask-password-label').hidden = state.fresh;
  $('#ask').showModal();
  (state.fresh ? $('#ask-go') : $('#ask-password')).focus();
}
$('#ask-cancel').addEventListener('click', () => $('#ask').close());
$('#ask-form').addEventListener('submit', async ev => {
  ev.preventDefault();
  $('#ask-go').disabled = true; $('#ask-error').textContent = '';
  try {
    await api('start', { ...asked, password: $('#ask-password').value || undefined });
    $('#ask').close();
    poll();
    $('#job').scrollIntoView({ block: 'center' });
  } catch (e) {
    if (e.message === 'session') return showLogin();
    if (e.message === 'password') { $('#ask-password-label').hidden = false; $('#ask-password').focus(); } else {
      $('#ask-error').textContent = e.message === 'wrong' ? t('error.wrong_password') : reason(e);
      if (e.message === 'stale') poll();
    }
  } finally { $('#ask-go').disabled = false; $('#ask-password').value = ''; }
});

// --- language ----------------------------------------------------------------------------

function speak() {
  document.documentElement.lang = lang;
  document.title = t('title');
  for (const n of document.querySelectorAll('[data-t]')) n.textContent = t(n.dataset.t);
  $('#lang').value = lang;
  if (state) render();
}
$('#lang').addEventListener('change', () => { lang = $('#lang').value; stored('lang', lang); speak(); });
speak();
poll();
