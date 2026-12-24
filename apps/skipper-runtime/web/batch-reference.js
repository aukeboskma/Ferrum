// Reference batches: which one fits a batch, and how the two compare.
//
// Times of the reference are laid over the batch in `parts`: { start, end, shift } means that
// the reference from `start` to `end` is drawn `shift` ms later. Lined up by step, every step of
// the reference begins with the same step of the batch, so that a step that took longer does
// not push everything after it out of place.
(function () {
  'use strict';
  let known = null;

  async function load(again) {
    if (!known || again) known = fetch('/api/batches/references').then(r => r.ok ? r.json() : []).catch(() => []);
    return known;
  }

  // The batch of a reference as the trend tool knows it, also when it is long ago.
  async function batch(ref) {
    const iso = t => new Date(t).toISOString();
    const r = await fetch(`/api/trend/batches?from=${iso(ref.start)}&to=${iso(ref.end)}&unit=${encodeURIComponent(ref.unit)}`);
    if (!r.ok) return null;
    return (await r.json()).find(b => isIt(ref, b)) || null;
  }

  const isIt = (ref, b) => ref.unit === b.unit && ref.batch_id === b.batch_id && ref.start === b.start;

  // The reference for a batch: the one for its product and recipe goes before a general one.
  function pick(list, b) {
    const fits = list.filter(r => r.unit === b.unit && (!r.product || r.product === b.product) && (!r.recipe || r.recipe === b.recipe));
    const points = r => (r.product ? 2 : 0) + (r.recipe ? 1 : 0);
    return fits.sort((x, y) => points(y) - points(x))[0] || null;
  }

  // For each step of the batch its counterpart in the reference: the same step, the same time
  // it comes by.
  function match(steps, refSteps) {
    const names = () => { const n = new Map(); return s => { const k = `${s.step_no ?? ''}|${s.step_no === null || s.step_no === undefined ? s.element : ''}`; n.set(k, (n.get(k) || 0) + 1); return `${k}|${n.get(k)}`; }; };
    const of = names(), byName = new Map(refSteps.map(s => [of(s), s])), mine = names();
    return steps.map(s => byName.get(mine(s)) || null);
  }

  // Steps that run at the same time have no single place to line up with.
  const inTurn = steps => steps.every((s, i) => !i || (steps[i - 1].end ?? Infinity) <= s.start + 1000);

  function parts(b, ref, byStep) {
    const whole = [{ start: ref.start, end: ref.to, shift: b.start - ref.start }];
    if (!byStep || !b.steps.length || !inTurn(b.steps) || !inTurn(ref.steps)) return whole;
    const partner = new Map(match(b.steps, ref.steps).map((r, i) => [r, b.steps[i]])), out = [];
    let shift = b.start - ref.start, last = false;
    ref.steps.forEach((r, i) => {
      const s = partner.get(r), end = r.end ?? ref.to;
      if (!i && r.start > ref.start) out.push({ start: ref.start, end: r.start, shift });
      if (s) { shift = s.start - r.start; out.push({ start: r.start, end: s.end === null || s.end === undefined ? end : Math.min(end, s.end - shift), shift }); last = s === b.steps[b.steps.length - 1]; }
      // What is still to come in a batch that runs, or what it left out at the end.
      else if (last) out.push({ start: r.start, end, shift });
    });
    return out.length ? out : whole;
  }

  const value = (pts, t) => { let r = null; for (const p of pts) { if (p[0] <= t) r = p; else break; } return r && r[2] && typeof r[1] === 'number' ? r[1] : null; };

  // Batch against reference for one pen: averages, and where they are furthest apart. Points
  // are [t, value, good, ...] in order of time.
  function deviation(pts, refPts, list, from, to) {
    const N = 600; let n = 0, a = 0, b = 0, far = null;
    for (let i = 0; i < N; i++) {
      const t = from + (i + .5) * (to - from) / N, p = list.find(p => t >= p.start + p.shift && t < p.end + p.shift);
      if (!p) continue;
      const v = value(pts, t), r = value(refPts, t - p.shift);
      if (v === null || r === null) continue;
      n++; a += v; b += r;
      if (!far || Math.abs(v - r) > Math.abs(far.diff)) far = { t, diff: v - r };
    }
    return n ? { avg: a / n, ref: b / n, far } : null;
  }

  const api = { load, batch, pick, isIt, match, parts, deviation };
  if (typeof module !== 'undefined') module.exports = api; else window.SkipperReference = api;
})();
