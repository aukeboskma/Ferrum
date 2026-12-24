// Display editor: properties of the elements time_range, alarm_history (hmi-period.js)
// and web (hmi-web.js). Called from renderProps through periodProps(e, add, box).
'use strict';
(() => {
  const opts = (list, numeric) => Object.assign(list, { numeric });
  window.periodProps = function (e, add, box) {
    if (e.type === 'time_range') {
      add(['span_s', T('hmie.period.start_span'), 'select', opts([['3600', '1 h'], ['28800', '8 h'], ['86400', '24 h'], ['604800', '7 d']], true)], T('hmie.period.start_span_help'));
      add(['presets', T('hmie.period.presets'), 'text', { placeholder: '1h,8h,24h,7d' }], T('hmie.period.presets_help'));
      add(['size', T('hmie.font_size'), 'num', { placeholder: '13' }]);
      box.append(h('div', { class: 'help' }, T('hmie.period.time_range_help')));
      return;
    }
    if (e.type === 'alarm_history') {
      add(['object', T('eng.col.object'), 'text', { list: 'dl-obj' }], T('hmie.period.object_help'));
      add(['columns', T('hmie.alarm.columns'), 'select', [['', T('hmie.alarm.columns_normal')], ['short', T('hmie.alarm.columns_short')]]]);
      add(['span_s', T('hmie.period.own_span'), 'select', opts([['', '24 h'], ['3600', '1 h'], ['28800', '8 h'], ['604800', '7 d']], true)], T('hmie.period.own_span_help'));
      add(['size', T('hmie.font_size'), 'num', { placeholder: '13' }]);
      return;
    }
    // web
    add(['url', T('hmie.web.url'), 'text', { placeholder: 'https://… of /trend?tag=…' }]);
    const k = SkipperWeb.kind(e.url);
    box.append(h('div', { class: 'help' + (k === 'bad' || k === 'mixed' ? ' err' : '') }, T('hmie.web.kind_' + k)));
    add(['object', T('eng.col.object'), 'text', { list: 'dl-obj' }], T('hmie.web.object_help'));
    add(['refresh', T('hmie.web.refresh'), 'num', { placeholder: '0' }], T('hmie.web.refresh_help'));
    add(['zoom', T('hmie.web.zoom'), 'num', { placeholder: '1' }]);
    box.append(h('div', { class: 'help' }, T('hmie.web.help')));
  };
})();
