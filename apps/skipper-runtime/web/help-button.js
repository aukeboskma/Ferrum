// Help on every screen: the button "?" in the header, and the key F1. It opens the page about
// this screen in a tab of its own, so the screen itself stays open. Loaded by /session.js.
(function () {
  'use strict';
  if (/^\/help(\/|$)/.test(location.pathname)) return;
  const address = () => '/help?screen=' + encodeURIComponent(location.pathname === '/' ? '/' + location.hash : location.pathname);
  const open = () => window.open(address(), 'skipper-help')?.focus();
  // The display editor has its own F1. A tab of /ide is a frame: its own page is the best help.
  addEventListener('keydown', ev => {
    if (ev.key !== 'F1' || ev.defaultPrevented || ev.ctrlKey || ev.altKey || ev.shiftKey || ev.metaKey) return;
    ev.preventDefault();
    if (!ev.repeat) open();
  });
  const logout = document.getElementById('logout');
  if (!logout || window.top !== window) return;
  const b = document.createElement('button');
  b.type = 'button'; b.id = 'help-button'; b.textContent = '?'; b.title = 'Help (F1)'; b.dataset.i18nTitle = 'help.button';
  b.style.cssText = 'font:inherit;font-size:13px;font-weight:700;line-height:20px;width:22px;height:22px;flex:none;box-sizing:border-box;padding:0;border:1px solid currentColor;border-radius:50%;background:none;color:inherit;cursor:pointer;opacity:.9;margin-left:6px';
  b.onclick = open;
  logout.before(b);
  if (window.I18n?.has('help.button')) b.title = T('help.button'); // the texts were there first
})();
