/* Scoped live values. Owners are display/faceplate roots, including popup displays.
 * Dependencies are observed at ctx.value(), so route patterns, inherited symbols,
 * conditional controls and object substitution use the renderer's actual semantics.
 */
(function (root) {
  'use strict';
  class Selections {
    constructor(changed) { this.owners = new Map(); this.changed = changed; this.scheduled = false; }
    schedule() { if (this.scheduled) return; this.scheduled = true; queueMicrotask(() => { this.scheduled = false; this.changed(this.tags()); }); }
    tags() { return [...new Set([...this.owners.values()].flatMap(s => [...s]))].sort(); }
    owner(key, initial = []) {
      const set = new Set(initial.filter(Boolean)); this.owners.set(key, set); this.schedule();
      return { read: tag => { if (tag && this.owners.get(key) === set && !set.has(tag)) { set.add(tag); this.schedule(); } },
        release: () => { if (this.owners.get(key) === set) { this.owners.delete(key); this.schedule(); } } };
    }
  }
  if (typeof module !== 'undefined') module.exports = { Selections };
  if (!root.SkipperHMI) return;
  const H = root.SkipperHMI;
  let socket = null, revision = 0, signature = '', callback = null;
  const selections = new Selections(tags => {
    const next = JSON.stringify(tags);
    if (socket?.readyState !== 1 || next === signature) return;
    signature = next; socket.send(JSON.stringify({ tags, revision: ++revision }));
  });
  const renderDisplay = H.renderDisplay, renderFaceplate = H.renderFaceplate;
  const tracked = (ctx, owner) => Object.assign({}, ctx, { liveOwner: owner, value: tag => { owner.read(tag); return ctx.value(tag); } });
  H.renderDisplay = function (svg, doc, ctx) {
    const deps = [];
    for (const e of doc.elements || []) {
      deps.push(...H.depsOf(e, ctx.lib));
      if (e.action?.type === 'toggle' && e.action.tag) deps.push(e.action.tag);
      if (e.object) {
        const [, fp] = H.faceplateFor(e.object, ctx.lib, ctx.objects, e.faceplate);
        for (const item of [...(e.menu || []), ...(fp?.menu || [])])
          for (const c of item.enabledWhen || []) deps.push(c.tag || H.tagOf(e.object, c.attr));
      }
    }
    // A display inside a faceplate (synoptic) belongs to that faceplate and closes with it.
    if (ctx.liveOwner) { deps.forEach(ctx.liveOwner.read); return renderDisplay(svg, doc, ctx); }
    const owner = selections.owner(svg, deps);
    // Inherit instead of copy: the context of a screen area has its fields in a prototype.
    const own = Object.create(ctx, { liveOwner: { value: owner, enumerable: true }, value: { value: tag => { owner.read(tag); return ctx.value(tag); }, enumerable: true } });
    const view = renderDisplay(svg, doc, own);
    view.release = owner.release; return view;
  };
  H.renderFaceplate = function (node, fp, obj, ctx) {
    const owner = selections.owner(node);
    const view = renderFaceplate(node, fp, obj, tracked(ctx, owner));
    const destroy = view.destroy;
    view.destroy = () => { destroy?.(); owner.release(); }; return view;
  };
  H.live = {
    connect(onmessage, ondisconnect, onerror = () => {}) {
      callback = onmessage;
      function connect() {
        signature = ''; revision = 0;
        socket = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/api/ws?scoped=true');
        socket.onopen = () => selections.schedule();
        socket.onmessage = event => {
          const m = JSON.parse(event.data);
          if (m.error) { onerror(m.error); return; }
          if (m.revision === revision) callback({ snapshot: m.snapshot, updates: m.updates });
        };
        socket.onclose = () => { ondisconnect(); setTimeout(connect, 2000); };
      }
      connect();
    },
  };
})(typeof window !== 'undefined' ? window : globalThis);
