// The update server on the page of the management VM: making one, connecting to one and
// testing it. Uses the dialog of hosts.js and the helpers of manage.js.
'use strict';
const MIRROR = (() => {
  const { show, field, input } = HOSTS;
  /** VMs that run an older Skipper; those may not know an update server yet. */
  const old = () => (state.vms?.vms || []).filter(v => v.version && state.vms.newest && v.version !== state.vms.newest).map(v => v.name);

  function askConnect() {
    const names = old();
    show(t('mirror.connect'), [el('p', {}, t('mirror.connect_about')), names.length > 0 && el('p', { class: 'warn' }, '! ' + t('mirror.old', { names: names.join(', ') })),
      field(t('mirror.address'), input('m-address')), field(t('mirror.code'), input('m-code'))].filter(Boolean), t('action.connect'),
    async password => {
      const v = id => document.getElementById(id).value.trim();
      await api('start', { action: 'connect', address: v('m-address'), code: v('m-code'), password });
      setTimeout(() => document.getElementById('job').scrollIntoView({ block: 'center' }), 600);
      return true;
    });
  }

  function render() {
    const m = state.mirror, box = document.getElementById('mirror');
    if (!m) return fill(box, el('p', { class: 'muted' }, t('mirror.loading')));
    const { made, address, status } = m, sec = { cls: 'sec' }, host = (state.hosts || []).find(h => !h.error);
    if (address) {
      return fill(box,
        el('p', {}, t('mirror.used', { address: made?.address === address ? `${made.name} (${address})` : address })),
        status ? el('p', { class: status.ok ? 'good' : 'warn' }, (status.ok ? '✓ ' : '! ') + t(status.ok ? 'mirror.fresh' : 'mirror.stale', { at: status.at ? when(status.at) : t('update.never') }))
          : el('p', { class: 'bad' }, '✕ ' + t('mirror.away')),
        el('div', { class: 'row' }, go(t('mirror.check'), 'mirror-check'), made?.address === address && go(t('mirror.renew'), 'mirror-setup', sec), go(t('mirror.internet'), 'internet', sec)));
    }
    const names = old();
    fill(box,
      el('p', {}, t('mirror.none')),
      made && el('p', {}, t(made.ready ? 'mirror.ready' : 'mirror.half', { name: made.name, address: made.address })),
      made?.ready && names.length > 0 && el('p', { class: 'warn' }, '! ' + t('mirror.old', { names: names.join(', ') })),
      !made && !host && el('p', { class: 'muted small' }, t('mirror.no_host')),
      el('div', { class: 'row' },
        made && (made.ready ? go(t('mirror.use', { name: made.name }), 'connect') : go(t('mirror.finish'), 'mirror-setup')),
        el('button', { class: made ? 'sec' : undefined, disabled: running() || !host, on: () => HOSTS.askVm(host.address, 'update') }, t(made ? 'mirror.another' : 'mirror.make')),
        el('button', { class: 'sec', disabled: running(), on: askConnect }, t('mirror.connect'))));
  }
  return { render };
})();
