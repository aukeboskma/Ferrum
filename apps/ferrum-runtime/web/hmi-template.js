// Visuals that belong to a template. Such a visual is drawn for one object of the template:
// `{me}` stands for its name, in objects, tags and texts (`{me}.Level`, `{me}_CIP`).
//
// A faceplate names its templates in `appliesTo`, a display or symbol in `template`. An
// object also gets the visuals of the templates its own template is derived from.
//
// Loaded by the viewer (/hmi) and the editor (/hmi/edit).
'use strict';
(() => {
  const ME = '{me}';
  H.templatesOf = o => o?.templates?.length ? o.templates : o?.template ? [o.template] : [];
  H.forObject = (doc, name) => name ? JSON.parse(JSON.stringify(doc).replaceAll(ME, JSON.stringify(name).slice(1, -1))) : doc;
  if (typeof renderProps !== 'function') return;

  // ---- editor ----
  // Any object of the template shows which attributes there are.
  const sample = () => doc?.template && [...objects.values()].find(o => H.templatesOf(o).includes(doc.template))?.name;
  const lists0 = datalists, attrs0 = attrList, props0 = renderProps;
  window.datalists = function () {
    lists0();
    const s = sample(); if (!s) return;
    $('#dl-obj').prepend(h('option', { value: ME }));
    $('#dl-tag').prepend(...[...tags.keys()].filter(t => t.startsWith(s + '.')).map(t => h('option', { value: ME + t.slice(s.length) })));
  };
  window.attrList = obj => attrs0(obj === ME ? sample() : obj);
  window.renderProps = function () {
    props0();
    if (!doc || kind === 'faceplate' || sel.size) return;
    let dl = $('#dl-tpl'); if (!dl) { dl = h('datalist', { id: 'dl-tpl' }); document.body.append(dl); }
    dl.replaceChildren(...[...new Set([...objects.values()].flatMap(H.templatesOf))].sort().map(t => h('option', { value: t })));
    $('#props').append(h('h4', {}, T('hmie.tpl.title')),
      ...field(doc, ['template', T('eng.f.template'), 'text', { list: 'dl-tpl' }], () => { if (!doc.template) delete doc.template; window.datalists(); }, T(kind === 'display' ? 'hmie.tpl.help_display' : 'hmie.tpl.help_symbol')));
  };
})();
