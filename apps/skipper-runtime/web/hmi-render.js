// Skipper process displays: drawing code shared by the viewer (/hmi) and the editor (/hmi/edit).
//
// A display is JSON: { title, width, height, background, layers: [{id, name, visible, operator}],
// elements: [{id, type, layer, ...}] }. Layers are drawn in list order (first = bottom).
// Elements bind to objects and attributes by name; tag = "<object>.<attribute>".
// Nothing from a document is ever inserted as HTML: all text goes through textContent
// or setAttribute, and images must be embedded data: URLs (checked by the server too).
//
// Texts a person reads (titles, labels, button and menu texts, layer names) can carry
// translations in `<field>_i18n`, e.g. { text: 'Open', text_i18n: { nl: 'Openen' } };
// `L(obj, 'text')` picks the user's language and falls back to the base text.
'use strict';
window.SkipperHMI = (() => {
  const NS = 'http://www.w3.org/2000/svg';

  // ---- Colours: @name is a colour of the theme (hmi-theme.js), one per meaning ----
  const { css, hex, ink, isRef } = window.SkipperTheme;
  const C = {
    bg: '@background', line: '@line', dark: '#30353b', fill: '@equipment', on: '@active', off: '@inactive',
    text: '@text', muted: '@muted', field: '@field', border: '@border', shade: '@shade', level: '@level',
    requested: '@requested', paused: '@paused', fault: '@fault', bad: '@bad', manual: '@manual',
    alarm1: '#d4202a', alarm2: '#e8780c', alarm3: '#e6c700', alarm4: '#2f6fb5', select: '#2a7de1',
  };
  // Pipe media: colour (and pattern) of a line with `medium`, unless it has its own stroke.
  const MEDIA = {
    product: { color: '@product' }, cip: { color: '@cip' }, water: { color: '@water' },
    steam: { color: '@steam' }, signal: { color: '@signal', dash: '4 3' },
  };

  // Text on a status colour; on a fixed colour it has always been white.
  const inkOn = c => isRef(c) ? ink(c) : '#ffffff';

  // Translated text of a document field (see the header), base text without I18n.
  const L = (o, f) => !o ? '' : window.I18n ? I18n.text(o, f) : (o[f] ?? '');
  const lbl = L; // for functions where L is the label settings
  const T = (k, p) => window.I18n ? I18n.t(k, p) : k;

  // ---- Built-in symbols (an engineer can copy one and change it in the editor) ----
  // Shapes use the symbol's own w×h box. fill/stroke "state" = colour of the current state.
  // States: first rule whose conditions all hold wins; `default` when none holds.
  const BUILTIN_SYMBOLS = {
    'Klep': {
      title: 'Valve (on/off)', title_i18n: { nl: 'Klep (aan/uit)' }, w: 40, h: 26, faceplate: 'Klep', builtin: true,
      shapes: [
        { id: 's1', type: 'line', points: [[0, 0], [20, 13], [0, 26]], closed: true, fill: 'state', stroke: C.line, sw: 1.5 },
        { id: 's2', type: 'line', points: [[40, 0], [20, 13], [40, 26]], closed: true, fill: 'state', stroke: C.line, sw: 1.5 },
      ],
      states: [
        { name: 'storing', when: [{ attr: 'IsOpen', op: '==', value: true }, { attr: 'IsDicht', op: '==', value: true }], fill: C.fault, blink: true },
        { name: 'open', when: [{ attr: 'IsOpen', op: '==', value: true }], fill: C.on },
        { name: 'loopt', when: [{ attr: 'Open', op: '==', value: true }, { attr: 'IsOpen', op: '!=', value: true }], fill: C.fill, blink: true },
        { name: 'dicht', when: [], fill: C.off },
      ],
    },
    'Regelklep': {
      title: 'Control valve', title_i18n: { nl: 'Regelklep' }, w: 40, h: 44, faceplate: 'Meting', builtin: true,
      shapes: [
        { id: 's1', type: 'line', points: [[0, 18], [20, 31], [0, 44]], closed: true, fill: 'state', stroke: C.line, sw: 1.5 },
        { id: 's2', type: 'line', points: [[40, 18], [20, 31], [40, 44]], closed: true, fill: 'state', stroke: C.line, sw: 1.5 },
        { id: 's3', type: 'line', points: [[20, 31], [20, 10]], stroke: C.line, sw: 1.5 },
        { id: 's4', type: 'ellipse', x: 10, y: 0, w: 20, h: 12, fill: C.fill, stroke: C.line, sw: 1.5 },
      ],
      states: [{ name: 'normaal', when: [], fill: C.fill }],
    },
    'Pomp': {
      title: 'Pump', title_i18n: { nl: 'Pomp' }, w: 40, h: 40, faceplate: 'Motor', builtin: true,
      shapes: [
        { id: 's1', type: 'ellipse', x: 0, y: 0, w: 40, h: 40, fill: 'state', stroke: C.line, sw: 1.5 },
        { id: 's2', type: 'line', points: [[20, 2], [39, 20], [20, 38]], stroke: 'state-inv', sw: 1.5 },
      ],
      states: [
        { name: 'storing', when: [{ attr: 'Storing', op: '==', value: true }], fill: C.fault, blink: true },
        { name: 'draait', when: [{ attr: 'Draait', op: '==', value: true }], fill: C.on },
        { name: 'stil', when: [], fill: C.off },
      ],
    },
    'Motor': {
      title: 'Motor', title_i18n: { nl: 'Motor' }, w: 36, h: 36, faceplate: 'Motor', builtin: true,
      shapes: [
        { id: 's1', type: 'ellipse', x: 0, y: 0, w: 36, h: 36, fill: 'state', stroke: C.line, sw: 1.5 },
        { id: 's2', type: 'text', x: 18, y: 23, text: 'M', size: 15, color: 'state-inv', anchor: 'middle', bold: true },
      ],
      states: [
        { name: 'storing', when: [{ attr: 'Storing', op: '==', value: true }], fill: C.fault, blink: true },
        { name: 'draait', when: [{ attr: 'Draait', op: '==', value: true }], fill: C.on },
        { name: 'stil', when: [], fill: C.off },
      ],
    },
    'Roerwerk': {
      title: 'Agitator', title_i18n: { nl: 'Roerwerk' }, w: 40, h: 60, faceplate: 'Motor', builtin: true,
      shapes: [
        { id: 's1', type: 'line', points: [[20, 14], [20, 52]], stroke: C.line, sw: 2 },
        { id: 's2', type: 'line', points: [[6, 52], [34, 52]], stroke: C.line, sw: 3 },
        { id: 's3', type: 'ellipse', x: 10, y: 0, w: 20, h: 16, fill: 'state', stroke: C.line, sw: 1.5 },
      ],
      states: [
        { name: 'storing', when: [{ attr: 'Storing', op: '==', value: true }], fill: C.fault, blink: true },
        { name: 'draait', when: [{ attr: 'Draait', op: '==', value: true }], fill: C.on },
        { name: 'stil', when: [], fill: C.off },
      ],
    },
    'Tank': {
      title: 'Tank (vertical)', title_i18n: { nl: 'Tank (staand)' }, w: 100, h: 180, faceplate: 'Tank', builtin: true,
      shapes: [
        { id: 's1', type: 'rect', x: 0, y: 0, w: 100, h: 180, rx: 22, fill: C.fill, stroke: C.line, sw: 2 },
      ],
      level: { attr: 'Niveau', min: 0, max: 100, inset: 6, fill: C.level },
      states: [{ name: 'normaal', when: [], fill: C.fill }],
    },
    'Silo': {
      title: 'Silo / cone tank', title_i18n: { nl: 'Silo / kegeltank' }, w: 100, h: 200, faceplate: 'Tank', builtin: true,
      shapes: [
        { id: 's1', type: 'line', points: [[0, 10], [10, 0], [90, 0], [100, 10], [100, 150], [56, 200], [44, 200], [0, 150]], closed: true, fill: C.fill, stroke: C.line, sw: 2 },
      ],
      level: { attr: 'Niveau', min: 0, max: 100, inset: 8, fill: C.level },
      states: [{ name: 'normaal', when: [], fill: C.fill }],
    },
    'Warmtewisselaar': {
      title: 'Heat exchanger', title_i18n: { nl: 'Warmtewisselaar' }, w: 80, h: 40, builtin: true,
      shapes: [
        { id: 's1', type: 'rect', x: 0, y: 0, w: 80, h: 40, rx: 4, fill: C.fill, stroke: C.line, sw: 1.5 },
        { id: 's2', type: 'line', points: [[0, 40], [20, 6], [40, 34], [60, 6], [80, 40]], stroke: C.line, sw: 1.2 },
      ],
      states: [{ name: 'normaal', when: [], fill: C.fill }],
    },
    'Instrument': {
      title: 'Instrument (bubble)', title_i18n: { nl: 'Instrument (bol)' }, w: 44, h: 44, faceplate: 'Meting', builtin: true,
      shapes: [
        { id: 's1', type: 'ellipse', x: 0, y: 0, w: 44, h: 44, fill: 'state', stroke: C.line, sw: 1.5 },
        { id: 's2', type: 'line', points: [[0, 22], [44, 22]], stroke: C.line, sw: 1 },
      ],
      states: [
        { name: 'storing', when: [{ attr: 'Storing', op: '==', value: true }], fill: C.fault },
        { name: 'normaal', when: [], fill: C.off },
      ],
    },
    'Filter': {
      title: 'Filter', w: 40, h: 40, builtin: true,
      shapes: [
        { id: 's1', type: 'line', points: [[20, 0], [40, 20], [20, 40], [0, 20]], closed: true, fill: C.fill, stroke: C.line, sw: 1.5 },
        { id: 's2', type: 'line', points: [[20, 0], [20, 40]], stroke: C.line, sw: 1, dash: '3 2' },
      ],
      states: [{ name: 'normaal', when: [], fill: C.fill }],
    },
    'Schakelaar': {
      title: 'Switch / indication', title_i18n: { nl: 'Schakelaar / melding' }, w: 24, h: 24, builtin: true,
      shapes: [{ id: 's1', type: 'rect', x: 0, y: 0, w: 24, h: 24, rx: 3, fill: 'state', stroke: C.line, sw: 1.5 }],
      states: [
        { name: 'aan', when: [{ attr: 'Signaal', op: '==', value: true }], fill: C.on },
        { name: 'uit', when: [], fill: C.off },
      ],
    },
    // Transfer between a tank and a line (PLC "xfer"), drawn where the tank's vertical
    // line crosses the line. ▽ = into the tank, △ = out of the tank. The badge shows
    // the order/priority number when it is not 0.
    'Xfer in': {
      title: 'Transfer into tank (▽)', title_i18n: { nl: 'Xfer naar tank (▽)' }, w: 20, h: 20, faceplate: 'Xfer', builtin: true,
      shapes: [
        { id: 's1', type: 'rect', x: 0, y: 0, w: 20, h: 20, rx: 2, fill: 'state', stroke: C.line, sw: 1 },
        { id: 's2', type: 'line', points: [[5, 6], [15, 6], [10, 15]], closed: true, fill: 'none', stroke: 'state-inv', sw: 1.4 },
      ],
      badge: { attr: 'Volgorde' },
      states: [
        { name: 'storing', when: [{ attr: 'Storing', op: '==', value: true }], fill: C.fault, blink: true },
        { name: 'actief', when: [{ attr: 'Actief', op: '==', value: true }], fill: C.on },
        { name: 'gevraagd', when: [{ attr: 'Gevraagd', op: '==', value: true }], fill: C.requested, blink: true },
        { name: 'vrij', when: [], fill: C.off },
      ],
    },
    'Xfer uit': {
      title: 'Transfer out of tank (△)', title_i18n: { nl: 'Xfer uit tank (△)' }, w: 20, h: 20, faceplate: 'Xfer', builtin: true,
      shapes: [
        { id: 's1', type: 'rect', x: 0, y: 0, w: 20, h: 20, rx: 2, fill: 'state', stroke: C.line, sw: 1 },
        { id: 's2', type: 'line', points: [[5, 14], [15, 14], [10, 5]], closed: true, fill: 'none', stroke: 'state-inv', sw: 1.4 },
      ],
      badge: { attr: 'Volgorde' },
      states: [
        { name: 'storing', when: [{ attr: 'Storing', op: '==', value: true }], fill: C.fault, blink: true },
        { name: 'actief', when: [{ attr: 'Actief', op: '==', value: true }], fill: C.on },
        { name: 'gevraagd', when: [{ attr: 'Gevraagd', op: '==', value: true }], fill: C.requested, blink: true },
        { name: 'vrij', when: [], fill: C.off },
      ],
    },
  };

  // ---- ISA-88 phase states and commands: defaults, every number can be changed per faceplate ----
  const ISA88_STATES = [
    { value: 0, text: 'Idle' }, { value: 1, text: 'Running' }, { value: 2, text: 'Complete' },
    { value: 3, text: 'Pausing' }, { value: 4, text: 'Paused' }, { value: 5, text: 'Holding' },
    { value: 6, text: 'Held' }, { value: 7, text: 'Restarting' }, { value: 8, text: 'Stopping' },
    { value: 9, text: 'Stopped' }, { value: 10, text: 'Aborting' }, { value: 11, text: 'Aborted' },
  ];
  const ISA88_COMMANDS = [
    { text: 'Start', value: 1, allowedIn: [0], confirm: true, interlocked: true },
    { text: 'Pause', text_i18n: { nl: 'Pauze' }, value: 3, allowedIn: [1] },
    { text: 'Resume', text_i18n: { nl: 'Hervat' }, value: 4, allowedIn: [4] },
    { text: 'Hold', value: 5, allowedIn: [1, 4] },
    { text: 'Restart', value: 6, allowedIn: [6] },
    { text: 'Stop', value: 2, allowedIn: [1, 4, 6], confirm: true },
    { text: 'Abort', value: 7, allowedIn: [1, 3, 4, 5, 6, 7, 8, 9], confirm: true, danger: true },
    { text: 'Reset', value: 8, allowedIn: [2, 9, 11] },
  ];

  // ---- PLC programs with unit blocks (docs/plc-units.md): the phase status word is _STD_PLI_Stat read as WORD,
  // the command is CtrlID << 16 (operator id in the low word). See skipper-step7 units.
  const TP_STATES = [
    { value: 512, text: 'Idle' }, { value: 1152, text: 'Running' }, { value: 2048, text: 'Complete' },
    { value: 4224, text: 'Held' }, { value: 8192, text: 'Aborted' }, { value: 16384, text: 'Stopped' },
  ];
  const TP_COMMANDS = [
    { text: 'Start', value: 65536, allowedIn: [512], confirm: true, interlocked: true },
    { text: 'Hold', value: 262144, allowedIn: [1152] },
    { text: 'Restart', value: 524288, allowedIn: [4224] },
    { text: 'Finalize', value: 2097152, allowedIn: [1152, 4224], confirm: true },
    { text: 'Stop', value: 4194304, allowedIn: [1152, 4224], confirm: true },
    { text: 'Abort', value: 1048576, allowedIn: [1152, 4224], confirm: true, danger: true },
    { text: 'Reset', value: 131072, allowedIn: [2048, 8192, 16384] },
  ];
  const tpPhase = (label, nl, p) => ({ label, label_i18n: { nl }, stateAttr: p + '_State', commandAttr: p + '_C',
    states: TP_STATES, commands: TP_COMMANDS, interlocks: [
      { text: 'No interlock', text_i18n: { nl: 'Geen interlock' }, when: [{ attr: p + '_IL', op: '==', value: false }] },
      { text: 'No running fault', text_i18n: { nl: 'Geen running fault' }, when: [{ attr: p + '_RF', op: '==', value: false }] }] });

  // ---- Built-in faceplates ----
  const BUILTIN_FACEPLATES = {
    'Klep': {
      title: '{object}', appliesTo: ['Klep'], builtin: true,
      menu: [
        { text: 'Command open', text_i18n: { nl: 'Open sturen' }, attr: 'Open', value: true, confirm: false },
        { text: 'Command closed', text_i18n: { nl: 'Dicht sturen' }, attr: 'Open', value: false, confirm: false },
      ],
      sections: [
        { title: 'Status', controls: [
          { id: 'c1', type: 'state', label: 'Position', label_i18n: { nl: 'Stand' }, attrs: ['IsOpen', 'IsDicht'], map: [
            { when: [{ attr: 'IsOpen', op: '==', value: true }, { attr: 'IsDicht', op: '==', value: true }], text: 'Fault: both end positions', text_i18n: { nl: 'Storing: beide eindstanden' }, color: C.fault },
            { when: [{ attr: 'IsOpen', op: '==', value: true }], text: 'Open' },
            { when: [{ attr: 'IsDicht', op: '==', value: true }], text: 'Closed', text_i18n: { nl: 'Dicht' } },
            { when: [], text: 'Travelling / unknown', text_i18n: { nl: 'Loopt / onbekend' } }] },
          { id: 'c2', type: 'state', label: 'Command', label_i18n: { nl: 'Stuursignaal' }, attrs: ['Open'], map: [{ when: [{ attr: 'Open', op: '==', value: true }], text: 'Open' }, { when: [], text: 'Closed', text_i18n: { nl: 'Dicht' } }] },
        ] },
        { title: 'Control', title_i18n: { nl: 'Bediening' }, controls: [
          { id: 'c3', type: 'buttons', label: 'Command', label_i18n: { nl: 'Sturen' }, buttons: [
            { text: 'Open', attr: 'Open', value: true, activeWhen: [{ attr: 'Open', op: '==', value: true }] },
            { text: 'Close', text_i18n: { nl: 'Dicht' }, attr: 'Open', value: false, activeWhen: [{ attr: 'Open', op: '!=', value: true }] }] },
        ] },
        { title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id: 'c4', type: 'alarms' }] },
      ],
    },
    'Motor': {
      title: '{object}', appliesTo: ['Motor', 'Pomp'], builtin: true,
      menu: [{ text: 'Start', attr: 'Start', value: true, confirm: true }, { text: 'Stop', attr: 'Start', value: false, confirm: true }],
      sections: [
        { title: 'Status', controls: [
          { id: 'c1', type: 'state', label: 'State', label_i18n: { nl: 'Toestand' }, attrs: ['Draait', 'Storing'], map: [
            { when: [{ attr: 'Storing', op: '==', value: true }], text: 'Fault', text_i18n: { nl: 'Storing' }, color: C.fault },
            { when: [{ attr: 'Draait', op: '==', value: true }], text: 'Running', text_i18n: { nl: 'Draait' } }, { when: [], text: 'Stopped', text_i18n: { nl: 'Stil' } }] },
          { id: 'c2', type: 'value', label: 'Speed', label_i18n: { nl: 'Toerental' }, attr: 'Toerental', decimals: 0 },
          { id: 'c3', type: 'value', label: 'Flow', label_i18n: { nl: 'Debiet' }, attr: 'Debiet', decimals: 1 },
        ] },
        { title: 'Control', title_i18n: { nl: 'Bediening' }, controls: [
          { id: 'c4', type: 'buttons', label: 'Motor', buttons: [
            { text: 'Start', attr: 'Start', value: true, confirm: true, activeWhen: [{ attr: 'Start', op: '==', value: true }] },
            { text: 'Stop', attr: 'Start', value: false, confirm: true, activeWhen: [{ attr: 'Start', op: '!=', value: true }] }] },
        ] },
        { title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id: 'c5', type: 'alarms' }, { id: 'c6', type: 'trend', attrs: ['Toerental', 'Debiet'] }] },
      ],
    },
    'Tank': {
      title: '{object}', appliesTo: ['Tank'], builtin: true,
      sections: [
        { title: 'Values', title_i18n: { nl: 'Waarden' }, controls: [
          { id: 'c1', type: 'value', label: 'Level', label_i18n: { nl: 'Niveau' }, attr: 'Niveau', decimals: 1 },
          { id: 'c2', type: 'value', label: 'Temperature', label_i18n: { nl: 'Temperatuur' }, attr: 'Temp', decimals: 1 },
          { id: 'c3', type: 'value', label: 'Product', attr: 'Product' },
        ] },
        { title: 'Phases (ISA-88)', title_i18n: { nl: 'Fasen (ISA-88)' }, controls: [
          { id: 'c4', type: 'phase', label: 'Phase', label_i18n: { nl: 'Fase' }, stateAttr: 'FaseStatus', commandAttr: 'FaseCommando' },
        ] },
        { title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id: 'c5', type: 'alarms' }, { id: 'c6', type: 'trend', attrs: ['Niveau', 'Temp'] }] },
      ],
    },
    'Meting': {
      title: '{object}', appliesTo: ['Meting'], builtin: true,
      sections: [
        { title: 'Value', title_i18n: { nl: 'Waarde' }, controls: [{ id: 'c1', type: 'value', label: 'Measured value', label_i18n: { nl: 'Meetwaarde' }, attr: 'PV', decimals: 2, big: true }] },
        { title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id: 'c2', type: 'alarms' }, { id: 'c3', type: 'trend', attrs: ['PV'] }] },
      ],
    },
    'Xfer': {
      title: '{object}', appliesTo: ['Xfer'], builtin: true,
      menu: [
        { text: 'Request', text_i18n: { nl: 'Aanvragen' }, attr: 'Gevraagd', value: true },
        { text: 'Release', text_i18n: { nl: 'Vrijgeven' }, attr: 'Gevraagd', value: false },
      ],
      sections: [
        { title: 'Status', controls: [
          { id: 'c1', type: 'state', label: 'Transfer', label_i18n: { nl: 'Xfer' }, map: [
            { when: [{ attr: 'Storing', op: '==', value: true }], text: 'Fault', text_i18n: { nl: 'Storing' }, color: C.fault },
            { when: [{ attr: 'Actief', op: '==', value: true }], text: 'Active', text_i18n: { nl: 'Actief' }, color: C.on },
            { when: [{ attr: 'Gevraagd', op: '==', value: true }], text: 'Requested', text_i18n: { nl: 'Gevraagd' } },
            { when: [], text: 'Free', text_i18n: { nl: 'Vrij' } }] },
          { id: 'c2', type: 'value', label: 'Order', label_i18n: { nl: 'Volgorde' }, attr: 'Volgorde', decimals: 0 },
          { id: 'c3', type: 'state', label: 'Tank', map: [
            { when: [{ attr: 'Vrij', op: '==', value: false }], text: 'Not available', text_i18n: { nl: 'Niet beschikbaar' }, color: C.alarm2 },
            { when: [], text: 'Available', text_i18n: { nl: 'Beschikbaar' } }] },
        ] },
        { title: 'Control', title_i18n: { nl: 'Bediening' }, controls: [
          { id: 'c4', type: 'buttons', label: 'Transfer', label_i18n: { nl: 'Xfer' }, buttons: [
            { text: 'Request', text_i18n: { nl: 'Aanvragen' }, attr: 'Gevraagd', value: true, activeWhen: [{ attr: 'Gevraagd', op: '==', value: true }] },
            { text: 'Release', text_i18n: { nl: 'Vrijgeven' }, attr: 'Gevraagd', value: false, confirm: true, activeWhen: [{ attr: 'Gevraagd', op: '!=', value: true }] }] },
        ] },
      ],
    },
    // Transfer: status from the _USR_Xfer struct in the tank DB. Requesting is
    // the Acquire command (toggle, 16384 << 16) on Commando, which is read-only until
    // the template allows writing.
    'TP Xfer': {
      title: '{object}', appliesTo: ['TP_Xfer'], builtin: true,
      sections: [
        { title: 'Status', controls: [
          { id: 'c1', type: 'state', label: 'Transfer', label_i18n: { nl: 'Xfer' }, map: [
            { when: [{ attr: 'Storing', op: '==', value: true }], text: 'Fault', text_i18n: { nl: 'Storing' }, color: C.fault },
            { when: [{ attr: 'Held', op: '==', value: true }], text: 'Held', color: C.paused },
            { when: [{ attr: 'Actief', op: '==', value: true }], text: 'Active', text_i18n: { nl: 'Actief' }, color: C.on },
            { when: [{ attr: 'Geselecteerd', op: '==', value: true }], text: 'Selected', text_i18n: { nl: 'Geselecteerd' } },
            { when: [{ attr: 'Gevraagd', op: '==', value: true }], text: 'Queued', text_i18n: { nl: 'Gevraagd (queue)' } },
            { when: [], text: 'Free', text_i18n: { nl: 'Vrij' } }] },
          { id: 'c2', type: 'value', label: 'Order', label_i18n: { nl: 'Volgorde' }, attr: 'Volgorde', decimals: 0 },
          { id: 'c3', type: 'state', label: 'Interlock', map: [
            { when: [{ attr: 'Interlock', op: '==', value: true }], text: 'Interlocked', text_i18n: { nl: 'Vergrendeld' }, color: C.alarm2 },
            { when: [], text: 'Free', text_i18n: { nl: 'Vrij' } }] },
          { id: 'c4', type: 'value', label: 'Amount', label_i18n: { nl: 'Hoeveelheid' }, attr: 'Hoeveelheid', decimals: 0 },
          { id: 'c5', type: 'value', label: 'Target', label_i18n: { nl: 'Doel' }, attr: 'Doel', decimals: 0 },
          { id: 'c6', type: 'value', label: 'Allocated (batch id)', label_i18n: { nl: 'Gealloceerd (batch-id)' }, attr: 'Gealloceerd', decimals: 0 },
        ] },
        { title: 'Control', title_i18n: { nl: 'Bediening' }, controls: [
          { id: 'c7', type: 'buttons', label: 'Transfer', label_i18n: { nl: 'Xfer' }, buttons: [
            { text: 'Request / release', text_i18n: { nl: 'Aanvragen / vrijgeven' }, attr: 'Commando', value: 1073741824, confirm: true }] },
        ] },
      ],
    },
    'TP Tank': {
      title: '{object}', appliesTo: ['TP_Tank'], builtin: true, tabs: true, width: 520,
      sections: [
        { title: 'Values', title_i18n: { nl: 'Waarden' }, controls: [
          { id: 'c1', type: 'value', label: 'Level', label_i18n: { nl: 'Niveau' }, attr: 'Level', decimals: 1 },
          { id: 'c2', type: 'value', label: 'Volume', attr: 'Volume', decimals: 0 },
          { id: 'c3', type: 'value', label: 'Weight', label_i18n: { nl: 'Gewicht' }, attr: 'Weight', decimals: 0 },
          { id: 'c4', type: 'value', label: 'Temperature', label_i18n: { nl: 'Temperatuur' }, attr: 'Temp', decimals: 1 },
          { id: 'c5', type: 'value', label: 'Material', label_i18n: { nl: 'Materiaal' }, attr: 'MaterialID', decimals: 0 },
          { id: 'c6', type: 'value', label: 'Batch id', label_i18n: { nl: 'Batch-id' }, attr: 'BatchID', decimals: 0 },
          { id: 'c7', type: 'value', label: 'Work id', label_i18n: { nl: 'Work-id' }, attr: 'WorkID', decimals: 0 },
          { id: 'c13', type: 'value', label: 'Cleaned time left', label_i18n: { nl: 'Schoontijd' }, attr: 'RemainTimeCleaned', duration: 'h' },
          { id: 'c14', type: 'value', label: 'Product time', label_i18n: { nl: 'Producttijd' }, attr: 'ActualProductTime', duration: 'min' },
          { id: 'c8', type: 'value', label: 'Fill step', label_i18n: { nl: 'Stap vullen' }, attr: 'Fill_StepNo', steptext: true },
          { id: 'c9', type: 'value', label: 'Empty step', label_i18n: { nl: 'Stap legen' }, attr: 'Empt_StepNo', steptext: true },
        ] },
        { title: 'Phases', title_i18n: { nl: 'Fasen' }, controls: [
          { id: 'c10', type: 'phaselist', states: TP_STATES, commands: TP_COMMANDS, phases: [tpPhase('Fill', 'Vullen', 'Fill'), tpPhase('Empty', 'Legen', 'Empt'), tpPhase('Agitate', 'Roeren', 'Agit')] },
        ] },
        { title: 'Graph', title_i18n: { nl: 'Grafiek' }, controls: [{ id: 'c12', type: 'trend', inline: true, attrs: ['Level', 'Temp', 'Empt_StepNo'], step: 'Fill_StepNo', span_s: 28800 }] },
        { title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id: 'c11', type: 'alarms' }] },
      ],
    },
    'TP Lijn': {
      title: '{object}', appliesTo: ['TP_Lijn'], builtin: true, tabs: true, width: 560,
      sections: [
        { title: 'Production', title_i18n: { nl: 'Productie' }, controls: [
          { id: 'c1', type: 'value', label: 'Step', label_i18n: { nl: 'Stap' }, attr: 'Prod_StepNo', steptext: true },
          { id: 'c2', type: 'value', label: 'Material', label_i18n: { nl: 'Materiaal' }, attr: 'MaterialID', decimals: 0 },
          { id: 'c3', type: 'value', label: 'Batch id', label_i18n: { nl: 'Batch-id' }, attr: 'BatchID', decimals: 0 },
          { id: 'c4', type: 'routes', label: 'Source', label_i18n: { nl: 'Bron' }, pattern: '*_{object}_Xfer', select: 'Commando', selectValue: 1073741824, deselectValue: 1073741824, checked: 'Acquired', prio: 'Volgorde', active: 'Actief', available: [{ attr: 'Interlock', op: '==', value: false }] },
          { id: 'c5', type: 'routes', label: 'Destination', label_i18n: { nl: 'Bestemming' }, pattern: '{object}_*_Xfer', select: 'Commando', selectValue: 1073741824, deselectValue: 1073741824, checked: 'Acquired', prio: 'Volgorde', active: 'Actief', available: [{ attr: 'Interlock', op: '==', value: false }] },
        ] },
        { title: 'Phases', title_i18n: { nl: 'Fasen' }, controls: [
          { id: 'c6', type: 'phaselist', states: TP_STATES, commands: TP_COMMANDS, phases: [tpPhase('Production', 'Productie', 'Prod')] },
        ] },
        { title: 'Graph', title_i18n: { nl: 'Grafiek' }, controls: [{ id: 'c8', type: 'trend', inline: true, attrs: ['MaterialID', 'BatchID'], step: 'Prod_StepNo', span_s: 28800 }] },
        { title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id: 'c7', type: 'alarms' }] },
      ],
    },
    // A line (route) in the style of the tank/line matrix: sources and destinations are
    // the transfers named <from>_<to>_Xfer as in the PLC: sources *_<line>_Xfer, destinations <line>_*_Xfer.
    'Lijn': {
      title: '{object}', appliesTo: ['Lijn'], builtin: true, tabs: true, width: 560,
      sections: [
        { title: 'Production', title_i18n: { nl: 'Productie' }, controls: [
          { id: 'c1', type: 'value', label: 'Step', label_i18n: { nl: 'Stap' }, attr: 'Status', steptext: true },
          { id: 'c2', type: 'value', label: 'Product', attr: 'Product' },
          { id: 'c3', type: 'value', label: 'Flow', label_i18n: { nl: 'Debiet' }, attr: 'Debiet', decimals: 0 },
          { id: 'c4', type: 'value', label: 'Total', label_i18n: { nl: 'Totaal' }, attr: 'Totaal', decimals: 0 },
          { id: 'c5', type: 'routes', label: 'Source', label_i18n: { nl: 'Bron' }, pattern: '*_{object}_Xfer', select: 'Gevraagd', prio: 'Volgorde', active: 'Actief', available: [{ attr: 'Vrij', op: '==', value: true }] },
          { id: 'c6', type: 'routes', label: 'Destination', label_i18n: { nl: 'Bestemming' }, pattern: '{object}_*_Xfer', select: 'Gevraagd', prio: 'Volgorde', active: 'Actief', available: [{ attr: 'Vrij', op: '==', value: true }] },
        ] },
        { title: 'Phases', title_i18n: { nl: 'Fasen' }, controls: [
          { id: 'c7', type: 'phaselist', phases: [
            { label: 'Production', label_i18n: { nl: 'Productie' }, stateAttr: 'FaseStatus', commandAttr: 'FaseCommando', interlocks: [
              { text: 'Emergency stop OK', text_i18n: { nl: 'Noodstop in orde' }, when: [{ attr: 'NoodstopOk', op: '==', value: true }] },
              { text: 'No valve fault', text_i18n: { nl: 'Geen klepfout' }, when: [{ attr: 'KleppenOk', op: '==', value: true }] },
              { text: 'Source available', text_i18n: { nl: 'Bron beschikbaar' }, when: [{ attr: 'BronOk', op: '==', value: true }] },
              { text: 'Destination available', text_i18n: { nl: 'Bestemming beschikbaar' }, when: [{ attr: 'BestemmingOk', op: '==', value: true }] }] },
            { label: 'CIP', stateAttr: 'CipStatus', commandAttr: 'CipCommando', interlocks: [
              { text: 'Emergency stop OK', text_i18n: { nl: 'Noodstop in orde' }, when: [{ attr: 'NoodstopOk', op: '==', value: true }] }] },
          ] },
        ] },
        { title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id: 'c8', type: 'alarms' }, { id: 'c9', type: 'trend', attrs: ['Debiet', 'Totaal', 'Status'] }] },
      ],
    },
  };

  // ---- helpers ----
  function el(name, attrs, parent) {
    const e = document.createElementNS(NS, name);
    for (const [k, v] of Object.entries(attrs || {})) if (v !== undefined && v !== null && v !== '') e.setAttribute(k, css(v));
    if (parent) parent.appendChild(e);
    return e;
  }
  // Attribute of an object; a name with a dot is already a full tag (another object's).
  function tagOf(obj, attr, map) { const a = String((map && map[attr]) || attr || ''); return obj && !a.includes('.') ? obj + '.' + a : a; }
  // Formula value (see hmi-expr.js): names resolve like attributes; missing → undefined.
  function evalExpr(src, obj, ctx, map) {
    if (!window.SkipperExpr) return undefined;
    try { return SkipperExpr.compile(src).run(n => { const s = ctx.value(tagOf(obj, n, map)); return s ? s.v : undefined; }); } catch { return undefined; }
  }
  function exprDeps(src, obj, map, d) { try { for (const n of window.SkipperExpr?.compile(src).names || []) d.add(tagOf(obj, n, map)); } catch { /* bad formula */ } }
  function num(v) { if (typeof v === 'boolean') return v ? 1 : 0; const n = Number(v); return Number.isFinite(n) ? n : NaN; }
  function same(a, b) {
    if (typeof a === 'boolean' || typeof b === 'boolean') return (a === true || a === 1 || a === 'true') === (b === true || b === 1 || b === 'true');
    if (typeof a === 'number' || typeof b === 'number') return num(a) === num(b);
    return String(a) === String(b);
  }
  // Conditions: [{attr | tag, op, value}], all must hold. Empty list = always.
  function test(conds, obj, ctx, map) {
    for (const c of conds || []) {
      if (c.expr !== undefined) { if (!window.SkipperExpr?.truthy(evalExpr(c.expr, obj, ctx, map))) return false; continue; }
      const tag = c.tag || tagOf(obj, c.attr, map);
      const s = ctx.value(tag); const v = s ? s.v : undefined;
      if (v === undefined || v === null) return false;
      switch (c.op || '==') {
        case '==': if (!same(v, c.value)) return false; break;
        case '!=': if (same(v, c.value)) return false; break;
        case '>': if (!(num(v) > num(c.value))) return false; break;
        case '<': if (!(num(v) < num(c.value))) return false; break;
        case '>=': if (!(num(v) >= num(c.value))) return false; break;
        case '<=': if (!(num(v) <= num(c.value))) return false; break;
        default: return false;
      }
    }
    return true;
  }
  // A duration as hours:minutes, with days in front past 24 h ("2d 03:15").
  // `unit` is what the value counts: 's', 'min' or 'h'.
  function fmtDuration(v, unit) {
    const min = Math.round(unit === 'h' ? v * 60 : unit === 's' ? v / 60 : v);
    const neg = min < 0, m = Math.abs(min);
    const d = Math.floor(m / 1440), hh = Math.floor((m % 1440) / 60), mm = m % 60;
    const hm = `${d ? String(hh).padStart(2, '0') : hh}:${String(mm).padStart(2, '0')}`;
    return (neg ? '-' : '') + (d ? `${d}d ${hm}` : hm);
  }
  function fmtValue(v, e) {
    if (v === null || v === undefined) return '–';
    if (e.duration && typeof v === 'number') return fmtDuration(v, e.duration);
    if (typeof v === 'boolean') return v ? (e.onText ? L(e, 'onText') : T('common.on')) : (e.offText ? L(e, 'offText') : T('common.off'));
    if (typeof v === 'number') { const d = e.decimals ?? (Number.isInteger(v) ? 0 : 1); return v.toLocaleString(window.I18n ? I18n.locale : undefined, { minimumFractionDigits: d, maximumFractionDigits: d }); }
    return String(v);
  }
  // Value as text: value → text list, step text from the catalogue, or formatted.
  function valueText(smp, c, obj, ctx) {
    if (!smp || smp.v === null || smp.v === undefined) return '–';
    const m = (c.map || []).find(x => same(x.value, smp.v));
    if (m) return L(m, 'text');
    if (c.steptext && ctx.stepText) { const t = ctx.stepText(obj, smp.v); if (t) return `${fmtValue(smp.v, { decimals: 0 })} - ${t}`; }
    return fmtValue(smp.v, c);
  }
  function fill(template, vars) { return String(template ?? '').replace(/\{(\w+)\}/g, (m, k) => vars[k] ?? m); }
  function symbolOf(name, lib) { return (lib.symbols && lib.symbols[name]) || BUILTIN_SYMBOLS[name] || null; }
  function faceplateFor(obj, lib, objects, explicit) {
    const own = lib.faceplates || {}, all = Object.assign({}, BUILTIN_FACEPLATES, own);
    if (explicit && all[explicit]) return [explicit, all[explicit]];
    // Nearest template first, and at each one an own faceplate before a standard one.
    const o = objects?.get?.(obj), tpls = o?.templates?.length ? o.templates : o?.template ? [o.template] : [];
    for (const tpl of tpls) for (const set of [own, BUILTIN_FACEPLATES]) for (const n in set) if ((all[n].appliesTo || []).includes(tpl)) return [n, all[n]];
    return [null, null];
  }
  // Class (1 = most urgent) and colour of a priority; /alarms.js has the classes in use.
  const classOf = p => window.SkipperAlarms ? SkipperAlarms.classOf(p) : Math.min(4, Math.ceil((p || 999) / 250));
  const prioColor = p => window.SkipperAlarms ? SkipperAlarms.color(p) : C['alarm' + classOf(p)];
  function alarmPrio(obj, ctx) {
    const list = ctx.alarms ? ctx.alarms(obj) : [];
    if (!list.length) return null;
    return { prio: Math.min(...list.map(a => a.priority || 999)), unacked: list.some(a => a.phase !== 'active_acked') };
  }
  function bbox(e) {
    if (e.type === 'line') {
      const xs = e.points.map(p => p[0]), ys = e.points.map(p => p[1]);
      const x = Math.min(...xs), y = Math.min(...ys);
      return { x, y, w: Math.max(...xs) - x, h: Math.max(...ys) - y };
    }
    if (e.type === 'text') { const s = e.size || 14, w = (String(e.text || '').length || 1) * s * 0.55; const ax = e.anchor === 'middle' ? w / 2 : e.anchor === 'end' ? w : 0; return { x: e.x - ax, y: e.y - s, w, h: s * 1.25 }; }
    if (e.type === 'value') { const s = e.size || 14; return { x: e.x, y: e.y, w: e.w || 90, h: e.h || s + 10 }; }
    if (e.type === 'card') return { x: e.x || 0, y: e.y || 0, w: e.w || 190, h: cardHeight(e) };
    return { x: e.x || 0, y: e.y || 0, w: e.w || 0, h: e.h || 0 };
  }

  // ---- shapes (used for display elements and inside symbols) ----
  function shape(s, g, color) {
    const pick = v => v === 'state' ? color.fill : v === 'state-inv' ? color.inv : v;
    const common = { fill: pick(s.fill) || 'none', stroke: pick(s.stroke) || 'none', 'stroke-width': s.sw ?? 1, 'stroke-dasharray': s.dash, opacity: s.opacity };
    switch (s.type) {
      case 'rect': return el('rect', Object.assign({ x: s.x, y: s.y, width: Math.max(0, s.w), height: Math.max(0, s.h), rx: s.rx }, common), g);
      case 'ellipse': return el('ellipse', Object.assign({ cx: s.x + s.w / 2, cy: s.y + s.h / 2, rx: Math.max(0, s.w / 2), ry: Math.max(0, s.h / 2) }, common), g);
      case 'line': {
        const pts = (s.points || []).map(p => p.join(',')).join(' ');
        const n = el(s.closed ? 'polygon' : 'polyline', Object.assign({ points: pts, 'stroke-linejoin': 'round', 'stroke-linecap': s.pipe ? 'butt' : 'round' }, common, s.closed ? {} : { fill: 'none' }), g);
        return n;
      }
      case 'text': {
        const t = el('text', { x: s.x, y: s.y, fill: pick(s.color) || C.text, 'font-size': s.size || 14, 'text-anchor': s.anchor || 'start', 'font-weight': s.bold ? 700 : 400, 'font-family': 'system-ui, sans-serif' }, g);
        t.textContent = s.text ?? '';
        return t;
      }
    }
    return null;
  }

  // ---- symbol instance ----
  let clipSeq = 0;
  // Open or running is the colour `active` of the theme, or dark in a display with
  // `symbolStyle: 'isa101'`.
  const styleFill = (c, style) => style === 'isa101' && c === C.on ? C.dark : c;
  // Block-style marks: dots on the corners (alarm suppressed, manual, simulation, fault bit).
  const MARKS = { sup: ['#ff8000', 0, 0], man: ['#0000ff', 1, 0], sim: ['#ffffff', 0, 1], flt: ['#ffff00', 1, 1] };
  function drawMarks(e, g, sym, ctx, w, h) {
    if (ctx.editor || !e.object) return;
    for (const [k, attr] of Object.entries(sym.markers || {})) {
      const [color, x, y] = MARKS[k];
      if (test([{ attr, op: '==', value: true }], e.object, ctx, e.attrMap)) el('circle', { cx: x ? w + 3 : -3, cy: y ? h + 3 : -3, r: 2.5, fill: color, stroke: '#000', 'stroke-width': 0.7, class: 'hmi-mark' }, g);
    }
  }
  const triangle = (g, x, fill, cls) => el('polygon', { points: `${x - 5},-12 ${x + 5},-12 ${x},-3`, fill, stroke: '#000', 'stroke-width': 0.8, class: cls }, g);
  function drawSymbol(e, g, ctx) {
    const sym = symbolOf(e.symbol, ctx.lib);
    const w = e.w || sym?.w || 40, h = e.h || sym?.h || 40;
    if (!sym) { el('rect', { x: 0, y: 0, width: w, height: h, fill: 'none', stroke: C.bad, 'stroke-dasharray': '4 3' }, g); const t = el('text', { x: 2, y: 12, 'font-size': 10, fill: C.bad }, g); t.textContent = '? ' + (e.symbol || ''); return; }
    // Invisible hit area: a valve's bow-tie is only a point wide in the middle.
    el('rect', { x: 0, y: 0, width: w, height: h, fill: 'transparent', class: 'hmi-hit' }, g);
    const map = e.attrMap || {};
    let state = null;
    if (!ctx.editor) state = (sym.states || []).find(s => test(s.when, e.object, ctx, map)) || null;
    else state = (sym.states || [])[e.previewState ?? (sym.states || []).length - 1] || null;
    const badQ = !ctx.editor && e.object && sym.states?.some(s => (s.when || []).some(c => { const v = ctx.value(tagOf(e.object, c.attr, map)); return v && !v.good; }));
    const fillC = badQ ? C.bad : styleFill(state?.fill || C.fill, ctx.symbolStyle);
    const inv = fillC === C.dark ? '#ffffff' : C.line;
    const inner = el('g', { transform: `scale(${w / sym.w} ${h / sym.h})` }, g);
    // Tag letters and number for instrument bubbles (PT110311 -> PT / 110311); centred
    // text stays upright when the symbol is turned or mirrored.
    const tagParts = String(e.object || (ctx.editor ? 'XX000000' : '')).match(/^([A-Za-z]*)-?(.*)$/);
    const part = sh => {
      if (sh.showIn?.length && !sh.showIn.includes(state?.name)) return null; // e.g. the flow path of an open valve
      if (sh.type !== 'text') return shape(sh, inner, { fill: fillC, inv });
      const t = shape(Object.assign({}, sh, { text: fill(sh.text, { object: e.object || '', letters: tagParts?.[1] || '', number: tagParts?.[2] || '' }) }), inner, { fill: fillC, inv });
      if (sh.anchor === 'middle' && (e.rot || e.flip)) {
        // Tag letters and number turn back together, around the centre of the bubble.
        const tagged = /\{(letters|number)\}/.test(sh.text);
        const cx = tagged ? sym.w / 2 : sh.x, cy = tagged ? sym.h / 2 : sh.y - (sh.size || 14) * 0.36;
        t.setAttribute('transform', `translate(${cx} ${cy})${e.flip ? ' scale(-1 1)' : ''} rotate(${-(e.rot || 0)}) translate(${-cx} ${-cy})`);
      }
      return t;
    };
    // A configurable valve draws the lines set for this object (hmi-valve.js).
    const valve = sym.valve && window.SkipperHMI.valve;
    const shapes = valve ? valve.shapes(ctx.lib?.objects?.[e.object], state?.name === 'open') : sym.shapes;
    const lvShape = sym.level?.shape && sym.shapes.find(sh => sh.id === sym.level.shape);
    if (lvShape) {
      // Level fill clipped to the outline of the vessel; the other shapes stay visible on top.
      const lv = sym.level, s = ctx.editor ? { v: (lv.max - lv.min) * 0.6 + lv.min } : ctx.value(tagOf(e.object, lv.attr, map));
      const frac = s && s.v !== null && s.v !== undefined ? Math.max(0, Math.min(1, (num(s.v) - lv.min) / ((lv.max - lv.min) || 1))) : 0;
      const b = bbox(lvShape), ins = lv.inset || 0, ih = b.h - 2 * ins, id = 'hmi-clip-' + (++clipSeq);
      for (const sh of sym.shapes) {
        part(sh);
        if (sh !== lvShape) continue;
        shape(Object.assign({}, sh, { stroke: 'none' }), el('clipPath', { id }, inner), { fill: fillC, inv });
        if (frac > 0) el('rect', { x: b.x + ins, y: b.y + ins + ih * (1 - frac), width: b.w - 2 * ins, height: ih * frac, fill: lv.fill, 'clip-path': `url(#${id})` }, inner);
        shape(Object.assign({}, sh, { fill: 'none' }), inner, { fill: fillC, inv });
      }
    } else if (sym.level) {
      // Level fill behind the outline, clipped to the inset box.
      const lv = sym.level, s = ctx.editor ? { v: (lv.max - lv.min) * 0.6 + lv.min } : ctx.value(tagOf(e.object, lv.attr, map));
      const frac = s && s.v !== null && s.v !== undefined ? Math.max(0, Math.min(1, (num(s.v) - lv.min) / ((lv.max - lv.min) || 1))) : 0;
      for (const sh of sym.shapes) shape(Object.assign({}, sh, { fill: sh.fill === 'state' ? fillC : sh.fill }), inner, { fill: fillC, inv });
      const ih = sym.h - 2 * lv.inset;
      el('rect', { x: lv.inset, y: lv.inset + ih * (1 - frac), width: sym.w - 2 * lv.inset, height: ih * frac, fill: lv.fill, opacity: 0.85 }, inner);
    } else {
      for (const sh of shapes) part(sh);
    }
    drawMarks(e, g, sym, ctx, w, h);
    if (state?.blink && !ctx.editor) g.classList.add('hmi-blink');
    if (sym.badge?.attr) {
      const b = ctx.editor ? null : ctx.value(tagOf(e.object, sym.badge.attr, map));
      if (b && b.v && num(b.v) !== 0) {
        const t = String(fmtValue(b.v, { decimals: 0 }));
        el('rect', { x: w - 1, y: h - 11, width: 6 + t.length * 6, height: 12, fill: '#ffffff', stroke: C.line, 'stroke-width': 0.8 }, g);
        const bt = el('text', { x: w + 2, y: h - 1.5, 'font-size': 10, fill: C.text, 'font-family': 'system-ui, sans-serif' }, g); bt.textContent = t;
      }
    }
    if (e.manualAttr && !ctx.editor && test([{ attr: e.manualAttr, op: '==', value: e.manualValue ?? true }], e.object, ctx, map)) {
      // Hand-mode marker: a small "H" box at the top right (ISA-101: show a deviation from normal).
      el('rect', { x: w - 2, y: -10, width: 12, height: 12, fill: C.manual }, g);
      const t = el('text', { x: w + 4, y: -0.5, 'font-size': 10, fill: '#fff', 'text-anchor': 'middle', 'font-weight': 700 }, g); t.textContent = 'H';
    }
  }

  // Tag label of a symbol/value: position below/above/left/right or free (dx, dy).
  function labelPos(e, w, h, cfg) {
    const L = e.label || {}, s = L.size || 12;
    if (L.pos === 'object') { const p = window.SkipperHMI.valve?.labelPos(cfg, w, h, s); if (p) return p; }
    if (L.pos !== 'custom' && (e.rot == 90 || e.rot == 270)) {
      // Quarter turn: place the label around the box as it looks on screen.
      const p = labelPos(Object.assign({}, e, { rot: 0 }), h, w);
      return { x: p.x + (w - h) / 2, y: p.y + (h - w) / 2, anchor: p.anchor };
    }
    switch (L.pos || 'below') {
      case 'above': return { x: w / 2, y: -5, anchor: 'middle' };
      case 'left': return { x: -6, y: h / 2 + s / 3, anchor: 'end' };
      case 'right': return { x: w + 6, y: h / 2 + s / 3, anchor: 'start' };
      case 'custom': return { x: L.dx ?? w / 2, y: L.dy ?? h + s + 2, anchor: L.anchor || 'middle' };
      default: return { x: w / 2, y: h + s + 2, anchor: 'middle' };
    }
  }
  function drawLabel(e, g, ctx, w, h) {
    const L = e.label || {};
    if (L.show === false) return;
    const text = fill(lbl(L, 'text') || '{object}', { object: e.object || '', description: lbl(ctx.objects?.get?.(e.object), 'description') });
    if (!text.trim()) return;
    const p = labelPos(e, w, h, ctx.lib?.objects?.[e.object]);
    const t = el('text', { x: p.x, y: p.y, 'font-size': L.size || 12, fill: L.color || C.text, 'text-anchor': p.anchor, 'font-family': 'system-ui, sans-serif', 'font-weight': L.bold ? 700 : 400, class: 'hmi-label', 'data-label': e.id }, g);
    t.textContent = text;
  }
  function drawAlarm(e, g, ctx, w) {
    if (ctx.editor || !e.object) return;
    const a = alarmPrio(e.object, ctx);
    const marked = e.type === 'symbol' && symbolOf(e.symbol, ctx.lib)?.markers;
    if (marked && ctx.selected?.(e.object)) triangle(g, w / 2 - (a?.unacked ? 6 : 0), '#0000ff', 'hmi-mark');
    if (!a) return;
    if (marked && a.unacked && ctx.symbolStyle !== 'isa101') { triangle(g, w / 2 + (ctx.selected?.(e.object) ? 6 : 0), '#ffff00', 'hmi-mark hmi-blink'); return; }
    // ISA-101 alarm indicator: shape in the colour of the priority, with the number of the class.
    const col = prioColor(a.prio);
    const ag = el('g', { transform: `translate(${-14} ${-14})`, class: a.unacked ? 'hmi-blink' : '' }, g);
    el('rect', { x: 0, y: 0, width: 14, height: 14, fill: col, stroke: '#000', 'stroke-width': 0.8 }, ag);
    const t = el('text', { x: 7, y: 11, 'font-size': 10, 'text-anchor': 'middle', fill: window.SkipperAlarms?.ink(col) || '#fff', 'font-weight': 700 }, ag); t.textContent = classOf(a.prio);
  }

  // ---- object card (tank, line, unit): title, status, level bar and rows of values ----
  const CARD_HEAD = 24;
  function cardHeight(e) { return e.h && e.h > CARD_HEAD ? Math.max(e.h, CARD_HEAD + 8) : CARD_HEAD + 8 + (e.rows || []).length * ((e.rowH || 20) + 2); }
  function drawCard(e, g, ctx) {
    const w = e.w || 190, h = cardHeight(e), rh = e.rowH || 20, fs = e.size || 11;
    const obj = e.object;
    el('rect', { x: 0, y: 0, width: w, height: h, rx: 3, fill: e.bg || C.field, stroke: C.border, 'stroke-width': 1 }, g);
    // Status indicator: colour from the status list (first match), grey otherwise.
    let stColor = C.shade;
    if (e.statusAttr && !ctx.editor) {
      const smp = ctx.value(tagOf(obj, e.statusAttr));
      const m = smp ? (e.statusMap || []).find(x => same(x.value, smp.v)) : null;
      if (m?.color) stColor = m.color; else if (smp && !smp.good) stColor = C.bad;
    } else if (ctx.editor && e.statusAttr) stColor = (e.statusMap || [])[0]?.color || stColor;
    el('rect', { x: 6, y: 6, width: 7, height: 13, fill: stColor }, g);
    const title = el('text', { x: 18, y: 17, 'font-size': fs + 1, 'font-weight': 700, fill: C.text, 'font-family': 'system-ui, sans-serif' }, g);
    title.textContent = fill(L(e, 'title') || '{object}', { object: obj || '', description: L(ctx.objects?.get?.(obj), 'description') });
    // Optional value in the header, right-aligned (a line card: "L201 ... 7,750 kg").
    const hv = e.headValue;
    if (hv?.attr) {
      const smp = ctx.editor ? null : ctx.value(tagOf(obj, hv.attr));
      const unit = hv.unit ?? ctx.tags?.get?.(tagOf(obj, hv.attr))?.unit ?? '';
      const t = el('text', { x: w - 6, y: 17, 'font-size': fs, 'text-anchor': 'end', fill: smp && !smp.good ? C.bad : C.text, 'font-family': 'system-ui, sans-serif', 'font-variant-numeric': 'tabular-nums' }, g);
      t.textContent = ctx.editor ? `${hv.attr}${unit ? ' ' + unit : ''}` : `${valueText(smp, hv, obj, ctx)}${unit ? ' ' + unit : ''}`;
    }
    const lv = e.level;
    const barW = lv?.attr ? 8 : 0;
    if (barW) {
      const smp = ctx.editor ? { v: ((lv.max ?? 100) - (lv.min ?? 0)) * 0.6 + (lv.min ?? 0) } : ctx.value(tagOf(obj, lv.attr));
      const min = lv.min ?? 0, max = lv.max ?? 100;
      const frac = smp && smp.v !== null && smp.v !== undefined ? Math.max(0, Math.min(1, (num(smp.v) - min) / ((max - min) || 1))) : 0;
      const bh = h - CARD_HEAD - 6;
      el('rect', { x: w - barW - 5, y: CARD_HEAD - 18, width: barW, height: bh + 18, fill: '#ffffff', stroke: C.border, 'stroke-width': 0.8 }, g);
      el('rect', { x: w - barW - 5, y: CARD_HEAD - 18 + (bh + 18) * (1 - frac), width: barW, height: (bh + 18) * frac, fill: lv.fill || '#8c8ff0' }, g);
    }
    const inner = w - 10 - (barW ? barW + 6 : 0);
    (e.rows || []).forEach((r, i) => {
      const y = CARD_HEAD + 4 + i * (rh + 2);
      const lw = r.label ? Math.round(inner * (r.split ?? 0.55)) : 0;
      const smp = ctx.editor ? null : ctx.value(tagOf(obj, r.attr));
      const m = smp ? (r.map || []).find(x => same(x.value, smp.v)) : null;
      if (r.label) {
        el('rect', { x: 5, y, width: lw - 2, height: rh, fill: m?.labelColor || r.labelBg || C.fill, stroke: C.border, 'stroke-width': 0.6 }, g);
        const lt = el('text', { x: 8, y: y + rh / 2 + fs * 0.36, 'font-size': fs, fill: C.text, 'font-family': 'system-ui, sans-serif' }, g); lt.textContent = L(r, 'label');
      }
      const vx = 5 + lw, vw = inner - lw;
      el('rect', { x: vx, y, width: vw, height: rh, fill: m?.color || C.field, stroke: C.border, 'stroke-width': 0.6 }, g);
      const unit = r.duration ? '' : r.unit ?? ctx.tags?.get?.(tagOf(obj, r.attr))?.unit ?? '';
      const txt = ctx.editor ? (r.attr ? `${r.attr}${unit ? ' ' + unit : ''}` : '') : `${valueText(smp, r, obj, ctx)}${unit && !m ? ' ' + unit : ''}`;
      const right = r.align !== 'start' && (!smp || typeof smp.v === 'number');
      const vt = el('text', { x: right ? vx + vw - 4 : vx + 4, y: y + rh / 2 + fs * 0.36, 'font-size': fs, 'text-anchor': right ? 'end' : 'start', fill: smp && !smp.good ? C.bad : (m?.color ? inkOn(m.color) : C.text), 'font-family': 'system-ui, sans-serif', 'font-variant-numeric': 'tabular-nums' }, g);
      vt.textContent = txt;
    });
  }

  // ---- one display element; returns its <g> ----
  // ---- symbol parameters ----
  // A symbol can declare params: [{ name, type: attr|tag|text|number|color, default, label }].
  // "{Name}" anywhere in its shapes, states and level is replaced by the value the
  // display element gives in e.params (or the default), so one symbol serves objects
  // with different attribute names, other colours or texts. A whole-string "{Name}"
  // keeps the value's type (numbers stay numbers).
  const PARAM_RESERVED = ['object', 'description', 'value', 'unit', 'letters', 'number', 'label', 'tag', 'count'];
  function paramValues(sym, e) {
    const v = {};
    for (const p of sym?.params || []) {
      const g = e?.params?.[p.name]; let x = g !== undefined && g !== '' ? g : p.default ?? '';
      if (typeof x === 'string' && e?.object) x = x.replace(/\{object\}/g, e.object);
      v[p.name] = x;
    }
    return v;
  }
  function withParams(sym, vals) {
    if (!sym?.params?.length) return sym;
    const sub = str => {
      const m = str.match(/^\{(\w+)\}$/);
      if (m && m[1] in vals) return vals[m[1]];
      return str.replace(/\{(\w+)\}/g, (all, k) => k in vals ? String(vals[k]) : all);
    };
    const walk = x => typeof x === 'string' ? sub(x) : Array.isArray(x) ? x.map(walk) : x && typeof x === 'object' ? Object.fromEntries(Object.entries(x).map(([k, v]) => [k, k === 'params' ? v : walk(v)])) : x;
    return walk(sym);
  }
  function resolvedSymbol(e, lib) { const sym = symbolOf(e.symbol, lib); return sym?.params?.length ? withParams(sym, paramValues(sym, e)) : sym; }
  function symbolCtx(e, ctx) {
    const sym = symbolOf(e.symbol, ctx.lib);
    if (!sym?.params?.length) return ctx;
    const lib = Object.assign({}, ctx.lib, { symbols: Object.assign({}, ctx.lib?.symbols, { [e.symbol]: withParams(sym, paramValues(sym, e)) }) });
    return Object.assign({}, ctx, { lib });
  }

  // ---- animations (like the animation links of a graphic in other HMI tools) ----
  // e.anim = [{ type, ... }]. A value comes from `tag` (full tag) or `attr` (attribute
  // of e.object); conditions (`when`) work like everywhere else.
  //   color    { target: fill|stroke|color, rules: [{ when, color }], else }  first rule that holds
  //   gradient { target, tag|attr, min, max, from, to }  colour between two colours
  //   blink    { when, fast }
  //   fillpct  { tag|attr, min, max, dir: up|down|left|right, color }  partial fill of the shape
  //   move     { tag|attr, min, max, dx, dy }  offset 0 at min, (dx, dy) at max
  //   rotate   { tag|attr, min, max, from, to }  angle in degrees around the centre
  //   tooltip  { text }  hover text; {value} is the value of tag|attr, {object} the object
  //   enable   { when }  clicks and menus only while the condition holds
  const ANIM_TYPES = ['color', 'gradient', 'blink', 'fillpct', 'move', 'rotate', 'tooltip', 'enable'];
  function animTag(e, a) { return a.tag || (a.attr ? tagOf(e.object, a.attr) : ''); }
  function animFrac(e, a, ctx) {
    const smp = a.expr ? { v: evalExpr(a.expr, e.object, ctx) } : ctx.value(animTag(e, a)); if (!smp || smp.v === null || smp.v === undefined) return null;
    const min = a.min ?? 0, max = a.max ?? 100;
    return Math.max(0, Math.min(1, (num(smp.v) - min) / ((max - min) || 1)));
  }
  function mix(c1, c2, f) {
    c1 = hex(c1); c2 = hex(c2);
    const p = c => /^#[0-9a-f]{6}$/i.test(c || '') ? [1, 3, 5].map(i => parseInt(c.slice(i, i + 2), 16)) : null;
    const a = p(c1), b = p(c2); if (!a || !b) return f < 0.5 ? c1 : c2;
    return '#' + a.map((v, i) => Math.round(v + (b[i] - v) * f).toString(16).padStart(2, '0')).join('');
  }
  // Apply the animations: returns the element as it should be drawn plus extras.
  function animate(e, ctx) {
    const out = Object.assign({}, e), fx = { blink: null, fillpct: null, tip: null, disabled: false };
    const setColor = (target, c) => { if (!c) return; if (target === 'stroke') out.stroke = c; else if (target === 'color') { out.color = c; if (e.type === 'value' || e.type === 'button') out.color = c; } else { if (e.type === 'value') out.bg = c; else out.fill = c; } };
    for (const a of e.anim || []) {
      switch (a.type) {
        case 'color': { const r = (a.rules || []).find(x => test(x.when, e.object, ctx)); setColor(a.target || 'fill', r ? r.color : a.else); break; }
        case 'gradient': { const f = animFrac(e, a, ctx); if (f !== null) setColor(a.target || 'fill', mix(a.from || '#ffffff', a.to || '#2f6fb5', f)); break; }
        case 'blink': if (test(a.when, e.object, ctx)) fx.blink = a.fast ? 'fast' : 'slow'; break;
        case 'fillpct': { const f = animFrac(e, a, ctx); fx.fillpct = { f: f ?? 0, dir: a.dir || 'up', color: a.color || '#8c8ff0' }; break; }
        case 'move': { const f = animFrac(e, a, ctx); if (f === null) break; const dx = (a.dx || 0) * f, dy = (a.dy || 0) * f; if (e.type === 'line') out.points = e.points.map(p => [p[0] + dx, p[1] + dy]); else { out.x = (e.x || 0) + dx; out.y = (e.y || 0) + dy; } break; }
        case 'rotate': { const f = animFrac(e, a, ctx); if (f !== null) out.rot = (e.rot || 0) + (a.from ?? 0) + ((a.to ?? 360) - (a.from ?? 0)) * f; break; }
        case 'tooltip': { const tag = animTag(e, a); const smp = a.expr ? { v: evalExpr(a.expr, e.object, ctx) } : tag ? ctx.value(tag) : null; fx.tip = fill(L(a, 'text'), { value: smp ? fmtValue(smp.v, a) : '–', object: e.object || '', description: L(ctx.objects?.get?.(e.object), 'description') }); break; }
        case 'enable': if (!test(a.when, e.object, ctx)) fx.disabled = true; break;
      }
    }
    return [out, fx];
  }
  // Partial fill: a rectangle clipped to the element's own shape.
  function drawFillPct(e, g, fp, b) {
    const shapeNode = g.querySelector('rect, ellipse, polygon'); if (!shapeNode) return;
    const id = 'fp-' + (e.id || Math.random().toString(36).slice(2));
    const cp = el('clipPath', { id }, el('defs', {}, g)); cp.appendChild(shapeNode.cloneNode(false));
    const w = b.w, h = b.h, f = fp.f;
    const r = fp.dir === 'down' ? [0, 0, w, h * f] : fp.dir === 'left' ? [w * (1 - f), 0, w * f, h] : fp.dir === 'right' ? [0, 0, w * f, h] : [0, h * (1 - f), w, h * f];
    const ox = e.type === 'line' ? b.x : 0, oy = e.type === 'line' ? b.y : 0;
    el('rect', { x: ox + r[0], y: oy + r[1], width: r[2], height: r[3], fill: fp.color, 'clip-path': `url(#${id})`, 'pointer-events': 'none' }, g);
  }

  function drawElement(e, ctx) {
    let fx = null;
    if (e.anim?.length && !ctx.editor) [e, fx] = animate(e, ctx);
    const b = bbox(e);
    const outer = el('g', { 'data-id': e.id, class: 'hmi-el hmi-' + e.type });
    // Shapes go in an inner group that rotates and flips; tag label and alarm
    // indicator stay upright in the outer group.
    const rot = e.rot ? ` rotate(${e.rot} ${b.w / 2} ${b.h / 2})` : '';
    const flip = e.flip ? ` translate(${b.w} 0) scale(-1 1)` : '';
    let g = outer;
    if (e.type !== 'line' && e.type !== 'text') {
      outer.setAttribute('transform', `translate(${e.x || 0} ${e.y || 0})`);
      if (rot || flip) g = el('g', { transform: (rot + flip).trim() }, outer);
    }
    if (e.visibleWhen?.length && !ctx.editor && !test(e.visibleWhen, e.object, ctx)) outer.setAttribute('display', 'none');
    const grp = e.group && ctx.groups?.[e.group];
    if (grp?.visibleWhen?.length && !ctx.editor && !test(grp.visibleWhen, grp.object, ctx)) outer.setAttribute('display', 'none');
    const ownLabel = !e.label?.layer || ctx.inlineLabels;
    switch (e.type) {
      case 'rect': case 'ellipse':
        shape(Object.assign({}, e, { x: 0, y: 0 }), g, { fill: e.fill, inv: C.line }); break;
      case 'text': {
        const t = shape(e, g, { fill: e.color, inv: C.line });
        if (t) t.textContent = e.object ? fill(L(e, 'text'), { object: e.object, description: L(ctx.objects?.get?.(e.object), 'description') }) : L(e, 'text');
        break;
      }
      case 'line': {
        const flowing = e.flowTag && !ctx.editor && test([{ tag: e.flowTag, op: '==', value: e.flowValue ?? true }], null, ctx);
        const md = MEDIA[e.medium];
        const color = flowing && e.flowColor ? e.flowColor : (e.stroke || md?.color || C.line);
        // Pieces of an interrupted pipe (hmi-pipes.js), or the line as it is.
        for (const points of ctx.pipeParts?.get(e.points) || [e.points]) {
          shape(Object.assign({}, e, { points, stroke: color, dash: e.dash || md?.dash }), g, { fill: e.fill, inv: C.line });
          if (!flowing) continue;
          const pts = points.map(p => p.join(',')).join(' ');
          el('polyline', { points: pts, fill: 'none', stroke: '#ffffff', 'stroke-width': Math.max(1, (e.sw || 3) / 3), 'stroke-dasharray': '6 10', class: 'hmi-flow', opacity: 0.9 }, g);
        }
        break;
      }
      case 'image':
        if (/^data:image\/(png|jpeg|svg\+xml);base64,/.test(e.href || '')) el('image', { href: e.href, x: 0, y: 0, width: e.w, height: e.h, preserveAspectRatio: e.keepAspect === false ? 'none' : 'xMidYMid meet', opacity: e.opacity }, g);
        else el('rect', { width: e.w, height: e.h, fill: 'none', stroke: C.muted, 'stroke-dasharray': '6 4' }, g);
        break;
      case 'symbol':
        drawSymbol(e, g, symbolCtx(e, ctx)); if (ownLabel) drawLabel(e, outer, ctx, b.w, b.h); drawAlarm(e, outer, ctx, b.w); break;
      case 'value': {
        const s = e.size || 14, w = e.w || 90, h = e.h || s + 10;
        const tag = e.tag || '';
        const smp = ctx.editor ? null : e.expr ? { v: evalExpr(e.expr, e.object, ctx), good: true } : ctx.value(tag);
        const info = ctx.tags?.get?.(tag);
        const obj = tag.includes('.') ? tag.slice(0, tag.lastIndexOf('.')) : '';
        const a = !ctx.editor && obj ? (ctx.alarms ? ctx.alarms(obj).filter(x => x.tag === tag) : []) : [];
        const inAlarm = a.length > 0;
        if (e.box !== false) el('rect', { x: 0, y: 0, width: w, height: h, rx: 2, fill: e.bg || C.field, stroke: inAlarm ? prioColor(Math.min(...a.map(x => x.priority || 999))) : (e.border || C.border), 'stroke-width': inAlarm ? 2.5 : 1 }, g);
        // Optional value → text list ("0=Idle", "1=Running"), with colour.
        const mapped = smp && smp.v !== null && smp.v !== undefined ? (e.map || []).find(m => same(m.value, smp.v)) : null;
        const vtext = ctx.editor ? (e.sample ?? '12,3') : (mapped ? L(mapped, 'text') : smp ? fmtValue(smp.v, e) : '–');
        const unit = e.unit ?? info?.unit ?? '';
        const txt = fill(e.format || '{value} {unit}', { value: vtext, unit, label: L(e, 'text'), tag, object: obj }).trim();
        const anchor = e.align || 'end';
        const tx = anchor === 'end' ? w - 5 : anchor === 'middle' ? w / 2 : 5;
        const t = el('text', { x: tx, y: h / 2 + s * 0.36, 'font-size': s, 'text-anchor': anchor, fill: smp && !smp.good ? C.bad : (mapped?.color || e.color || C.text), 'font-family': 'system-ui, sans-serif', 'font-variant-numeric': 'tabular-nums', 'font-weight': e.bold ? 700 : 400 }, g);
        t.textContent = ctx.editor && !e.sample ? fill(e.format || '{value} {unit}', { value: '##,#', unit, label: e.text || '', tag, object: obj }).trim() : txt;
        if (smp && !smp.good) { const q = el('text', { x: 3, y: 10, 'font-size': 9, fill: C.bad }, g); q.textContent = '?'; }
        if (e.label?.show && ownLabel) drawLabel(Object.assign({}, e, { object: e.label.text ? obj : tag }), outer, ctx, w, h);
        break;
      }
      case 'card': drawCard(e, outer, ctx); break;
      case 'alarm_areas': case 'alarm_line': case 'alarm_list': window.SkipperAlarmVisuals?.svgElement(e, g, ctx); break;
      case 'system_nodes': case 'system_engines': window.SkipperSystemVisuals?.svgElement(e, g, ctx); break;
      case 'time_range': case 'alarm_history': window.SkipperPeriod?.svgElement(e, g, ctx); break; // hmi-period.js
      case 'menu': window.SkipperMenu?.svgElement(e, g, ctx); break; // hmi-menu.js
      case 'web': window.SkipperWeb?.svgElement(e, g, ctx); break; // hmi-web.js
      case 'trend': window.SkipperTrend?.svgElement(e, g, ctx); if (!ctx.editor) outer.classList.add('hmi-click'); break;
      case 'bar': {
        const w = e.w || 16, h = e.h || 100, min = e.min ?? 0, max = e.max ?? 100;
        const smp = ctx.editor ? { v: min + (max - min) * 0.6 } : e.expr ? { v: evalExpr(e.expr, e.object, ctx) } : ctx.value(e.tag);
        const frac = smp && smp.v !== null && smp.v !== undefined ? Math.max(0, Math.min(1, (num(smp.v) - min) / ((max - min) || 1))) : 0;
        el('rect', { x: 0, y: 0, width: w, height: h, fill: e.bg || C.field, stroke: C.line }, g);
        if (e.orient === 'horizontal') el('rect', { x: 0, y: 0, width: w * frac, height: h, fill: e.fill || C.level }, g);
        else el('rect', { x: 0, y: h * (1 - frac), width: w, height: h * frac, fill: e.fill || C.level }, g);
        break;
      }
      case 'button': {
        const w = e.w || 100, h = e.h || 30;
        el('rect', { x: 0, y: 0, width: w, height: h, rx: 4, fill: e.fill || C.fill, stroke: e.stroke || C.line }, g);
        const t = el('text', { x: w / 2, y: h / 2 + (e.size || 13) * 0.36, 'font-size': e.size || 13, 'text-anchor': 'middle', fill: e.color || C.text, 'font-family': 'system-ui, sans-serif' }, g);
        t.textContent = L(e, 'text') || T('hmi.button');
        break;
      }
    }
    if (e.type === 'card') drawAlarm(e, outer, ctx, e.w || 190);
    if (fx?.fillpct && ['rect', 'ellipse', 'line', 'button'].includes(e.type)) drawFillPct(e, g, fx.fillpct, b);
    if (((e.type === 'symbol' || e.type === 'card') && e.object || e.type === 'button' || e.action?.type) && !ctx.editor) outer.classList.add('hmi-click');
    if (e.type === 'value' && !e.expr && !e.action?.type && !ctx.editor && ctx.entry?.(e.tag)) { outer.classList.add('hmi-click'); outer.dataset.entry = e.tag; }
    if (fx?.blink) outer.classList.add(fx.blink === 'fast' ? 'hmi-blink-fast' : 'hmi-blink');
    if (fx?.tip) el('title', {}, outer).textContent = fx.tip;
    if (fx?.disabled) { outer.classList.remove('hmi-click'); outer.classList.add('hmi-disabled'); }
    return outer;
  }

  // Tag label drawn on its own layer (so operators can switch tag names on and off).
  function drawLabelNode(e, ctx) {
    const b = bbox(e);
    const g = el('g', { 'data-id': e.id, class: 'hmi-el hmi-labelnode', transform: `translate(${e.x || 0} ${e.y || 0})` });
    if (e.type === 'symbol') drawLabel(e, g, ctx, b.w, b.h);
    else if (e.type === 'value' && e.label?.show) { const tag = e.tag || ''; drawLabel(Object.assign({}, e, { object: e.label.text ? tag.slice(0, tag.lastIndexOf('.')) : tag }), g, ctx, b.w, b.h); }
    return g;
  }

  // Tags an element depends on (to redraw only what changed).
  function depsOf(e, lib) {
    const d = new Set();
    if (e.tag) d.add(e.tag);
    if (e.flowTag) d.add(e.flowTag);
    const cd = (c, map) => { if (c.expr !== undefined) exprDeps(c.expr, e.object, map, d); else d.add(c.tag || tagOf(e.object, c.attr, map)); };
    if (e.expr) exprDeps(e.expr, e.object, null, d);
    for (const c of e.visibleWhen || []) cd(c);
    for (const a of e.anim || []) {
      const t = animTag(e, a); if (t) d.add(t);
      if (a.expr) exprDeps(a.expr, e.object, null, d);
      for (const c of (a.when || []).concat(...(a.rules || []).map(r => r.when || []))) cd(c);
    }
    if (e.type === 'symbol') {
      const sym = resolvedSymbol(e, lib);
      const map = e.attrMap || {};
      for (const s of sym?.states || []) for (const c of s.when || []) cd(c, map);
      if (sym?.level) d.add(tagOf(e.object, sym.level.attr, map));
      for (const a of Object.values(sym?.markers || {})) d.add(tagOf(e.object, a, map));
      if (e.manualAttr) d.add(tagOf(e.object, e.manualAttr, map));
      if (sym?.badge?.attr) d.add(tagOf(e.object, sym.badge.attr, map));
    }
    if (e.type === 'card' && e.object) {
      for (const r of e.rows || []) if (r.attr) d.add(tagOf(e.object, r.attr));
      if (e.statusAttr) d.add(tagOf(e.object, e.statusAttr));
      if (e.level?.attr) d.add(tagOf(e.object, e.level.attr));
      if (e.headValue?.attr) d.add(tagOf(e.object, e.headValue.attr));
    }
    return d;
  }

  // Render a whole display into an <svg>. Returns { redraw(tags), redrawAll(), nodes }.
  function renderDisplay(svg, doc, ctx) {
    svg.textContent = '';
    ctx.symbolStyle = doc.symbolStyle;
    ctx.pipeParts = doc.crossings === 'gap' ? window.SkipperHMI.pipes?.parts(doc.elements) : null;
    svg.setAttribute('viewBox', `0 0 ${doc.width} ${doc.height}`);
    el('rect', { x: 0, y: 0, width: doc.width, height: doc.height, fill: doc.background || C.bg, class: 'hmi-bg' }, svg);
    const layerG = new Map(), nodes = new Map(), deps = new Map();
    for (const l of doc.layers) {
      const g = el('g', { 'data-layer': l.id, class: 'hmi-layer' }, svg);
      if (!(ctx.layerVisible ? ctx.layerVisible(l) : l.visible !== false)) g.setAttribute('display', 'none');
      if (l.opacity !== undefined && l.opacity !== 1) g.setAttribute('opacity', l.opacity);
      layerG.set(l.id, g);
    }
    const byId = new Map(doc.elements.map(e => [e.id, e]));
    const labelNodes = new Map();
    // With hmi-draw.js: draw changes between the frames, and nothing on a layer that is off.
    const draw = window.SkipperHMI.draw, stale = new Set();
    const later = draw?.queue(id => place(byId.get(id)), () => svg.isConnected && layerG.get(doc.layers[0]?.id)?.parentNode === svg);
    const change = ids => { if (later) later.add(ids); else for (const id of ids) place(byId.get(id)); };
    const off = id => layerG.get(id)?.getAttribute('display') === 'none';
    function put(map, g, id, n) {
      const old = map.get(id);
      if (old && old.parentNode === g) { if (draw) n = draw.patch(old, n); else g.replaceChild(n, old); } else { old?.remove(); g.appendChild(n); }
      map.set(id, n);
    }
    function place(e) {
      if (!e || nodes.has(e.id) && (window.SkipperAlarmVisuals?.keeps(e, ctx) || window.SkipperSystemVisuals?.keeps(e, ctx) || window.SkipperPeriod?.keeps(e, ctx) || window.SkipperWeb?.keeps(e, ctx) || window.SkipperMenu?.keeps(e, ctx))) return;
      const g = layerG.get(e.layer); if (!g) return;
      if (draw && nodes.has(e.id) && off(e.layer) && (!e.label?.layer || off(e.label.layer))) { stale.add(e.id); return; }
      put(nodes, g, e.id, drawElement(e, ctx));
      const lg = !ctx.inlineLabels && e.label?.layer && layerG.get(e.label.layer);
      if (lg) put(labelNodes, lg, e.id, drawLabelNode(e, ctx));
    }
    ctx.groups = doc.groups || {};
    for (const e of doc.elements) {
      place(e);
      const ds = depsOf(e, ctx.lib);
      const grp = e.group && ctx.groups[e.group];
      for (const c of grp?.visibleWhen || []) { if (c.expr !== undefined) exprDeps(c.expr, grp.object, null, ds); else ds.add(c.tag || tagOf(grp.object, c.attr)); }
      for (const t of ds) { if (!deps.has(t)) deps.set(t, new Set()); deps.get(t).add(e.id); }
    }
    return {
      nodes, layers: layerG,
      redraw(tags) { const ids = new Set(); for (const t of tags) for (const id of deps.get(t) || []) ids.add(id); change(ids); },
      redrawObjects(objs) { change(doc.elements.filter(e => e.object && objs.has(e.object) || (e.tag && objs.has(e.tag.slice(0, e.tag.lastIndexOf('.'))))).map(e => e.id)); },
      redrawAll() { change(byId.keys()); },
      redrawIds(ids) { for (const id of ids) place(byId.get(id)); },
      labelNodes,
      setLayerVisible(id, on) { const g = layerG.get(id); if (g) on ? g.removeAttribute('display') : g.setAttribute('display', 'none'); if (on && stale.size) { const ids = [...stale]; stale.clear(); change(ids); } },
    };
  }

  // Render a symbol by itself (palette previews, symbol editor).
  function renderSymbolPreview(svg, sym, stateIndex) {
    svg.textContent = '';
    const pad = 8;
    sym = withParams(sym, paramValues(sym));
    svg.setAttribute('viewBox', `${-pad} ${-pad} ${sym.w + 2 * pad} ${sym.h + 2 * pad}`);
    const g = el('g', {}, svg);
    drawSymbol({ symbol: '__preview', w: sym.w, h: sym.h, previewState: stateIndex }, g, { editor: true, lib: { symbols: { __preview: sym } }, value: () => null });
  }

  // ---- faceplates (HTML) ----
  // Control types from other files (hmi-unit.js): name -> (body, control, obj, ctx, tools).
  const CONTROLS = {};
  // ctx: { value(tag), tags, alarms(obj), canWrite, write(tag, value, {text, confirm}), trend(tags) }
  function renderFaceplate(root, fp, obj, ctx) {
    root.textContent = '';
    const h = (name, cls, text, parent) => { const n = document.createElement(name); if (cls) n.className = cls; if (text !== undefined) n.textContent = text; if (parent) parent.appendChild(n); return n; };
    const updaters = [], closers = [];
    root.classList.toggle('fp-wide', (fp.width || 0) > 640);
    // Sections as tabs (like Production / Phases / Parameters / Alarms) or one below the other.
    const tabs = fp.tabs && (fp.sections || []).length > 1;
    const tabBar = tabs ? h('div', 'fp-tabs', undefined, root) : null;
    const panes = [];
    const showTab = i => { panes.forEach((p, j) => { p.hidden = i !== j; }); tabBar?.querySelectorAll('button').forEach((b, j) => b.classList.toggle('on', i === j)); if (ctx.onTab) ctx.onTab(i); update(); };
    // Interlocks: [{ text, when }] — a condition that holds is "ok".
    const ilState = list => (list || []).map(it => ({ it, ok: test(it.when, obj, ctx) }));
    const renderInterlocks = (box, list) => {
      box.textContent = '';
      const st = ilState(list), bad = st.filter(x => !x.ok);
      const head = h('div', 'fp-il-head ' + (bad.length ? 'bad' : 'ok'), bad.length ? T('hmi.fp.il_blocked', { count: bad.length }) : T('hmi.fp.il_all_ok'), box);
      head.title = '';
      for (const { it, ok } of st) h('div', 'fp-il ' + (ok ? 'ok' : 'bad'), (ok ? '✓ ' : '⛔ ') + L(it, 'text'), box);
    };
    // Optional in ctx: can(tag, value) and why(tag, value), whether this user may give the command
    // here and if not, why. `still` in write options: whether the command still makes sense.
    const can = (tag, v) => ctx.canWrite && (!ctx.can || ctx.can(tag, v));
    // A line that says why none of the commands of a control work, instead of only grey buttons.
    const whyNote = (body, tag, attempts) => {
      const n = h('div', 'fp-note fp-why', '', body);
      const sec = body.closest('.fp-section');
      updaters.push(() => {
        const t = tag(); n.textContent = ctx.why && t && !attempts().some(v => can(t, v)) ? ctx.why(t, attempts()[0]) : '';
        // Once per section is enough.
        n.hidden = !n.textContent || [...sec.querySelectorAll('.fp-why')].find(x => x.textContent === n.textContent) !== n;
      });
    };
    // `header`: controls above the tabs, always visible.
    if (fp.header?.length) section({ controls: fp.header }, -1);
    (fp.sections || []).forEach(section);
    function section(sec, si) {
      const s = h('div', 'fp-section', undefined, root);
      if (si < 0) { if (tabBar) root.insertBefore(s, tabBar); } else panes.push(s);
      if (tabs && si >= 0) { const b = h('button', 'fp-tab', L(sec, 'title') || String(si + 1), tabBar); b.onclick = () => showTab(si); }
      else if (sec.title) h('div', 'fp-section-title', L(sec, 'title'), s);
      for (const c of sec.controls || []) {
        const row = h('div', 'fp-row fp-ctl-' + c.type, undefined, s);
        const label = L(c, 'label');
        if (c.label && c.type !== 'text') h('div', 'fp-label', label, row);
        const body = h('div', 'fp-body', undefined, row);
        const enabled = (tag, v) => can(tag, v) && test(c.enabledWhen, obj, ctx);
        switch (c.type) {
          case 'text': h('div', 'fp-note', L(c, 'text'), body); break;
          case 'value': {
            const tag = tagOf(obj, c.attr); const unit = c.duration ? '' : c.unit ?? ctx.tags?.get?.(tag)?.unit ?? '';
            const v = h('span', 'fp-value' + (c.big ? ' big' : ''), '–', body); const u = h('span', 'fp-unit', unit, body);
            if (ctx.entry?.(tag)) { v.dataset.entry = tag; v.classList.add('hmi-click'); v.title = T('entry.click'); }
            updaters.push(() => { const smp = ctx.value(tag); v.textContent = valueText(smp, c, obj, ctx); v.classList.toggle('bad', !!smp && !smp.good); u.textContent = (c.map || []).some(x => smp && same(x.value, smp.v)) ? '' : unit; });
            if (!ctx.tags?.has?.(tag)) { v.title = T('hmi.fp.unknown_tag', { tag }); v.classList.add('missing'); }
            break;
          }
          case 'state': {
            const v = h('span', 'fp-state', '–', body);
            updaters.push(() => { const m = (c.map || []).find(x => test(x.when, obj, ctx)); v.textContent = m ? L(m, 'text') : '–'; v.style.background = css(m?.color || ''); v.style.color = m?.color ? inkOn(m.color) : ''; });
            break;
          }
          case 'buttons': {
            const btns = (c.buttons || []).map(b => {
              const bt = h('button', 'fp-btn' + (b.danger ? ' danger' : ''), L(b, 'text'), body);
              const still = () => enabled(tagOf(obj, b.attr), b.value) && test(b.enabledWhen, obj, ctx);
              bt.onclick = () => ctx.write(tagOf(obj, b.attr), b.value, { text: `${label ? label + ': ' : ''}${L(b, 'text')}`, confirm: !!b.confirm, still });
              return [bt, b, still];
            });
            if (btns.length) whyNote(body, () => tagOf(obj, c.buttons[0].attr), () => c.buttons.filter(b => b.attr === c.buttons[0].attr).map(b => b.value));
            updaters.push(() => { for (const [bt, b, still] of btns) { bt.disabled = !still(); bt.classList.toggle('on', !!b.activeWhen && test(b.activeWhen, obj, ctx)); } });
            break;
          }
          case 'setpoint': {
            const tag = tagOf(obj, c.attr), lim = ctx.tags?.get?.(tag)?.operate?.entry || {}, min = c.min ?? lim.min, max = c.max ?? lim.max;
            const cur = h('span', 'fp-value', '–', body); h('span', 'fp-unit', c.unit ?? ctx.tags?.get?.(tag)?.unit ?? '', body);
            const inp = h('input', 'fp-input', undefined, body); inp.type = 'number'; inp.step = 'any'; if (min != null) inp.min = min; if (max != null) inp.max = max;
            const bt = h('button', 'fp-btn', T('hmi.fp.set'), body);
            bt.onclick = () => {
              const n = Number(inp.value);
              if (inp.value === '' || !Number.isFinite(n)) return;
              if ((min != null && n < min) || (max != null && n > max)) { inp.setCustomValidity(T('hmi.fp.between', { min: min ?? '…', max: max ?? '…' })); inp.reportValidity(); return; }
              inp.setCustomValidity('');
              ctx.write(tag, n, { text: `${label || c.attr} → ${n}`, confirm: c.confirm !== false });
            };
            updaters.push(() => { const smp = ctx.value(tag); cur.textContent = smp ? fmtValue(smp.v, c) : '–'; inp.disabled = bt.disabled = !enabled(tag); });
            break;
          }
          case 'phase': {
            const states = c.states?.length ? c.states : ISA88_STATES, cmds = c.commands?.length ? c.commands : ISA88_COMMANDS;
            const stTag = tagOf(obj, c.stateAttr), cmdTag = tagOf(obj, c.commandAttr);
            const st = h('span', 'fp-state', '–', body);
            const bar = h('div', 'fp-phase-cmds', undefined, body);
            const btns = cmds.map(cm => { const b = h('button', 'fp-btn' + (cm.danger ? ' danger' : ''), L(cm, 'text'), bar); const still = () => enabled(cmdTag, cm.value) && (cm.allowedIn || []).some(v => num(v) === num(ctx.value(stTag)?.v)); b.onclick = () => ctx.write(cmdTag, cm.value, { text: `${label || T('hmi.fp.phase')}: ${L(cm, 'text')}`, confirm: !!cm.confirm, still }); return [b, still]; });
            whyNote(body, () => cmdTag, () => cmds.map(cm => cm.value));
            const missing = !ctx.tags?.has?.(stTag) || !ctx.tags?.has?.(cmdTag);
            if (missing && !ctx.preview) h('div', 'fp-note', T('hmi.fp.tags_missing', { state: c.stateAttr, command: c.commandAttr, object: obj }), body);
            updaters.push(() => {
              const smp = ctx.value(stTag); const cur = smp ? num(smp.v) : NaN;
              const s = states.find(x => num(x.value) === cur); st.textContent = s ? L(s, 'text') : (smp ? String(smp.v) : '–');
              for (const [b, still] of btns) b.disabled = !still();
            });
            break;
          }
          case 'interlocks': {
            const box = h('div', 'fp-ils', undefined, body);
            updaters.push(() => renderInterlocks(box, c.items));
            break;
          }
          case 'routes': {
            // Sources or destinations: objects matching a pattern such as XF_*_{object}
            // (the transfers of this line), plus fixed items. Ticking one writes the
            // select attribute of that object; the PLC decides what happens.
            const list = h('div', 'fp-routes', undefined, body);
            const items = [];
            if (c.pattern) {
              const esc = x => x.replace(/[.+?^${}()|[\]\\]/g, '\\$&');
              const re = new RegExp('^' + esc(c.pattern).replace('\\{object\\}', esc(obj)).replace(/\*/g, '(.+?)') + '$');
              for (const name of [...(ctx.objects?.keys?.() || [])].sort((a, b) => a.localeCompare(b, undefined, { numeric: true }))) {
                const m = name.match(re); if (m) items.push({ object: name, text: m.slice(1).join(' ') || name });
              }
            }
            for (const it of c.items || []) items.push({ object: it.object, text: L(it, 'text') || it.object });
            // Operators do not need an empty list (a line that only fills tanks has no
            // tank as source); the editor preview says why it is empty.
            if (!items.length) { if ('preview' in ctx) h('div', 'fp-note', T('hmi.fp.no_routes', { pattern: c.pattern || '' }), list); else row.hidden = true; }
            const rows = items.map(it => {
              const r = h('div', 'fp-route', undefined, list);
              const cb = h('input', '', undefined, r); cb.type = 'checkbox';
              const prio = h('span', 'fp-prio', '', r);
              h('span', 'fp-route-name', it.text, r);
              const blk = h('span', 'fp-blocked', '⛔', r);
              const sel = tagOf(it.object, c.select || 'Gevraagd');
              // What shows the tick can differ from what is written (e.g. a command word).
              const chk = c.checked ? tagOf(it.object, c.checked) : sel;
              cb.onchange = () => { const on = cb.checked; cb.checked = !on; ctx.write(sel, on ? (c.selectValue ?? true) : (c.deselectValue ?? false), { text: `${label || T('hmi.fp.route')}: ${it.text} ${on ? T('hmi.fp.select') : T('hmi.fp.deselect')}`, confirm: !!c.confirm }); };
              return { it, cb, prio, blk, r, sel, chk };
            });
            updaters.push(() => {
              for (const x of rows) {
                const v = ctx.value(x.chk)?.v;
                const on = v === true || (typeof v === 'number' && v !== 0);
                x.cb.checked = on; x.r.classList.toggle('on', on);
                const p = c.prio ? ctx.value(tagOf(x.it.object, c.prio))?.v : null;
                x.prio.textContent = p && num(p) !== 0 ? String(p) : '';
                const avail = !c.available?.length || test(c.available, x.it.object, ctx);
                x.blk.hidden = avail; x.cb.disabled = !can(x.sel, on ? (c.deselectValue ?? false) : (c.selectValue ?? true)) || (!avail && !on);
                const act = c.active ? ctx.value(tagOf(x.it.object, c.active))?.v : null;
                x.r.classList.toggle('active', act === true || (typeof act === 'number' && act !== 0));
              }
            });
            break;
          }
          case 'phaselist': {
            // Several phases of one unit: pick one, see its state, its interlocks and its commands.
            const states = c.states?.length ? c.states : ISA88_STATES, cmds = c.commands?.length ? c.commands : ISA88_COMMANDS;
            const list = h('div', 'fp-phases', undefined, body);
            let cur = 0;
            const rows = (c.phases || []).map((ph, i) => {
              const r = h('div', 'fp-phase', undefined, list);
              const ic = h('span', 'fp-phase-ic', '', r);
              h('span', 'fp-phase-name', L(ph, 'label') || ph.stateAttr, r);
              const st = h('span', 'fp-phase-st', '', r);
              const blk = h('span', 'fp-blocked', '⛔', r);
              r.onclick = () => { cur = i; update(); };
              return { ph, r, ic, st, blk };
            });
            const bar = h('div', 'fp-phase-cmds', undefined, body);
            const ils = h('div', 'fp-ils', undefined, body);
            const btns = cmds.map(cm => {
              const b = h('button', 'fp-btn' + (cm.danger ? ' danger' : ''), L(cm, 'text'), bar);
              const still = ph => !!ph && enabled(tagOf(obj, ph.commandAttr), cm.value) && (cm.allowedIn || []).some(x => num(x) === num(ctx.value(tagOf(obj, ph.stateAttr))?.v))
                && (!cm.interlocked || ilState(ph.interlocks).every(y => y.ok));
              b.onclick = () => { const ph = c.phases[cur]; if (ph) ctx.write(tagOf(obj, ph.commandAttr), cm.value, { text: `${L(ph, 'label') || T('hmi.fp.phase')}: ${L(cm, 'text')}`, confirm: !!cm.confirm, still: () => still(ph) }); };
              return [b, still];
            });
            whyNote(body, () => c.phases?.[cur] && tagOf(obj, c.phases[cur].commandAttr), () => cmds.map(cm => cm.value));
            updaters.push(() => {
              rows.forEach((x, i) => {
                const smp = ctx.value(tagOf(obj, x.ph.stateAttr)); const v = smp ? num(smp.v) : NaN;
                const s = states.find(y => num(y.value) === v);
                x.st.textContent = s ? L(s, 'text') : (smp ? String(smp.v) : '–');
                x.ic.textContent = v === 1 || v === 1152 ? '▶' : (v === 4 || v === 6 || v === 4224) ? '❚❚' : (v === 10 || v === 11 || v === 8192 || v === 16384) ? '✕' : '';
                x.r.classList.toggle('run', v === 1 || v === 1152);
                x.r.classList.toggle('sel', i === cur);
                x.blk.hidden = ilState(x.ph.interlocks).every(y => y.ok);
              });
              const ph = c.phases?.[cur];
              for (const [b, still] of btns) b.disabled = !still(ph);
              if (ph?.interlocks?.length) renderInterlocks(ils, ph.interlocks); else ils.textContent = '';
            });
            break;
          }
          case 'alarms': {
            if (c.children && CONTROLS.alarmtree) { CONTROLS.alarmtree(body, c, obj, ctx, { h, updaters, closers }); break; }
            const list = h('div', 'fp-alarms', undefined, body);
            updaters.push(() => {
              list.textContent = '';
              const as = ctx.alarms ? ctx.alarms(obj) : [];
              if (!as.length) h('span', 'fp-muted', T('hmi.fp.no_alarms'), list);
              for (const a of as) { const r = h('div', 'fp-alarm', undefined, list); h('span', 'prio p' + classOf(a.priority), String(a.priority || ''), r); h('span', '', ' ' + (L(a, 'message') || a.alarm), r); }
            });
            break;
          }
          case 'trend': {
            if (window.SkipperTrend?.faceplateControl(body, c, obj, ctx)) break;
            const bt = h('button', 'fp-btn sec', T('hmi.fp.open_trend'), body);
            bt.onclick = () => ctx.trend((c.attrs || []).map(a => tagOf(obj, a)).filter(t => ctx.tags?.has?.(t)));
            break;
          }
          default: CONTROLS[c.type]?.(body, c, obj, ctx, { h, updaters, closers });
        }
      }
    }
    if (tabs) showTab(Math.min(ctx.tab || 0, panes.length - 1));
    function update() { updaters.forEach(f => f()); }
    update();
    return { update, destroy: () => closers.forEach(f => f()) };
  }

  return { L, MEDIA, evalExpr, ANIM_TYPES, animate, PARAM_RESERVED, paramValues, withParams, resolvedSymbol, valueText, cardHeight, drawLabelNode, C, NS, BUILTIN_SYMBOLS, BUILTIN_FACEPLATES, CONTROLS, TP_STATES, TP_COMMANDS, ISA88_STATES, ISA88_COMMANDS, el, bbox, test, tagOf, fill, fmtValue, symbolOf, faceplateFor, renderDisplay, renderSymbolPreview, renderFaceplate, drawElement, labelPos, depsOf };
})();
