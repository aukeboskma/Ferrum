// The kinds of devices Skipper reads: how their addresses look and which settings they
// have. Served as /devices.js together with one file per kind (device-*.js), after
// /i18n.js. The list of files is in src/devices.rs.
//
// A kind is added with SkipperDevices.add({
//   kind        'kind' of the device as the server knows it
//   label()     name on the screen
//   defaults    settings of a new device; `address` is where the device is
//   fields(d, ui)   form rows; ui = { field(label, html, hint), esc }
//   read(v)         the settings from the form; v(selector) = value of an input
//   isAddress(text)      whether this is an address (or pattern) of this kind; not for S7
//   canon(text)          one spelling without data type, '' when it is wrong; not for S7
//   split(text)          [address, data type or '']; not for S7
//   noScan          true when values arrive by themselves, so scan groups say nothing
// })
window.SkipperDevices = (() => {
  'use strict';
  const kinds = [];
  return {
    kinds,
    // S7 is always first: a new device starts as the first kind.
    add: k => { if (k.kind === 's7') kinds.unshift(k); else kinds.push(k); },
    get: kind => kinds.find(k => k.kind === kind),
    // The kind that recognises an address; undefined for STEP 7 addresses and anything else.
    ofAddress: text => kinds.find(k => k.isAddress?.(String(text ?? '').trim())),
  };
})();
