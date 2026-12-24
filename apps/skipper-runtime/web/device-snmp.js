// Switches, UPSes and other devices read over SNMP, see devices.js. Looking into a device
// and picking tags is in eng-snmp.js. The addresses are explained in docs/snmp.md; the
// server (skipper-snmp, address.rs) has the last word on them.
(() => {
  'use strict';
  const t = key => I18n.t('devices.snmp.' + key);
  const TYPE = /^(BOOL|BYTE|WORD|DWORD|INT|DINT|REAL|STRING(\[\d+\])?|TIME)$/i;
  // The same as `tidy` on the server.
  const tidy = s => 'snmp:' + s.replace(/\s/g, '').slice(5).replace(/^\.+/, '');
  const split = text => {
    const s = String(text ?? '').trim(), at = s.lastIndexOf(':');
    return at > 4 && TYPE.test(s.slice(at + 1).trim()) ? [tidy(s.slice(0, at)), s.slice(at + 1).trim().toUpperCase()] : [tidy(s), ''];
  };
  const FULL = /^snmp:(\d+(\.\d+)+|[a-zA-Z]+(\.\d+)+)(\((rate|(rate)?\*-?\d+(\.\d+)?(e-?\d+)?|=-?\d+)\))?$/i;
  const options = (list, now) => list.map(([v, label]) => `<option value="${v}" ${v === now ? 'selected' : ''}>${label}</option>`).join('');
  // Numbers with what the server uses when the field is empty.
  const NUMBERS = { health_s: [10, 2, 3600], timeout_ms: [2000, 100, 30000] };
  const number = (d, k) => { const [def, min, max] = NUMBERS[k]; return `<input id="f-sn-${k}" type="number" class="num" min="${min}" max="${max}" value="${d[k] ?? def}">`; };
  const secret = (id, stored) => `<input id="${id}" type="password" autocomplete="new-password" placeholder="${stored ? '••••••••' : ''}">`;

  SkipperDevices.add({
    kind: 'snmp',
    label: () => t('label'),
    defaults: { address: '', version: '2c', login: 'sha256', privacy: 'aes128', role: 'auto', health_s: 10, timeout_ms: 2000 },
    fields: (d, { field, esc }) => {
      const v3 = d.version === '3';
      return `
      ${field(I18n.t('eng.f.ip'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="192.168.0.40">`, t('address_hint'))}
      ${field(t('role'), `<select id="f-sn-role">${options(['auto', 'switch', 'ups', 'other'].map(r => [r, esc(t('role_' + r))]), d.role || 'auto')}</select>`, t('role_hint'))}
      ${field(t('version'), `<select id="f-sn-version">${options([['1', '1'], ['2c', '2c'], ['3', esc(t('version_3'))]], d.version || '2c')}</select>`, t('version_hint'))}
      <div data-sn="old" style="display:${v3 ? 'none' : 'contents'}">${field(t('community'), secret('f-sn-community', d.community), t('community_hint'))}</div>
      <div data-sn="3" style="display:${v3 ? 'contents' : 'none'}">
        ${field(t('user'), `<input id="f-sn-user" autocomplete="off" value="${esc(d.user || '')}">`)}
        ${field(t('login'), `<select id="f-sn-login">${options([['sha256', 'SHA-256'], ['sha512', 'SHA-512'], ['sha1', 'SHA-1'], ['md5', 'MD5']], d.login || 'sha256')}</select>`, t('login_hint'))}
        ${field(t('password'), secret('f-sn-password', d.password), t('password_hint'))}
        ${field(t('privacy'), `<select id="f-sn-privacy">${options([['aes128', 'AES-128'], ['aes256', 'AES-256'], ['des', 'DES'], ['none', esc(t('privacy_none'))]], d.privacy || 'aes128')}</select>`)}
        ${field(t('privacy_password'), secret('f-sn-privacy_password', d.privacy_password), t('password_hint'))}
      </div>
      ${field(t('ports'), `<input id="f-sn-ports" value="${esc(d.ports || '')}" placeholder="1, 2, 24">`, t('ports_hint'))}
      ${field(t('health'), number(d, 'health_s'), t('health_hint'))}
      ${field(t('timeout'), number(d, 'timeout_ms'), t('timeout_hint'))}
      ${field('', `<button type="button" class="btn small sec" id="sn-read">${esc(t('read'))}</button> <button type="button" class="btn small sec" id="sn-pick">${esc(t('pick'))}</button>`, t('read_hint'))}`;
    },
    // An empty password field leaves the stored password as it is; what the version does
    // not use is removed by the server.
    read: v => {
      const out = {
        address: v('#f-address').trim(), version: v('#f-sn-version'), user: v('#f-sn-user').trim(), login: v('#f-sn-login'),
        privacy: v('#f-sn-privacy'), role: v('#f-sn-role'), ports: v('#f-sn-ports').trim(),
      };
      for (const k of ['community', 'password', 'privacy_password']) if (v('#f-sn-' + k)) out[k] = v('#f-sn-' + k);
      for (const [k, [def, min, max]] of Object.entries(NUMBERS)) {
        const s = v('#f-sn-' + k), n = Math.round(+s);
        out[k] = s === '' || !Number.isFinite(n) ? def : Math.min(max, Math.max(min, n));
      }
      return out;
    },
    isAddress: text => /^snmp:/i.test(text),
    canon: text => { const a = split(text)[0]; return FULL.test(a) ? a : ''; },
    split,
  });

  globalThis.document?.addEventListener('change', ev => {
    if (ev.target.id !== 'f-sn-version') return;
    for (const el of document.querySelectorAll('[data-sn]')) el.style.display = (el.dataset.sn === '3') === (ev.target.value === '3') ? 'contents' : 'none';
  });
})();
