// Siemens S7, see devices.js. Its addresses are what no other kind recognises.
SkipperDevices.add({
  kind: 's7',
  label: () => I18n.t('devices.s7'),
  defaults: { address: '', rack: 0, slot: 2, pdu_size: null },
  fields: (d, { field, esc }) => `
      ${field(I18n.t('eng.f.ip'), `<input id="f-address" value="${esc(d.address || '')}" placeholder="192.168.0.10">`, I18n.t('eng.hint.ip'))}
      ${field(I18n.t('eng.f.rack_slot'), `<input id="f-rack" type="number" min="0" class="num" value="${d.rack ?? 0}"> / <input id="f-slot" type="number" min="0" class="num" value="${d.slot ?? 2}">`, I18n.t('eng.hint.rack'))}
      ${field(I18n.t('eng.f.pdu'), `<input id="f-pdu" type="number" min="240" max="960" class="num" value="${d.pdu_size ?? ''}" placeholder="auto">`)}`,
  read: v => ({ address: v('#f-address').trim(), rack: +v('#f-rack') || 0, slot: +v('#f-slot'), pdu_size: v('#f-pdu') ? +v('#f-pdu') : null }),
});
