// OPC UA, see devices.js. Testing a connection and picking tags is in eng-opcua.js.
(() => {
  'use strict';
  const t = (key, args) => I18n.t('devices.opcua.' + key, args);
  const TYPE = /^(BOOL|BYTE|WORD|DWORD|INT|DINT|REAL|CHAR|STRING(\[\d+\])?|S5TIME|TIME|DATE|TIME_OF_DAY|TOD|DATE_AND_TIME|DT)$/i;
  const split = text => {
    const s = String(text ?? '').trim(), at = s.lastIndexOf(':');
    return at > 0 && TYPE.test(s.slice(at + 1)) ? [s.slice(0, at).trim(), s.slice(at + 1)] : [s, ''];
  };
  // Same rules as OpcUaAddress::new on the server.
  const COMPLETE = /^("[^"]+".*|(nsu?=[^;]*;)?[isgb]=.+)$/;
  SkipperDevices.add({
    kind: 'opcua',
    label: () => t('label'),
    defaults: { address: '', security: 'encrypt' },
    fields: (d, { field, esc }) => `
      ${field(t('address'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="192.168.0.10">`, t('address_hint'))}
      ${field(t('security'), `<select id="f-ua-security">${['encrypt', 'sign', 'none'].map(s => `<option value="${s}" ${s === (d.security || 'encrypt') ? 'selected' : ''}>${esc(t('level.' + s))}</option>`).join('')}</select>`, t('security_hint'))}
      ${field(t('user'), `<input id="f-ua-user" autocomplete="off" value="${esc(d.user || '')}" placeholder="${esc(t('user_none'))}">`)}
      ${field(t('password'), `<input id="f-ua-password" type="password" autocomplete="new-password" placeholder="${d.password ? '••••••••' : ''}">`, t('password_hint'))}
      ${field(t('certificate'), `<input id="f-ua-certificate" type="hidden" value="${esc(d.server_certificate || '')}"><code id="ua-certificate" style="overflow-wrap:anywhere">${esc(d.server_certificate || t('certificate_none'))}</code>`)}
      ${field('', `<button type="button" class="btn small sec" data-ua="test">${esc(t('test'))}</button> <button type="button" class="btn small sec" data-ua="browse">${esc(t('browse'))}</button> <a class="btn small sec" style="text-decoration:none" href="/api/eng/opcua/certificate" download>${esc(t('own_certificate'))}</a>`, t('own_certificate_hint'))}
      <div id="ua-result" style="grid-column:1/-1"></div>`,
    // Settings that are not used stay away, as the server stores them. An empty password
    // field leaves the stored password as it is.
    read: v => {
      const user = v('#f-ua-user').trim() || undefined, password = v('#f-ua-password');
      return {
        address: v('#f-address').trim(), security: v('#f-ua-security'), user,
        ...(!user ? { password: undefined } : password ? { password } : {}),
        server_certificate: v('#f-ua-certificate') || undefined,
      };
    },
    isAddress: text => /^("|nsu?=|[isgb]=)/.test(text),
    canon: text => { const a = split(text)[0]; return COMPLETE.test(a) ? a : ''; },
    split,
  });
})();
