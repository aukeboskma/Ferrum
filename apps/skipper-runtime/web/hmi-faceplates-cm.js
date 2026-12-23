// Faceplates for the control modules made by `skipper step7` (templates TP_Klep,
// TP_Motor, TP_AI, TP_AO, TP_DI, TP_DO, TP_PID, TP_FQ). They show status, feedback, fault and
// mode. Valves and motors also have a Control tab. Its commands have access `simulation`:
// the runtime refuses them for a real PLC, and the buttons are grey there.
(() => {
  const H = window.SkipperHMI;
  if (!H || !H.BUILTIN_FACEPLATES) return;
  const C = H.C;
  const on = (attr, text, nl, color) => ({ when: [{ attr, op: '==', value: true }], text, text_i18n: nl ? { nl } : undefined, color });
  const rest = (text, nl) => ({ when: [], text, text_i18n: nl ? { nl } : undefined });
  const yesNo = (id, attr, label, nl, color) => ({ id, type: 'state', label, label_i18n: nl ? { nl } : undefined, attrs: [attr], map: [on(attr, 'Yes', 'Ja', color), rest('No', 'Nee')] });
  // Mode: manual, simulation, alarms suppressed; first match wins.
  const mode = (id, sim) => ({ id, type: 'state', label: 'Mode', label_i18n: { nl: 'Bedrijf' }, attrs: ['Hand', 'Onderdrukt'].concat(sim ? ['Simulatie'] : []), map: [
    ...(sim ? [on('Simulatie', 'Simulation', 'Simulatie', C.manual)] : []),
    on('Hand', 'Manual', 'Hand', C.manual),
    on('Onderdrukt', 'Automatic, alarms suppressed', 'Automaat, alarmen onderdrukt', C.manual),
    rest('Automatic', 'Automaat')] });
  const fault = (id, extra) => ({ id, type: 'state', label: 'Fault', label_i18n: { nl: 'Storing' }, attrs: ['Storing', 'UnAck_Fault', 'HW_Fault'].concat(extra.map(e => e[0])), map: [
    on('HW_Fault', 'Hardware fault', 'Hardwarestoring', C.alarm2),
    ...extra.map(([a, t, nl]) => on(a, t, nl, C.alarm2)),
    on('UnAck_Fault', 'Fault, not acknowledged', 'Storing, niet bevestigd', C.alarm2),
    on('Storing', 'Fault', 'Storing', C.alarm2),
    rest('None', 'Geen')] });
  const alarms = id => ({ title: 'Alarms', title_i18n: { nl: 'Alarmen' }, controls: [{ id, type: 'alarms' }] });
  const graph = (id, attrs) => ({ title: 'Graph', title_i18n: { nl: 'Grafiek' }, controls: [{ id, type: 'trend', inline: true, attrs, span_s: 3600 }] });
  const value = (id, attr, label, nl, decimals) => ({ id, type: 'value', label, label_i18n: nl ? { nl } : undefined, attr, decimals });

  // A command button. Mode commands are toggles in the PLC, so each one only works in the
  // state it leads out of.
  const cmd = (text, nl, attr, value, enabledWhen, activeWhen, danger) => ({ text, text_i18n: { nl }, attr, value, enabledWhen, activeWhen, danger });
  const is = (attr, value) => ({ attr, op: '==', value });
  const toggle = (attr, status, on, onNl, off, offNl, when) => [
    cmd(on, onNl, attr, true, [is(status, false), ...(when || [])], [is(status, true)]),
    cmd(off, offNl, attr, true, [is(status, true)], [is(status, false)])];
  const buttons = (id, label, nl, list) => ({ id, type: 'buttons', label, label_i18n: { nl }, buttons: list });
  // A level that counts in manual mode only.
  const level = (attr, on, onNl, off, offNl, when) => {
    const w = [is('Hand', true), ...(when || [])];
    return [cmd(on, onNl, attr, true, w, [is(attr, true)]), cmd(off, offNl, attr, false, w, [is(attr, false)])];
  };
  const control = (p, own) => ({ title: 'Control', title_i18n: { nl: 'Bediening' }, controls: [
    buttons(p + '1', 'Mode', 'Bedrijf', toggle('ManMode', 'Hand', 'Manual', 'Hand', 'Automatic', 'Automaat')),
    ...own,
    buttons(p + '7', 'Fault', 'Storing', [cmd('Reset', 'Reset', 'AlarmReset', true, [is('Storing', true)])]),
    buttons(p + '8', 'Alarms', 'Alarmen', toggle('AlarmSupressMode', 'Onderdrukt', 'Suppress', 'Onderdrukken', 'Normal', 'Normaal')),
    buttons(p + '9', 'Feedback', 'Terugmelding', toggle('SimMode', 'Simulatie', 'Simulate', 'Simuleren', 'Real', 'Echt')),
  ] });

  Object.assign(H.BUILTIN_FACEPLATES, {
    'TP Klep': {
      title: '{object}', appliesTo: ['TP_Klep'], builtin: true, tabs: true, width: 460,
      sections: [
        { title: 'Status', controls: [
          { id: 'c1', type: 'state', label: 'Position', label_i18n: { nl: 'Stand' }, attrs: ['IsOpen', 'IsDicht'], map: [
            { when: [{ attr: 'IsOpen', op: '==', value: true }, { attr: 'IsDicht', op: '==', value: true }], text: 'Fault: both end positions', text_i18n: { nl: 'Storing: beide eindstanden' }, color: C.alarm2 },
            on('IsOpen', 'Open'), on('IsDicht', 'Closed', 'Dicht'), rest('Travelling / unknown', 'Loopt / onbekend')] },
          { id: 'c2', type: 'state', label: 'Command', label_i18n: { nl: 'Stuursignaal' }, attrs: ['Open'], map: [on('Open', 'Open'), rest('Closed', 'Dicht')] },
          { id: 'c3', type: 'state', label: 'Seat lift', label_i18n: { nl: 'Zitting lichten' }, attrs: ['UppSeat', 'LowSeat', 'UppSeat_FB', 'LowSeat_FB'], map: [
            on('UppSeat_FB', 'Upper seat lifted', 'Bovenzitting gelicht'), on('LowSeat_FB', 'Lower seat lifted', 'Onderzitting gelicht'),
            on('UppSeat', 'Upper seat commanded', 'Bovenzitting gestuurd'), on('LowSeat', 'Lower seat commanded', 'Onderzitting gestuurd'), rest('No', 'Nee')] },
          mode('c4', true),
          fault('c5', [['Main_Fault', 'Fault: main valve', 'Storing: hoofdklep'], ['UppSeat_Fault', 'Fault: upper seat', 'Storing: bovenzitting'], ['LowSeat_Fault', 'Fault: lower seat', 'Storing: onderzitting']]),
          yesNo('c6', 'Alloc', 'Allocated', 'Gealloceerd'),
        ] },
        control('b', [
          buttons('b2', 'Valve (manual)', 'Klep (hand)', level('ManMain1', 'Open', 'Open', 'Close', 'Dicht')),
          // The seats only lift while the main valve is closed.
          buttons('b3', 'Upper seat (manual)', 'Bovenzitting (hand)', level('ManMain2UppSeat', 'Lift', 'Lichten', 'Lower', 'Zakken', [is('ManMain1', false)])),
          buttons('b4', 'Lower seat (manual)', 'Onderzitting (hand)', level('ManLowSeat', 'Lift', 'Lichten', 'Lower', 'Zakken', [is('ManMain1', false)])),
        ]),
        graph('c7', ['IsOpen', 'IsDicht', 'Open']),
        alarms('c8'),
      ],
    },
    'TP Motor': {
      title: '{object}', appliesTo: ['TP_Motor'], builtin: true, tabs: true, width: 460,
      sections: [
        { title: 'Status', controls: [
          { id: 'c1', type: 'state', label: 'State', label_i18n: { nl: 'Toestand' }, attrs: ['Draait', 'Fwd_FB', 'Rev', 'Low'], map: [
            { when: [{ attr: 'Draait', op: '==', value: true }, { attr: 'Fwd_FB', op: '==', value: false }], text: 'Started, no feedback', text_i18n: { nl: 'Gestart, geen terugmelding' }, color: C.manual },
            on('Rev', 'Running in reverse', 'Draait achteruit'), on('Low', 'Running at low speed', 'Draait langzaam'),
            on('Draait', 'Running', 'Draait'), rest('Stopped', 'Stil')] },
          mode('c2', true),
          fault('c3', [['Fwd_Fault', 'Fault: run', 'Storing: draaien'], ['Rev_Fault', 'Fault: reverse', 'Storing: achteruit']]),
          yesNo('c4', 'Alloc', 'Allocated', 'Gealloceerd'),
        ] },
        control('b', [
          buttons('b2', 'Motor (manual)', 'Motor (hand)', level('ManRun', 'Start', 'Start', 'Stop', 'Stop')),
          buttons('b3', 'Speed (manual)', 'Snelheid (hand)', level('ManLow', 'Low', 'Laag', 'Normal', 'Normaal')),
          buttons('b4', 'Direction (manual)', 'Richting (hand)', level('ManRev', 'Reverse', 'Achteruit', 'Forward', 'Vooruit')),
        ]),
        graph('c5', ['Draait', 'Fwd_FB']),
        alarms('c6'),
      ],
    },
    'TP Meting': {
      title: '{object}', appliesTo: ['TP_AI', 'TP_AO'], builtin: true, tabs: true, width: 460,
      sections: [
        { title: 'Value', title_i18n: { nl: 'Waarde' }, controls: [
          { id: 'c1', type: 'value', label: 'Value', label_i18n: { nl: 'Waarde' }, attr: 'PV', decimals: 2, big: true },
          value('c2', 'AutoEUValue', 'Value in automatic', 'Waarde in automaat', 2),
          mode('c3', false),
          fault('c4', [['OutOfRange', 'Out of range', 'Buiten bereik']]),
        ] },
        graph('c5', ['PV']),
        alarms('c6'),
      ],
    },
    'TP Signaal': {
      title: '{object}', appliesTo: ['TP_DI', 'TP_DO'], builtin: true, tabs: true, width: 460,
      sections: [
        { title: 'Status', controls: [
          yesNo('c1', 'Signaal', 'Signal', 'Signaal', C.alarm4),
          yesNo('c2', 'IOValue', 'I/O value', 'I/O-waarde'),
          mode('c3', false),
          fault('c4', []),
        ] },
        graph('c5', ['Signaal', 'IOValue']),
        alarms('c6'),
      ],
    },
    'TP Regelaar': {
      title: '{object}', appliesTo: ['TP_PID'], builtin: true, tabs: true, width: 460,
      sections: [
        { title: 'Values', title_i18n: { nl: 'Waarden' }, controls: [
          yesNo('c1', 'Actief', 'Active', 'Actief', C.alarm4),
          yesNo('c2', 'FixedCVMode', 'Fixed output', 'Vaste uitsturing', C.manual),
          value('c3', 'SP', 'Setpoint', 'Setpunt', 2),
          value('c4', 'PV', 'Process value', 'Proceswaarde', 2),
          value('c5', 'CV', 'Output', 'Uitsturing', 1),
          value('c6', 'Proportional', 'Gain', 'Versterking', 2),
          value('c7', 'Integral', 'Integral time', 'Integratietijd', 1),
          value('c8', 'Derivate', 'Derivative time', 'Differentiatietijd', 1),
        ] },
        graph('c9', ['SP', 'PV', 'CV']),
        alarms('c10'),
      ],
    },
    'TP Teller': {
      title: '{object}', appliesTo: ['TP_FQ'], builtin: true, tabs: true, width: 460,
      sections: [
        { title: 'Value', title_i18n: { nl: 'Waarde' }, controls: [
          { id: 'c1', type: 'value', label: 'Total', label_i18n: { nl: 'Totaal' }, attr: 'Totaal', decimals: 1, big: true },
          mode('c2', false),
          fault('c3', []),
        ] },
        graph('c4', ['Totaal']),
        alarms('c5'),
      ],
    },
  });
})();
