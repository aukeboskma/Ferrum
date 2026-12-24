// Display editor: the click action `procedure`, a procedure or statement of a database that
// an engineer lets run on command (see docs/stored-procedures.md).
'use strict';
(() => {
  let all = null;
  window.procedureFields = function (e, add) {
    if (!all) {
      all = [];
      fetch('/api/procedures').then(r => r.ok ? r.json() : []).then(l => { all = l; renderProps(); }).catch(() => { });
    }
    const now = e.action?.procedure, p = all.find(x => x.name === now);
    const names = all.map(x => [x.name, x.name]);
    if (now && !p) names.push([now, now]);
    add(['action.procedure', T('procedures.procedure'), 'select', [['', '–'], ...names]], all.length ? undefined : T('procedures.none'));
    if (!p) return;
    if (p.object && !e.object) add(['action.object', T('eng.col.object'), 'text', { list: 'dl-obj' }], T('procedures.object_help'));
    for (const [i, g] of p.given.entries()) add([`action.values.${g.name}`, g.name + (g.optional ? '' : ' *'), 'text', { placeholder: '{me.BatchId}' }], i === p.given.length - 1 ? T('procedures.values_help_screen') : undefined);
    add(['action.confirm', T('hmie.confirm'), 'check', { defaultOn: true }]);
  };
  // Another procedure has other values.
  document.addEventListener('change', ev => { if ([...ev.target.options || []].some(o => all?.some(p => p.name === o.value))) setTimeout(renderProps); });
})();
