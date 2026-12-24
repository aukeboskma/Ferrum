// DALI lighting behind a router, see devices.js. Choosing groups is in eng-dali.js. The
// addresses are explained in docs/dali.md; the server (skipper-dali, address.rs) has the last
// word on them.
(() => {
  'use strict';
  const t = key => I18n.t('devices.dali.' + key);
  const TYPE = /^(BOOL|INT|DINT|DWORD|REAL|STRING(\[\d+\])?)$/i;
  const LAMP = /^dali:\d{1,3}\.\d{1,3}\.[1-4]\.\d{1,3}\.(level|on|fault|lampfault|missing|batteryfault|power|state)$/;
  const GROUP = /^dali:G\d{1,5}\.((B[1-8]\.)?scene|level|on|fault|lampfault|missing|batteryfault|faults|faultlist|power)$/;
  const split = text => {
    const s = String(text ?? '').trim(), at = s.lastIndexOf(':');
    return at > 4 && TYPE.test(s.slice(at + 1).trim()) ? [s.slice(0, at), s.slice(at + 1).trim().toUpperCase()] : [s, ''];
  };
  SkipperDevices.add({
    kind: 'dali',
    label: () => t('label'),
    defaults: { address: '', fade_ms: 700, timeout_ms: 3000 },
    fields: (d, { field, esc }) => `
      ${field(t('address'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="192.168.0.40">`, t('address_hint'))}
      ${field(t('fade'), `<input id="f-da-fade" type="number" class="num" min="0" max="600" step="0.1" value="${(d.fade_ms ?? 700) / 1000}">`, t('fade_hint'))}
      ${field(t('timeout'), `<input id="f-da-timeout" type="number" class="num" min="100" max="60000" value="${d.timeout_ms ?? 3000}">`, t('timeout_hint'))}
      ${field('', `<button type="button" class="btn small sec" id="da-pick">${esc(t('pick'))}</button>`, t('pick_hint'))}`,
    read: v => {
      const n = (id, def, min, max) => { const x = v(id); return x === '' || !Number.isFinite(+x) ? def : Math.min(max, Math.max(min, +x)); };
      return { address: v('#f-address').trim(), fade_ms: Math.round(n('#f-da-fade', 0.7, 0, 600) * 1000), timeout_ms: Math.round(n('#f-da-timeout', 3000, 100, 60000)) };
    },
    isAddress: text => /^dali:/i.test(text),
    canon: text => {
      const a = split(text)[0].replace(/\s/g, '').toLowerCase().replace(/^dali:g/, 'dali:G').replace(/\.b(?=\d+\.)/, '.B').replace('.B1.', '.');
      return LAMP.test(a) || GROUP.test(a) ? a : '';
    },
    split,
  });
})();
