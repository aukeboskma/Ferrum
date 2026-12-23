// CIP circuits of a unit (objects of template TP_CIP, made by `skipper step7 --units`).
//
//   control `cip`          program and machines to choose, what the CIP station does, last result
//   faceplate 'TP CIP'     one circuit by itself, e.g. of a line
//
// The commands and conditions of the circuit are those of a phase: control `unitboard` with
// `phaseTemplate: 'TP_CIP'` (hmi-unit.js). The station serves one circuit at a time, so what it
// reports is shown only while this circuit is selected.
'use strict';
(() => {
  const H = window.SkipperHMI;
  if (!H?.unit) return;
  const { L, tagOf } = H, { phasesOf, requested, textOf, can, yes, setText } = H.unit;
  const IDLE = 512, RUNNING = 1152, HELD = 4224;

  document.head.append(Object.assign(document.createElement('style'), { textContent: `
  .fp-ctl-cip .fp-body { width:100%; flex-basis:100%; container-type:inline-size; }
  .cip { display:grid; gap:8px 16px; width:100%; align-items:start; grid-template-columns:minmax(0,1.1fr) minmax(0,1fr) minmax(0,1fr); }
  .cip + .cip { margin-top:10px; border-top:1px solid var(--line); padding-top:8px; }
  .cip-head { grid-column:1/-1; display:flex; justify-content:space-between; gap:8px; }
  .cip-pick { display:flex; flex-wrap:wrap; gap:4px; margin-bottom:6px; }
  .cip-pick .fp-btn.on { background:#2348a8; border-color:#2348a8; color:#fff; opacity:1; }
  .cip .fp-table td.first { white-space:normal; }
  .cip-machine { margin-right:10px; }
  .cip-now { font-size:16px; font-weight:600; margin-bottom:4px; overflow-wrap:anywhere; }
  @container (max-width:640px) { .cip { grid-template-columns:minmax(0,1fr); } }
  ` }));

  // Activity codes of the station (DB "ActivityID" of the PLC program).
  const ACTIVITIES = [100, 101, 102, 103, 104, 105, 106, 110, 200, 201];
  const activity = n => ACTIVITIES.includes(n) ? T('hmi.cip.activity.a' + n) : n ? String(n) : '–';
  // `3 · Lye`; a program without a name in the catalogue is only a number.
  const program = (n, ctx) => { n = Number(n); return n ? [n, textOf('CipProgram', n, ctx)].filter(Boolean).join(' · ') : '–'; };
  const state = v => { const s = H.TP_STATES.find(x => x.value === Number(v)); return s ? L(s, 'text') : '–'; };
  const time = s => { const n = Math.max(0, Math.round(Number(s) || 0)); return `${Math.floor(n / 60)}:${String(n % 60).padStart(2, '0')}`; };

  function circuit(root, it, unit, ctx, { h, updaters }) {
    const o = it.object, v = a => ctx.value(tagOf(o, a))?.v, box = h('div', 'cip', undefined, root);
    const has = a => ctx.preview || ctx.tags?.get?.(tagOf(o, a))?.address;
    const head = h('div', 'cip-head', undefined, box); h('b', '', it.text, head);
    const status = h('span', '', '', head);
    // A choice is part of the preparation: not any more once the circuit is requested.
    const free = () => Number(v('State')) === IDLE && !requested(o, ctx);
    const choose = (attr, value, text, still) => ctx.write(tagOf(o, attr), value, { text: `${it.text}: ${text}`, still });

    // Program and machines.
    const left = h('div', '', undefined, box); h('div', 'ub-title', T('hmi.cip.program'), left);
    const pick = h('div', 'cip-pick', undefined, left), none = h('div', 'fp-note', '', left);
    let mask = null, programs = [];
    function drawPrograms() {
      const now = Number(v('Programs')) || 0;
      if (now === mask) return; mask = now;
      pick.textContent = ''; programs = [];
      for (let n = 1; n <= 16; n++) {
        if (!(now & (1 << (n - 1)))) continue;
        const b = h('button', 'fp-btn', '', pick);
        b.onclick = () => choose('Program', n, T('hmi.cip.choose_program', { program: program(n, ctx) }), free);
        programs.push([b, n]);
      }
      setText(none, programs.length ? '' : T('hmi.cip.no_programs')); none.hidden = !!programs.length;
    }
    const machines = [];
    for (let n = 1; has('With' + n); n++) {
      if (n === 1) { h('div', 'ub-title', T('hmi.cip.machines'), left); }
      const attr = 'With' + n, name = L(ctx.tags?.get?.(tagOf(o, attr)), 'description') || attr;
      const lab = h('label', 'fp-il cip-machine', undefined, left), cb = h('input', '', undefined, lab); cb.type = 'checkbox'; lab.append(' ' + name);
      const ok = () => free() && (yes(v(attr + '_En')) || yes(v(attr)));
      // The tick shows what the PLC has, not what was clicked.
      cb.onclick = ev => { ev.preventDefault(); const on = !yes(v(attr)); choose(attr, on, T(on ? 'hmi.cip.with' : 'hmi.cip.without', { machine: name }), ok); };
      machines.push([cb, attr, ok]);
    }

    // What the station does now.
    const mid = h('div', '', undefined, box); h('div', 'ub-title', T('hmi.cip.now'), mid);
    const now = h('div', 'cip-now', '', mid), table = h('table', 'fp-table', undefined, mid);
    const right = h('div', '', undefined, box); h('div', 'ub-title', T('hmi.cip.result'), right);
    const results = h('table', 'fp-table', undefined, right);
    const rows = [];
    const row = (parent, key, text) => { const tr = h('tr', '', undefined, parent); h('td', 'first', T('hmi.cip.' + key), tr); rows.push([h('td', 'n', '–', tr), text]); };
    const mine = () => yes(v('Selected')), active = () => [RUNNING, HELD].includes(Number(v('State')));
    row(table, 'program', () => active() ? program(v('ProgramActive'), ctx) : '–');
    row(table, 'station_step', () => mine() ? textOf('CipStationStep', v('StationStep'), ctx) || String(v('StationStep') ?? '–') : '–');
    row(table, 'elapsed', () => mine() ? time(v('Elapsed')) : '–');
    row(table, 'temp', () => mine() && v('TempSP') ? H.fmtValue(v('TempSP'), { decimals: 1 }) + ' °C' : '–');
    row(table, 'flip', () => active() && v('FlipStepNo') ? `${v('FlipStepNo')} (${time(v('FlipRemTime'))})` : '–');
    row(results, 'last', () => program(v('ProgramLast'), ctx));
    if (has('ProgramClean')) row(results, 'last_clean', () => program(v('ProgramClean'), ctx));
    if (unit && (ctx.preview || ctx.tags?.get?.(tagOf(unit, 'RemainTimeCleaned'))?.address)) row(results, 'cleaned', () => { const s = ctx.value(tagOf(unit, 'RemainTimeCleaned')); return s ? H.valueText(s, { duration: 'h' }, unit, ctx) : '–'; });

    updaters.push(() => {
      drawPrograms();
      const chosen = Number(v('Program')), ok = free(), s = Number(v('State'));
      for (const [b, n] of programs) { setText(b, program(n, ctx)); b.classList.toggle('on', n === chosen); b.setAttribute('aria-pressed', String(n === chosen)); b.disabled = !ok || !can(ctx, tagOf(o, 'Program'), n); }
      for (const [cb, attr, may] of machines) { cb.checked = yes(v(attr)); cb.disabled = !may() || !can(ctx, tagOf(o, attr), !cb.checked); }
      setText(status, s === IDLE && requested(o, ctx) ? T(mine() ? 'hmi.cip.selected' : 'hmi.cip.queued', { place: v('QueuePlace') || '–' }) : state(v('State')));
      const step = ctx.stepText?.(o, v('StepNo')) || '';
      // The station cleans; draining after that is the circuit itself.
      setText(now, mine() ? activity(Number(v('Activity'))) : active() ? [step, v('RemTime') > 0 && time(v('RemTime'))].filter(Boolean).join(' · ')
        : [RUNNING, HELD].includes(Number(v('StationState'))) ? T('hmi.cip.station_busy') : T('hmi.cip.not_active'));
      for (const [td, text] of rows) setText(td, text());
    });
  }

  H.CONTROLS.cip = (body, c, obj, ctx, tools) => {
    const list = phasesOf(obj, ctx, 'TP_CIP', c.phases);
    if (!list.length) tools.h('div', 'fp-note', T('hmi.cip.none'), body);
    for (const it of list) circuit(body, it, ctx.objects?.get?.(it.object)?.parent, ctx, tools);
  };

  H.BUILTIN_FACEPLATES['TP CIP'] = {
    title: '{object}', appliesTo: ['TP_CIP'], builtin: true, width: 940,
    sections: [{ controls: [{ id: 'c1', type: 'cip' }, { id: 'c2', type: 'unitboard', phaseTemplate: 'TP_CIP' }] }],
  };
})();
