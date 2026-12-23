// Alarm banner at the top of every operator screen: the alarm line of /alarm-visuals.js.
// Load at the end of the page, after /alarms.js and /alarm-visuals.js:
//   <script src="/alarm-line.js"></script>
// A screen may set window.onAlarmObject = (object, row) => ... to open a faceplate.
// When the display or the fixed menu around it has an alarm line of its own, the banner
// makes room for that one.
(() => {
  'use strict';
  const A = window.SkipperAlarms, V = window.SkipperAlarmVisuals;
  // Not inside another screen (tab of the development environment).
  if (!A || window.top !== window || new URLSearchParams(location.search).has('embed')) return;
  const bar = A.mk('div', { class: 'al', id: 'alarm-line', style: 'position:relative;z-index:15;flex:none;border-bottom:1px solid var(--line, #dde1e6)' });
  function start() {
    V.line(bar);
    (document.getElementById('navbar') || document.querySelector('header')).after(bar);
    const room = () => { bar.style.display = V.hasLine() ? 'none' : ''; };
    V.onLine(room); room();
  }
  // The texts load asynchronously.
  const t = setInterval(() => { if (I18n.has('alarm.list')) { clearInterval(t); start(); } }, 50);
})();
