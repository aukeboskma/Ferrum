// Pipe crossings: where two pipes cross without being connected, the horizontal one is
// interrupted, so an operator sees at a glance which pipes belong together. A display turns
// this on with `crossings: 'gap'`.
//
// Pipes are lines with `pipe` or a `medium`; signal lines and closed shapes do not count.
// A pipe that ends on another one (a branch) is a connection and stays closed.
'use strict';
(() => {
  const H = window.SkipperHMI, GAP = 3.5, MIN = 0.5;
  const isPipe = e => e.type === 'line' && !e.closed && (e.pipe || e.medium) && e.medium !== 'signal';
  const horizontal = (a, b) => Math.abs(b[0] - a[0]) >= Math.abs(b[1] - a[1]);

  // Map from a pipe's `points` to the pieces to draw. Only pipes that are interrupted are in
  // it. The key is the array itself, so a pipe that an animation moves is drawn whole.
  function parts(elements) {
    const pipes = elements.filter(isPipe), verticals = [], out = new Map();
    for (const e of pipes) for (let i = 1; i < e.points.length; i++) {
      const [a, b] = [e.points[i - 1], e.points[i]];
      if (!horizontal(a, b)) verticals.push({ a, b, half: GAP + (e.sw || 1) / 2 });
    }
    for (const e of pipes) {
      const pieces = [[e.points[0]]];
      for (let i = 1; i < e.points.length; i++) {
        const [a, b] = [e.points[i - 1], e.points[i]], dx = b[0] - a[0], len = Math.abs(dx);
        const at = t => [a[0] + dx * t, a[1] + (b[1] - a[1]) * t];
        const cuts = [];
        if (horizontal(a, b) && len > MIN) for (const v of verticals) {
          // Where this segment and the vertical one meet, as a fraction of both.
          const vx = v.b[0] - v.a[0], vy = v.b[1] - v.a[1], det = dx * vy - (b[1] - a[1]) * vx;
          if (Math.abs(det) < 1e-9) continue;
          const wx = v.a[0] - a[0], wy = v.a[1] - a[1];
          const t = (wx * vy - wy * vx) / det, u = (wx * (b[1] - a[1]) - wy * dx) / det;
          // Room on all four sides: otherwise it is a corner or a branch.
          if (t * len <= v.half || (1 - t) * len <= v.half || u * Math.abs(vy) <= GAP || (1 - u) * Math.abs(vy) <= GAP) continue;
          cuts.push([t - v.half / len, t + v.half / len]);
        }
        cuts.sort((p, q) => p[0] - q[0]);
        let from = 0;
        for (const [s, t] of cuts) {
          if (s > from) pieces[pieces.length - 1].push(at(s)); // else: overlaps the gap before it
          if (t > from) { if (s > from) pieces.push([at(t)]); else pieces[pieces.length - 1][0] = at(t); from = t; }
        }
        pieces[pieces.length - 1].push(b);
      }
      if (pieces.length > 1) out.set(e.points, pieces);
    }
    return out;
  }
  H.pipes = { parts };
})();
