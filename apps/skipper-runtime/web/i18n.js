// Skipper i18n for the browser screens.
//
// Load with <script src="/i18n.js"></script> and `await I18n.init()` before the page
// draws anything. Texts come from /api/i18n/<lang>: English is the base, a language
// file only needs the keys it translates.
//
//   T('trend.points', { count: 42 })     -> "42 points"     (plural via Intl.PluralRules)
//   <span data-i18n="common.cancel">      -> textContent
//   <input data-i18n-ph="live.filter">    -> placeholder
//   <button data-i18n-title="trend.live_tip"> -> title
//   I18n.text(obj, 'description')        -> obj.description_i18n[lang] or obj.description
//   I18n.num(v), I18n.time(ts), I18n.dateTime(ts) -> formatted for the user's locale
//
// Language choice, first match wins: the user's choice in this browser (stored per
// user name), the user's `language` in the runtime configuration, the runtime's
// `default_language`, the browser's languages, English.
(function () {
  'use strict';
  const PLURAL = new Set(['zero', 'one', 'two', 'few', 'many', 'other']);
  const state = { lang: 'en', format: 'en-GB', messages: {}, languages: [{ code: 'en', name: 'English' }], user: '', missing: new Set() };

  function flatten(obj, prefix, out) {
    for (const [k, v] of Object.entries(obj || {})) {
      if (k.startsWith('_')) continue;
      const key = prefix ? prefix + '.' + k : k;
      const leafPlural = v && typeof v === 'object' && Object.keys(v).length && Object.keys(v).every(x => PLURAL.has(x));
      if (v && typeof v === 'object' && !leafPlural) flatten(v, key, out); else out[key] = v;
    }
    return out;
  }

  function t(key, params) {
    let m = state.messages[key];
    if (m === undefined || m === null) {
      if (!state.missing.has(key)) { state.missing.add(key); console.warn('i18n: no text for', key); }
      return key;
    }
    if (typeof m === 'object') {
      const n = Number(params?.count ?? 0);
      const cat = n === 0 && m.zero !== undefined ? 'zero' : new Intl.PluralRules(state.format).select(n);
      m = m[cat] ?? m.other ?? '';
    }
    if (!params) return m;
    return m.replace(/\{(\w+)\}/g, (s, k) => {
      const v = params[k];
      if (v === undefined || v === null) return s;
      return typeof v === 'number' ? num(v) : String(v);
    });
  }

  function has(key) { return state.messages[key] !== undefined; }

  // ---- formatting ----
  function num(v, maxFrac, minFrac) {
    if (v === null || v === undefined || Number.isNaN(v)) return '–';
    if (typeof v !== 'number') return String(v);
    const max = maxFrac ?? (Number.isInteger(v) ? 0 : Math.abs(v) < 10 ? 3 : 2);
    return v.toLocaleString(state.format, { minimumFractionDigits: Math.min(minFrac ?? 0, max), maximumFractionDigits: max });
  }
  const d = ts => ts instanceof Date ? ts : new Date(ts);
  function time(ts) { return ts === null || ts === undefined || ts === '' ? '' : d(ts).toLocaleTimeString(state.format, { hour: '2-digit', minute: '2-digit', second: '2-digit' }); }
  function hm(ts) { return d(ts).toLocaleTimeString(state.format, { hour: '2-digit', minute: '2-digit' }); }
  function dayMonth(ts) { return d(ts).toLocaleDateString(state.format, { day: '2-digit', month: '2-digit' }); }
  function dateTime(ts) { return ts === null || ts === undefined || ts === '' ? '' : d(ts).toLocaleString(state.format, { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' }); }
  function compare(a, b) { return String(a).localeCompare(String(b), state.format, { numeric: true }); }
  // Decimal separator of the locale, and a CSV field separator that does not clash with it.
  function decimalSep() { return (1.5).toLocaleString(state.format).charAt(1); }
  function csvSep() { return decimalSep() === ',' ? ';' : ','; }

  // Translated configuration text: `<field>_i18n[lang]`, its parent language, or the base text.
  function text(obj, field) {
    if (!obj) return '';
    const tr = obj[field + '_i18n'];
    if (tr) for (const l of chain(state.lang)) if (tr[l]) return tr[l];
    return obj[field] ?? '';
  }
  function chain(lang) { const out = []; let c = lang; while (c) { out.push(c); const i = c.lastIndexOf('-'); c = i > 0 ? c.slice(0, i) : ''; } return out; }

  // ---- DOM ----
  function apply(root) {
    const r = root || document;
    r.querySelectorAll('[data-i18n]').forEach(el => { el.textContent = t(el.dataset.i18n); });
    r.querySelectorAll('[data-i18n-ph]').forEach(el => { el.placeholder = t(el.dataset.i18nPh); });
    r.querySelectorAll('[data-i18n-title]').forEach(el => { el.title = t(el.dataset.i18nTitle); });
    r.querySelectorAll('[data-i18n-label]').forEach(el => { el.label = t(el.dataset.i18nLabel); });
  }

  // What this browser kept from before the product was called Skipper: move it to the new names.
  try {
    for (const k of Object.keys(localStorage).filter(k => k.startsWith('ferrum.'))) {
      const to = 'skipper.' + k.slice('ferrum.'.length);
      if (localStorage.getItem(to) === null) localStorage.setItem(to, localStorage.getItem(k));
      localStorage.removeItem(k);
    }
  } catch { /* private mode */ }

  // ---- language choice ----
  const storeKey = () => 'skipper.lang.' + (state.user || '-');
  function match(cands) {
    const codes = state.languages.map(l => l.code);
    for (const c of cands) {
      if (!c) continue;
      const n = String(c).replace('_', '-').toLowerCase();
      const exact = codes.find(x => x.toLowerCase() === n); if (exact) return exact;
      const base = codes.find(x => x.toLowerCase() === n.split('-')[0]); if (base) return base;
    }
    return codes.includes('en') ? 'en' : codes[0] || 'en';
  }

  async function init() {
    let meta = {};
    try { const r = await fetch('/api/i18n', { credentials: 'same-origin' }); if (r.ok) meta = await r.json(); } catch { /* offline: English */ }
    if (Array.isArray(meta.languages) && meta.languages.length) state.languages = meta.languages;
    state.user = meta.user || '';
    let stored = null; try { stored = localStorage.getItem(storeKey()); } catch { /* private mode */ }
    const browser = meta.default_language ? [] : (navigator.languages || [navigator.language]);
    state.lang = match([stored, meta.user_language, meta.default_language, ...browser, 'en']);
    try {
      const r = await fetch('/api/i18n/' + encodeURIComponent(state.lang), { credentials: 'same-origin' });
      if (r.ok) { const j = await r.json(); state.messages = flatten(j.messages, '', {}); state.format = j.format_locale || state.lang; }
    } catch { /* keep keys */ }
    document.documentElement.lang = state.lang;
    apply(document);
    return state.lang;
  }

  function setLanguage(code) {
    try { localStorage.setItem(storeKey(), code); } catch { /* ignore */ }
    location.reload();
  }

  // A language menu; put it in the page header.
  function picker() {
    const s = document.createElement('select');
    s.className = 'lang-picker'; s.title = t('common.language');
    for (const l of state.languages) s.add(new Option(l.name || l.code, l.code, false, l.code === state.lang));
    s.onchange = () => setLanguage(s.value);
    s.hidden = state.languages.length < 2;
    return s;
  }

  window.I18n = {
    init, t, has, apply, text, picker, setLanguage, num, time, hm, dayMonth, dateTime, compare, decimalSep, csvSep,
    get lang() { return state.lang; }, get locale() { return state.format; }, get languages() { return state.languages; },
  };
  window.T = t;
})();
