// Display editor: properties of the element menu (hmi-menu.js). Called from renderProps
// through menuProps(e, add, box). The list shows all buttons, indented per level; the fields
// below it belong to the chosen one.
'use strict';
(() => {
  const M = () => SkipperMenu.logic;
  const MAX = 3;
  const pages = ['/alarms', '/alarms?view=history', '/trend', '/recipes', '/batches', '/events', '/parameters', '/dashboard', '/system', '/screenshots', '/diagnostics', '/eng'];
  function newId(e) { const ids = new Set(M().walk(e.items).map(x => x.item.id)); let n = 1; while (ids.has('m' + n)) n++; return 'm' + n; }

  // The displays and screens to choose from.
  function targets() {
    let dl = document.getElementById('dl-menu');
    if (!dl) { dl = h('datalist', { id: 'dl-menu' }); document.body.append(dl); }
    dl.replaceChildren(...docs.filter(d => d.kind === 'display').map(d => h('option', { value: d.name }, d.title || d.name)), ...pages.map(p => h('option', { value: p })));
    return 'dl-menu';
  }

  window.menuProps = function (e, add, box) {
    add(['title', T('hmie.menubar.title'), 'text']);
    add(['search', T('hmie.menubar.search'), 'check', { defaultOn: true }]);
    add(['clock', T('hmie.menubar.clock'), 'check', { defaultOn: true }]);
    add(['held', T('hmie.menubar.held'), 'text', { placeholder: 'AnyPhaseHeld' }], T('hmie.menubar.held_help'));

    e.items ||= [];
    let path = SkipperMenu.editing.get(e.id) || (e.items.length ? [0] : []);
    while (path.length && !M().at(e.items, path)) path = path.slice(0, -1);
    const pick = p => { SkipperMenu.editing.set(e.id, p); draw(); renderProps(); };
    const change = f => { checkpoint(); const p = f(); SkipperMenu.editing.set(e.id, p); draw(); updateState(); renderProps(); };
    const listOf = p => p.length > 1 ? M().at(e.items, p.slice(0, -1)).items : e.items;
    const i = path[path.length - 1], item = path.length ? M().at(e.items, path) : null;
    const make = () => ({ id: newId(e), text: T('hmie.menubar.new_button') });

    box.append(h('h4', {}, T('hmie.menubar.buttons')));
    const tree = h('div', { id: 'menu-tree', style: 'max-height:300px;overflow:auto;border:1px solid var(--line);border-radius:4px' });
    for (const { item: it, path: p } of M().walk(e.items)) {
      const on = p.join('.') === path.join('.');
      const target = it.target ? it.target : it.items?.length ? '' : T('hmie.menubar.no_target');
      const b = h('button', { type: 'button', style: `display:block;width:100%;text-align:left;border:0;border-radius:0;padding:3px 6px 3px ${6 + (p.length - 1) * 16}px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;${on ? 'background:var(--accent-fill, var(--accent, #2457c5));color:#fff' : 'background:none'}` },
        SkipperHMI.L(it, 'text') || '…', target ? h('span', { style: 'opacity:.7;font-size:11px' }, '  ' + target) : '');
      if (on) b.setAttribute('aria-current', 'true');
      b.onclick = () => pick(p);
      tree.append(b);
    }
    if (!e.items.length) tree.append(h('div', { class: 'help', style: 'margin:6px' }, T('hmie.menubar.empty')));
    box.append(tree);

    const act = (label, on, f, title) => { const b = h('button', { type: 'button', title: title || label }, label); b.disabled = !on; b.onclick = () => change(f); return b; };
    const move = d => { const l = listOf(path); [l[i], l[i + d]] = [l[i + d], l[i]]; return [...path.slice(0, -1), i + d]; };
    box.append(h('div', { style: 'display:flex;flex-wrap:wrap;gap:4px;margin:6px 0' },
      act(T('hmie.menubar.add'), true, () => { if (!path.length) { e.items.push(make()); return [e.items.length - 1]; } listOf(path).splice(i + 1, 0, make()); return [...path.slice(0, -1), i + 1]; }, T('hmie.menubar.add_help')),
      act(T('hmie.menubar.add_below'), item && path.length < MAX, () => { item.items ||= []; item.items.push(make()); return [...path, item.items.length - 1]; }, T('hmie.menubar.add_below_help')),
      act('↑', item && i > 0, () => move(-1), T('hmie.up')),
      act('↓', item && i < listOf(path).length - 1, () => move(1), T('hmie.down')),
      act(T('hmie.ui.m.delete'), !!item, () => {
        listOf(path).splice(i, 1);
        const left = listOf(path).length;
        if (!left && path.length > 1) delete M().at(e.items, path.slice(0, -1)).items;
        return left ? [...path.slice(0, -1), Math.min(i, left - 1)] : path.slice(0, -1);
      })));
    if (!item) return;

    const own = (spec, help) => box.append(...field(item, spec, () => { draw(); renderProps(); }, help));
    own(['text', T('hmie.t.text'), 'text']);
    own(['target', T('hmie.menubar.target'), 'text', { list: targets() }], T('hmie.menubar.target_help'));
    if (item.target && !item.target.startsWith('/') && !docs.some(d => d.kind === 'display' && d.name === item.target)) box.append(h('div', { class: 'help err' }, T('hmie.menubar.unknown_display')));
    own(['icon', T('hmie.menubar.icon'), 'select', [['', T('hmie.menubar.icon_none')], ...SkipperMenu.ICONS.map(k => [k, T('hmie.menubar.icon_' + k)])]]);
    own(['for', T('hmie.menubar.for'), 'select', [['', T('hmie.menubar.for_all')], ['operator', T('hmie.menubar.for_operator')], ['engineer', T('hmie.menubar.for_engineer')]]], T('hmie.menubar.for_help'));
    if (path.length === 1) own(['sep', T('hmie.menubar.sep'), 'check']);
    const o = h('input', { value: (item.objects || []).join(', '), placeholder: 'TA100100, U100' });
    o.onchange = () => { checkpoint(); const l = o.value.split(',').map(s => s.trim()).filter(Boolean); if (l.length) item.objects = l; else delete item.objects; draw(); updateState(); };
    box.append(h('div', { class: 'row' }, h('label', {}, T('hmie.menubar.objects')), o), h('div', { class: 'help' }, T('hmie.menubar.objects_help')));
  };
})();
