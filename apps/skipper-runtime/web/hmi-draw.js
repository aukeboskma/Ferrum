/* Drawing a process display without holding up the screen. A browser draws a window on one
 * core, so what is not visible is not drawn, and the rest is spread over the frames:
 *
 * - queue: changed elements wait in a set, once each, and are drawn between two frames for at
 *   a short time (see `budget`). Buttons keep working while thousands of elements change. A window in the
 *   background draws nothing until it is visible again.
 * - patch: a drawn element is compared with the one on the screen, and only the difference
 *   goes into the page. Layout and paint then only see what really changed.
 * - blink: one switch for all blinking marks. A CSS animation per mark makes the browser keep
 *   a layer for each, and with hundreds of alarms that costs more than all other drawing.
 *   All marks now also blink together.
 *
 * Used by renderDisplay (hmi-render.js) when loaded; the editor draws directly.
 */
(function (root) {
  'use strict';
  // Milliseconds of drawing per frame. Painting a large display takes the browser longer, and
  // it does that once per frame: then draw more at a time, so it needs fewer frames.
  const MIN = 10, MAX = 40;
  let last = 0, used = 0;

  // Make `old` equal to `next`. Returns the node that is on the screen afterwards.
  function patch(old, next) {
    // Trends (foreignObject) hold a living HTML element: move that, do not copy it.
    if (old.nodeName !== next.nodeName || next.nodeName === 'foreignObject') { old.replaceWith(next); return next; }
    if (old.nodeType === 3) { if (old.data !== next.data) old.data = next.data; return old; }
    for (const a of next.attributes) if (old.getAttribute(a.name) !== a.value) old.setAttribute(a.name, a.value);
    if (old.attributes.length !== next.attributes.length) for (const a of [...old.attributes]) if (!next.hasAttribute(a.name)) old.removeAttribute(a.name);
    const from = [...next.childNodes], to = [...old.childNodes];
    from.forEach((n, i) => { if (to[i]) patch(to[i], n); else old.appendChild(n); });
    for (let i = from.length; i < to.length; i++) to[i].remove();
    return old;
  }

  const queues = new Set();
  let planned = false;
  function plan() { if (!planned && queues.size) { planned = true; root.requestAnimationFrame(frame); } }
  function frame() {
    planned = false;
    const start = performance.now(), budget = last ? Math.min(MAX, Math.max(MIN, start - last - used)) : MIN, until = start + budget;
    last = 0;
    // In turn, so a busy display does not hold up the others.
    while (queues.size) for (const q of queues) {
      if (!q.step()) queues.delete(q);
      if (performance.now() >= until) { queues.delete(q); if (q.size()) queues.add(q); if (queues.size) { last = start; used = performance.now() - start; } plan(); return; }
    }
  }
  // `draw(id)` draws one element; `alive()` is false once the display is closed.
  function queue(draw, alive) {
    const ids = new Set();
    const q = {
      size: () => ids.size,
      step() {
        const id = ids.values().next().value;
        if (id === undefined) return false;
        ids.delete(id);
        if (!alive()) { ids.clear(); return false; }
        draw(id);
        return ids.size > 0;
      },
    };
    return { add(more) { for (const id of more) ids.add(id); if (ids.size) { queues.add(q); plan(); } } };
  }

  function blink() {
    const top = document.documentElement;
    for (const [cls, ms] of [['hmi-blink', 500], ['hmi-blink-fast', 200]]) {
      const marks = document.getElementsByClassName(cls);
      setInterval(() => { if (marks.length || top.classList.contains(cls + '-off')) top.classList.toggle(cls + '-off'); }, ms);
    }
  }

  if (typeof module !== 'undefined') { module.exports = { patch, queue }; return; }
  if (!root.SkipperHMI) return;
  root.SkipperHMI.draw = { patch, queue };
  blink();
})(typeof window !== 'undefined' ? window : globalThis);
