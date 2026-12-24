// Modbus TCP, see devices.js. The addresses are explained in docs/modbus.md; the server
// (skipper-modbus, address.rs) has the last word on them.
(() => {
  'use strict';
  const ORDERS = ['abcd', 'cdab', 'badc', 'dcba'];
  const orderName = {
    abcd: () => I18n.t('devices.modbus.abcd'), cdab: () => I18n.t('devices.modbus.cdab'),
    badc: () => I18n.t('devices.modbus.badc'), dcba: () => I18n.t('devices.modbus.dcba'),
  };
  // Numbers with what the server uses when the field is empty.
  const NUMBERS = { unit: [1, 0, 255], max_registers: [125, 1, 125], max_gap: [0, 0, 124], timeout_ms: [1000, 50, 60000], pause_ms: [0, 0, 5000] };
  const START = /^(\d+\s*\/\s*)?((HR|IR|CO|DI)\s*(\d|\{)|[0134]\d{4,5}(?!\d))/i;
  const FULL = /^(\d{1,3}\/)?(?:(HR|IR|CO|DI)(\d+)|([0134])(\d{4,5}))(\.\d+)?(\([^()]*\))?$/;
  const number = (d, k) => { const [def, min, max] = NUMBERS[k]; return `<input id="f-mb-${k}" type="number" class="num" min="${min}" max="${max}" value="${d[k] ?? def}">`; };
  const split = text => { const [a, ...t] = String(text).split(':'); return [a.replace(/\s/g, '').toUpperCase(), t.join(':').trim().toUpperCase()]; };

  SkipperDevices.add({
    kind: 'modbus',
    label: () => 'Modbus TCP',
    defaults: { address: '', unit: 1, order: 'abcd', max_registers: 125, max_gap: 0, timeout_ms: 1000, pause_ms: 0 },
    fields: (d, { field, esc }) => `
      ${field(I18n.t('eng.f.ip'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="192.168.0.20">`, I18n.t('devices.modbus.address_hint'))}
      ${field(I18n.t('devices.modbus.unit'), number(d, 'unit'), I18n.t('devices.modbus.unit_hint'))}
      ${field(I18n.t('devices.modbus.order'), `<select id="f-mb-order">${ORDERS.map(o => `<option value="${o}" ${o === (d.order || 'abcd') ? 'selected' : ''}>${esc(orderName[o]())}</option>`).join('')}</select>`, I18n.t('devices.modbus.order_hint'))}
      ${field(I18n.t('devices.modbus.timeout'), number(d, 'timeout_ms'), I18n.t('devices.modbus.timeout_hint'))}
      ${field(I18n.t('devices.modbus.pause'), number(d, 'pause_ms'), I18n.t('devices.modbus.pause_hint'))}
      ${field(I18n.t('devices.modbus.max_registers'), number(d, 'max_registers'), I18n.t('devices.modbus.max_registers_hint'))}
      ${field(I18n.t('devices.modbus.max_gap'), number(d, 'max_gap'), I18n.t('devices.modbus.max_gap_hint'))}`,
    read: v => {
      const out = { address: v('#f-address').trim(), order: v('#f-mb-order') };
      for (const [k, [def, min, max]] of Object.entries(NUMBERS)) {
        const t = v('#f-mb-' + k), n = Math.round(+t);
        out[k] = t === '' || !Number.isFinite(n) ? def : Math.min(max, Math.max(min, n));
      }
      return out;
    },
    isAddress: text => START.test(text),
    split,
    canon: text => {
      const m = FULL.exec(split(text)[0]); if (!m) return '';
      const area = m[2] || { 0: 'CO', 1: 'DI', 3: 'IR', 4: 'HR' }[m[4]], n = m[2] ? +m[3] : +m[5] - 1;
      return n < 0 || n > 65535 ? '' : `${m[1] || ''}${area}${n}${m[6] || ''}${m[7] || ''}`;
    },
  });
})();
