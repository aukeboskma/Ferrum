// Other software over REST and SQL, see devices.js. Trying a request and picking values is
// in eng-fetch.js. The addresses are explained in docs/rest-sql.md; the server
// (skipper-model, fetch.rs) has the last word on them.
(() => {
  'use strict';
  const t = (key, args) => I18n.t('devices.fetch.' + key, args);
  const TYPE = /^(BOOL|BYTE|WORD|DWORD|INT|DINT|REAL|CHAR|STRING(\[\d+\])?|S5TIME|TIME|DATE|TIME_OF_DAY|TOD|DATE_AND_TIME|DT)$/i;
  const split = text => {
    const s = String(text ?? '').trim(), at = s.lastIndexOf(':');
    return at > s.indexOf(':') && TYPE.test(s.slice(at + 1)) ? [s.slice(0, at).trim(), s.slice(at + 1)] : [s, ''];
  };
  const canon = text => {
    const m = /^(rest|sql):\s*([\p{L}\p{N}_-]+)\s*(?:@\s*([^#]+?)\s*)?(?:#\s*(.*))?$/iu.exec(split(text)[0]);
    return m ? `${m[1].toLowerCase()}:${m[2]}${m[3] ? '@' + m[3] : ''}${m[4] ? '#' + m[4].trim() : ''}` : '';
  };
  const select = (id, now, list, label) => `<select id="${id}">${list.map(k => `<option value="${k}" ${k === now ? 'selected' : ''}>${label(k)}</option>`).join('')}</select>`;

  const row = (r, sql, esc) => `<tr data-request>
      <td style="vertical-align:top;width:170px"><input data-f="name" value="${esc(r.name || '')}" placeholder="${sql ? 'order' : 'stock'}"></td>
      <td><textarea data-f="text" rows="${sql ? 4 : 1}" spellcheck="false" style="width:100%;font-family:var(--mono);resize:vertical" placeholder="${sql ? 'SELECT line, product FROM orders' : '/stock?site=1'}">${esc(r.text || '')}</textarea>${sql ? window.SkipperRun?.fields(r) ?? '' : ''}</td>
      <td style="vertical-align:top;white-space:nowrap"><button type="button" class="btn small sec" data-fetch="try">${esc(t('try'))}</button> <button type="button" class="btn small danger" data-fetch="remove">✕</button></td></tr>`;

  const requests = (d, sql, esc) => `<div style="grid-column:1/-1;margin-top:8px"><h3 style="margin:0 0 4px">${esc(t('requests'))} <button type="button" class="btn small sec" data-fetch="add">${esc(t('request_add'))}</button></h3>
      <p class="muted" style="margin:0 0 6px">${esc(sql ? t('requests_sql') : t('requests_rest'))}</p>
      <table style="width:100%"><thead><tr><th>${esc(t('request_name'))}</th><th>${esc(sql ? t('request_sql') : t('request_rest'))}</th><th></th></tr></thead>
        <tbody id="f-ft-requests" data-sql="${sql ? 1 : ''}">${(d.requests || []).map(r => row(r, sql, esc)).join('')}</tbody></table></div>`;

  const password = (d, { field, esc }) => field(d.kind === 'rest' && d.auth !== 'basic' ? t('key') : t('password'),
    `<input id="f-ft-password" type="password" autocomplete="new-password" placeholder="${d.password ? '••••••••' : ''}">`, t('password_hint'));
  const security = (d, list, { field, esc }) => field(t('tls'), select('f-ft-tls', d.tls || 'verify', list, k => esc(t('tls_' + k))), t('tls_hint'))
    + ((d.tls || 'verify') === 'verify' ? field(t('ca'), `<textarea id="f-ft-ca" rows="2" spellcheck="false" style="width:100%;font-family:var(--mono);font-size:12px" placeholder="-----BEGIN CERTIFICATE-----">${esc(d.ca_pem || '')}</textarea>`, t('ca_hint')) : '');
  const timeout = (d, { field }) => field(t('timeout'), `<input id="f-ft-timeout" type="number" class="num" min="0.1" max="300" step="any" value="${(d.timeout_ms ?? 10000) / 1000}">`);

  // Settings that are not used stay away, as the server stores them. An empty password field
  // leaves the stored password as it is.
  const common = (v, login) => {
    const typed = login && document.querySelector('#f-ft-password')?.value, s = +v('#f-ft-timeout');
    return {
      address: v('#f-address').trim(), tls: v('#f-ft-tls'),
      ca_pem: document.querySelector('#f-ft-ca')?.value.trim() || undefined,
      timeout_ms: s > 0 ? Math.round(Math.min(300, Math.max(0.1, s)) * 1000) : 10000,
      ...(!login ? { password: undefined } : typed ? { password: typed } : {}),
      requests: [...document.querySelectorAll('#f-ft-requests > tr')].map(tr => ({
        name: tr.querySelector('[data-f=name]').value.trim(), text: tr.querySelector('[data-f=text]').value.trim(),
        ...window.SkipperRun?.read(tr),
      })).filter(r => r.name || r.text),
    };
  };
  const scan_groups = { default: 60000 };

  SkipperDevices.add({
    kind: 'rest', scan_groups, requestRow: row,
    label: () => t('rest'),
    defaults: { address: '', auth: 'none', tls: 'verify', timeout_ms: 10000, requests: [] },
    fields: (d, ui) => {
      const { field, esc } = ui, auth = d.auth || 'none';
      return `
      ${field(t('address'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="https://server/api">`, t('address_rest'))}
      ${field(t('auth'), select('f-ft-auth', auth, ['none', 'basic', 'bearer', 'header'], k => esc(t('auth_' + k))))}
      ${['basic', 'header'].includes(auth) ? field(auth === 'basic' ? t('user') : t('header'), `<input id="f-ft-user" autocomplete="off" value="${esc(d.user || '')}" ${auth === 'header' ? 'placeholder="X-Api-Key"' : ''}>`) : ''}
      ${auth !== 'none' ? password(d, ui) : ''}
      ${security(d, ['verify', 'unchecked'], ui)}
      ${timeout(d, ui)}
      ${requests(d, false, esc)}`;
    },
    read: v => {
      const auth = v('#f-ft-auth');
      return { ...common(v, auth !== 'none'), auth, user: document.querySelector('#f-ft-user')?.value.trim() || undefined };
    },
    isAddress: text => /^rest:/i.test(text), canon, split,
  });

  SkipperDevices.add({
    kind: 'sql', scan_groups, requestRow: row,
    label: () => t('sql'),
    defaults: { server: 'sql_server', address: '', database: '', user: '', tls: 'verify', timeout_ms: 10000, requests: [] },
    fields: (d, ui) => {
      const { field, esc } = ui;
      return `
      ${field(t('server'), select('f-ft-server', d.server || 'sql_server', ['sql_server', 'postgres'], k => k === 'postgres' ? 'PostgreSQL' : 'Microsoft SQL Server'))}
      ${field(t('address'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="192.168.0.30">`, t('address_sql'))}
      ${field(t('database'), `<input id="f-ft-database" value="${esc(d.database || '')}">`)}
      ${field(t('user'), `<input id="f-ft-user" autocomplete="off" value="${esc(d.user || '')}">`, t('user_sql'))}
      ${password(d, ui)}
      ${security(d, ['verify', 'unchecked', 'off'], ui)}
      ${timeout(d, ui)}
      ${requests(d, true, esc)}`;
    },
    read: v => ({ ...common(v, true), server: v('#f-ft-server'), database: v('#f-ft-database').trim(), user: v('#f-ft-user').trim() }),
    isAddress: text => /^sql:/i.test(text), canon, split,
  });
})();
