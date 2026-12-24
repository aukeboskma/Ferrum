// The moving background of the login screen: ribbons of thin lines that drift slowly, like
// a liquid. Only decoration: without it (no canvas, an error) the login screen still works.
//
// The login screen can stand open for days on every monitor of a workstation, so it draws at
// most 20 times a second, on a limited number of pixels, and not at all in a hidden window.
// With "reduce motion" set in the system the picture stands still.
(() => {
  'use strict';
  const FRAME = 1000 / 20;
  const MAX_PIXELS = 2.6e6;   // a bit more than one Full HD monitor; a 4K monitor scales up
  const SPEED = .65;          // one wave takes a minute or more to pass

  // Colours from the logo. alpha is that of the middle line of a ribbon.
  const RIBBONS = {
    light: [
      { rgb: '36,87,197', alpha: .26, lines: 34, y: .60, height: .30, speed: 1, seed: 0 },
      { rgb: '24,38,58', alpha: .16, lines: 26, y: .38, height: .24, speed: -.7, seed: 2.4 },
      { rgb: '196,81,45', alpha: .30, lines: 16, y: .70, height: .15, speed: 1.25, seed: 4.1 },
    ],
    dark: [
      { rgb: '108,156,255', alpha: .30, lines: 34, y: .60, height: .30, speed: 1, seed: 0 },
      { rgb: '120,150,180', alpha: .18, lines: 26, y: .38, height: .24, speed: -.7, seed: 2.4 },
      { rgb: '242,163,58', alpha: .30, lines: 16, y: .70, height: .15, speed: 1.25, seed: 4.1 },
    ],
  };

  const canvas = document.createElement('canvas');
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  canvas.setAttribute('aria-hidden', 'true');
  canvas.style.cssText = 'position:fixed;inset:0;width:100%;height:100%;z-index:-1;pointer-events:none';
  document.body.prepend(canvas);

  const dark = matchMedia('(prefers-color-scheme: dark)');
  const still = matchMedia('(prefers-reduced-motion: reduce)');
  let width = 0, height = 0, ribbons = [];

  function resize() {
    width = innerWidth; height = innerHeight;
    if (!width || !height) return;
    const scale = Math.min(devicePixelRatio || 1, Math.sqrt(MAX_PIXELS / (width * height)));
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    ctx.setTransform(canvas.width / width, 0, 0, canvas.height / height, 0, 0);
    ctx.lineWidth = 1;
    ribbons = RIBBONS[dark.matches ? 'dark' : 'light'];
  }

  // t in seconds.
  function draw(t) {
    const step = Math.min(14, width / 100);   // px between two points of a line
    ctx.clearRect(0, 0, width, height);
    for (const r of ribbons) {
      const s = t * SPEED * r.speed, points = [];
      for (let x = -step; x <= width + step; x += step) {
        const u = x / width * 6.283;
        points.push([
          x,
          height * (r.y + .10 * Math.sin(u * .8 - s * .16 + r.seed) + .05 * Math.sin(u * 1.7 - s * .23 + r.seed * 2)),
          // Goes through zero: there the ribbon turns over.
          height * r.height * (.65 * Math.sin(u * .6 - s * .11 + r.seed * 3) + .35 * Math.sin(u * 1.3 - s * .19 + r.seed)),
          .12 * Math.sin(u * 1.1 - s * .14 + r.seed),
        ]);
      }
      // One plain colour: on a PC without a graphics card a gradient costs several times as much.
      ctx.strokeStyle = `rgb(${r.rgb})`;
      for (let i = 0; i < r.lines; i++) {
        const k = i / (r.lines - 1) - .5;
        ctx.globalAlpha = r.alpha * (1 - 1.6 * Math.abs(k));
        ctx.beginPath();
        for (const [x, mid, spread, bend] of points) ctx.lineTo(x, mid + spread * (k + bend * Math.cos(k * 6.283)));
        ctx.stroke();
      }
    }
  }

  let timer = 0, last = -Infinity;
  function frame(now) {
    timer = 0;
    // A few ms of slack, or a 60 Hz monitor would skip one frame too many.
    if (now - last >= FRAME - 4) { last = now; draw(now / 1000); }
    if (!still.matches) timer = requestAnimationFrame(frame);
  }
  function restart() {
    resize();
    last = -Infinity;
    if (!timer) timer = requestAnimationFrame(frame);
  }
  addEventListener('resize', restart);
  dark.addEventListener('change', restart);
  still.addEventListener('change', restart);
  restart();
})();
