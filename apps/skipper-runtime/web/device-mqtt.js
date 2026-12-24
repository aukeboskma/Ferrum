// Values received over MQTT, see devices.js. Listening to a broker and picking tags is in
// eng-mqtt.js. The addresses are explained in docs/mqtt-receive.md.
(() => {
  'use strict';
  const t = key => I18n.t('devices.mqtt.' + key);
  const TYPE = /^(BOOL|BYTE|WORD|DWORD|INT|DINT|REAL|CHAR|STRING(\[\d+\])?|S5TIME|TIME|DATE|TIME_OF_DAY|TOD|DATE_AND_TIME|DT)$/i;
  const tidy = s => 'mqtt:' + s.slice(5).trim();
  const split = text => {
    const s = String(text ?? '').trim(), at = s.lastIndexOf(':');
    return at > 4 && TYPE.test(s.slice(at + 1).trim()) ? [tidy(s.slice(0, at)), s.slice(at + 1).trim().toUpperCase()] : [tidy(s), ''];
  };
  SkipperDevices.add({
    kind: 'mqtt',
    label: () => t('label'),
    noScan: true,
    defaults: { address: '', tls: true, silence_s: 0 },
    fields: (d, { field, esc }) => `
      ${field(t('address'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="192.168.0.30">`, t('address_hint'))}
      ${field(t('tls'), `<select id="f-mq-tls">${[true, false].map(on => `<option value="${on}" ${on === (d.tls ?? true) ? 'selected' : ''}>${esc(t(on ? 'yes' : 'no'))}</option>`).join('')}</select>`, t('tls_hint'))}
      ${field(t('ca'), `<textarea id="f-mq-ca" rows="3" spellcheck="false" placeholder="-----BEGIN CERTIFICATE-----">${esc(d.ca || '')}</textarea>`, t('ca_hint'))}
      ${field(t('user'), `<input id="f-mq-user" autocomplete="off" value="${esc(d.user || '')}" placeholder="${esc(t('user_none'))}">`)}
      ${field(t('password'), `<input id="f-mq-password" type="password" autocomplete="new-password" placeholder="${d.password ? '••••••••' : ''}">`, t('password_hint'))}
      ${field(t('silence'), `<input id="f-mq-silence" type="number" class="num" min="0" value="${d.silence_s ?? 0}">`, t('silence_hint'))}
      ${field('', `<button type="button" class="btn small sec" id="mq-pick">${esc(t('pick'))}</button>`, t('pick_hint'))}`,
    // Settings that are not used stay away, as the server stores them. An empty password
    // field leaves the stored password as it is.
    read: v => {
      const user = v('#f-mq-user').trim() || undefined, password = v('#f-mq-password');
      return {
        address: v('#f-address').trim(), tls: v('#f-mq-tls') !== 'false', ca: v('#f-mq-ca').trim() || undefined, user,
        ...(!user ? { password: undefined } : password ? { password } : {}),
        silence_s: Math.max(0, Math.round(+v('#f-mq-silence')) || 0),
      };
    },
    isAddress: text => /^mqtt:/i.test(text),
    // Same rules as MqttAddress::new on the server.
    canon: text => { const a = split(text)[0]; return /^mqtt:[^#+]*[^#+\s][^#+]*(#\s*[^/\s].*)?$/.test(a) ? a : ''; },
    split,
  });
})();
