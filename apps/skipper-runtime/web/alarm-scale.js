// Import files from before the alarm priorities 1 to 999 have priorities 1 to 4. A file in
// which no alarm has a priority above 4 is such a file: alarmScale(file) converts it and
// returns how many alarms changed. The same as `upgrade_import` in skipper-config.
window.alarmScale = file => {
  'use strict';
  const TO = { 1: 100, 2: 300, 3: 600, 4: 900 }, alarms = [];
  const walk = v => {
    if (!v || typeof v !== 'object') return;
    for (const [k, x] of Object.entries(v)) if (k === 'alarms' && Array.isArray(x)) alarms.push(...x.filter(a => a && a.priority)); else walk(x);
  };
  walk(file);
  if (alarms.some(a => a.priority > 4)) return 0;
  for (const a of alarms) a.priority = TO[a.priority] ?? a.priority;
  return alarms.length;
};
