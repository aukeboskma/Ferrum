// The steps of the tour (/tour.js): for every screen what it points at, in this order. The texts
// are `tour.on.<id>.<step>.title` and `.text` in the catalogues. Of the selectors in a step the
// first one that is in view counts. A step without any is left out: a button that this user
// does not get, or a part that is switched off. `name` is the key of the name of the screen.
// See docs/tour.md.
(function () {
  'use strict';
  // The line below the header, and those that somebody drew on a display.
  const ALARM_LINES = ['.av-line'];
  const TOURS = [
    { id: 'general', steps: [
      ['workspace', ['#ws-switch']],
      ['menu', ['header.ws > .ws-menu']],
      ['panes', ['#panes']],
      ['alarms', ALARM_LINES],
      ['environment', ['#env-name']],
      ['help', ['#help-button']],
      ['screenshot', ['#shot']],
      ['notices', ['#notices']],
      ['account', ['#logout']],
      ['language', ['#lang']],
    ] },
    { id: 'displays', screen: '/hmi', name: 'nav.displays', steps: [
      ['menu', ['.lay-area', '#navbar']],
      ['list', ['aside:has(> #displays)']],
      ['display', ['#canvas']],
      ['object', ['#svg .hmi-el.hmi-symbol', '#svg .hmi-el.hmi-click']],
      ['tags', ['#canvas .zoom']],
      ['edit', ['#nav-edit']],
    ] },
    { id: 'alarms', screen: '/alarms', name: 'nav.alarms', steps: [
      ['tree', ['#tree']],
      ['view', ['#view']],
      ['priorities', ['#prios']],
      ['search', ['#q']],
      ['list', ['#list', '#hist']],
      ['acknowledge', ['#do-ack']],
    ] },
    { id: 'entry', screen: '/entry', name: 'nav.entry', steps: [
      ['values', ['#table', '#none']],
      ['search', ['#q']],
    ] },
    { id: 'objects', screen: '/#objects', name: 'nav.objects', steps: [
      ['tree', ['#tree']],
      ['search', ['#tree-filter']],
      ['details', ['#faceplate']],
    ] },
    { id: 'notices', screen: '/notices', name: 'nav.notices', steps: [
      ['list', ['#list']],
      ['read', ['#all-read']],
      ['write', ['#new']],
    ] },
    { id: 'trend', screen: '/trend', name: 'nav.trend', steps: [
      ['pick', ['.picker']],
      ['object', ['#add-object']],
      ['period', ['#spans']],
      ['chart', ['#plotbox']],
      ['mode', ['#mode']],
      ['library', ['#open-lib']],
      ['excel', ['#xlsx']],
    ] },
    { id: 'query', screen: '/query', name: 'query.title', steps: [
      ['what', ['#what']],
      ['period', ['label:has(> #period)']],
      ['run', ['#run']],
      ['excel', ['#xlsx']],
    ] },
    { id: 'batches', screen: '/batches', name: 'nav.batches', steps: [
      ['search', ['.top:has(> #q)']],
      ['list', ['#list']],
      ['report', ['#report']],
    ] },
    { id: 'events', screen: '/events', name: 'nav.events', steps: [
      ['list', ['#list']],
      ['open', ['label:has(> #todo)']],
      ['overview', ['section:has(> #sum)']],
    ] },
    { id: 'screenshots', screen: '/screenshots', name: 'nav.screenshots', steps: [
      ['list', ['#grid', '#empty']],
      ['search', ['#q']],
    ] },
    { id: 'audit', screen: '/#audit', name: 'nav.audit', steps: [
      ['list', ['#view-audit .scroll']],
      ['excel', ['#audit-xlsx']],
    ] },
    { id: 'recipes', screen: '/recipes', name: 'nav.recipes', steps: [
      ['search', ['.top:has(> #q)']],
      ['list', ['#list']],
      ['recipe', ['#recipe']],
      ['new', ['#new']],
    ] },
    { id: 'parameters', screen: '/parameters', name: 'nav.parameters', steps: [
      ['daily', ['#form']],
      ['backups', ['#backups']],
      ['changes', ['section:has(#view)']],
    ] },
    { id: 'parameter_sets', screen: '/parameter-sets', name: 'nav.parameter_sets', steps: [
      ['new', ['#new']],
      ['proposal', ['section:has(> #detail)']],
      ['recent', ['section:has(> #sets)']],
    ] },
    { id: 'ide', screen: '/ide', name: 'workspace.objects_displays', steps: [
      ['templates', ['#top']],
      ['model', ['#bottom']],
      ['work', ['#work']],
      ['new', ['#bar [data-do="new"]']],
      ['deploy', ['#bar [data-do="deploy_all"]']],
    ] },
    { id: 'objects_edit', screen: '/eng', name: 'nav.objects', steps: [
      ['list', ['#side']],
      ['editor', ['#editor']],
    ] },
    { id: 'editor', screen: '/hmi/edit', name: 'nav.edit_displays', steps: [
      ['choose', ['#doc-sel']],
      ['tools', ['#tools']],
      ['canvas', ['#canvas']],
      ['properties', ['#props']],
      ['save', ['#b-save']],
      ['release', ['#b-release']],
    ] },
    { id: 'io', screen: '/io', name: 'nav.io', steps: [
      ['grid', ['#g-points', '#g-attrs']],
      ['attributes', ['[data-tab="attrs"]']],
      ['import', ['#import']],
    ] },
    { id: 'calc', screen: '/calc', name: 'calc.title', steps: [
      ['list', ['#tags']],
      ['search', ['#search']],
    ] },
    { id: 'packages', screen: '/packages', name: 'nav.packages', steps: [
      ['list', ['#list']],
      ['package', ['#package']],
      ['new', ['#new']],
    ] },
    { id: 'layout', screen: '/hmi/layout', name: 'nav.layout', steps: [
      ['list', ['section:has(> #add)']],
      ['plan', ['#plan']],
      ['areas', ['#areas']],
      ['release', ['#release']],
    ] },
    { id: 'live', screen: '/#live', name: 'workspace.live_tags', steps: [
      ['tags', ['section:has(#rows)']],
      ['filter', ['#filter']],
      ['trend', ['section:has(#trend-tag)']],
    ] },
    { id: 'dashboard', screen: '/dashboard', name: 'sysv.title', steps: [
      ['servers', ['section:has(> #nodes)']],
      ['engines', ['section:has(> #engines)']],
    ] },
    { id: 'system', screen: '/system', name: 'nav.system', steps: [
      ['servers', ['section:has(> #tiles)']],
      ['alarms', ['#sys-alarms']],
      ['events', ['section:has(> #events)']],
    ] },
    { id: 'logs', screen: '/logs', name: 'nav.logs', steps: [
      ['filters', ['.bar:has(#f-node)']],
      ['list', ['#list']],
    ] },
    { id: 'diagnostics', screen: '/diagnostics', name: 'nav.diagnostics', steps: [
      ['plc', ['section:has(> #plc)']],
      ['historian', ['section:has(> #historian)']],
    ] },
    { id: 'nodes', screen: '/nodes', name: 'nodes.title', steps: [
      ['servers', ['section:has(> #nodes)']],
      ['plcs', ['section:has(> #plcs)']],
    ] },
    { id: 'environments', screen: '/environments', name: 'envs.title', steps: [
      ['list', ['#list']],
      ['new', ['#new']],
    ] },
    { id: 'simulation', screen: '/simulation', name: 'workspace.simulation', steps: [
      ['load', ['section:has(> #state)']],
      ['figures', ['section:has(> #figures)']],
    ] },
    { id: 'users', screen: '/users', name: 'nav.users', steps: [
      ['list', ['#table']],
      ['new', ['#new']],
      ['password', ['#own']],
    ] },
    { id: 'roles', screen: '/roles', name: 'nav.roles', steps: [
      ['table', ['#table']],
      ['new', ['#new']],
      ['save', ['#save']],
    ] },
    { id: 'rights', screen: '/rights', name: 'nav.rights', steps: [
      ['table', ['#table']],
      ['exception', ['#add']],
    ] },
    { id: 'directory', screen: '/directory', name: 'nav.directory', steps: [
      ['domain', ['section:has(#domain)']],
      ['groups', ['section:has(#groups)']],
      ['test', ['section:has(> #test)']],
    ] },
    { id: 'stations', screen: '/stations', name: 'nav.stations', steps: [
      ['list', ['#list', '#none']],
      ['monitors', ['#desk']],
      ['update', ['#program']],
    ] },
    { id: 'mqtt', screen: '/mqtt', name: 'nav.mqtt', steps: [
      ['state', ['section:has(#servers)']],
      ['broker', ['section:has(#own)']],
      ['what', ['section:has(#prefix)']],
    ] },
    { id: 'mail', screen: '/mail', name: 'nav.mail', steps: [
      ['rules', ['section:has(#rules)']],
      ['server', ['section:has(#s-host)']],
      ['log', ['section:has(#log)']],
    ] },
  ];
  const general = TOURS[0];
  // The tour of an address, as in WORKSPACES of /workspaces.js.
  const of = (path, hash) => TOURS.find(t => t.screen === (path === '/' ? '/' + hash : path)) || null;
  const api = { TOURS, ALARM_LINES, general, of };
  if (typeof module !== 'undefined') module.exports = api; else window.SkipperTourSteps = api;
})();
