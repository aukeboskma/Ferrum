// Texts of the client's own two pages. Everything else comes from the server.
const TEXTS = {
  en: {
    connecting: 'Connecting to Skipper…', lost: 'No connection to Skipper', lost_sub: 'The client keeps trying. The screens come back by themselves.',
    failed: 'The server does not show its screens', cert_new: 'The certificate of the server is not approved yet', cert_changed: 'The certificate of the server has changed',
    cert_sub: 'An engineer approves it in the client settings, after comparing the fingerprint.', settings: 'Settings', quit: 'Close', monitor: 'Monitor {n}',
    title: 'Skipper client', servers: 'Address of the Skipper server', servers_help: 'One per line, for example https://scada-a:8443. With two servers the client goes to the other one when the first fails.',
    near: 'Found on this network', near_again: 'Search again', near_busy: 'Searching…', near_use: 'Add', near_used: 'Added', near_screen: 'Screen server', near_plc: 'PLC server', near_test: 'test', near_simulation: 'simulation',
    near_help: 'Anybody on the network can answer here. Approve the certificate only when the fingerprint is right.', near_none: 'Nothing found. Servers in another part of the network (VLAN) do not show up here: type in the address.', near_failed: 'Cannot search on this PC: type in the address.',
    station: 'Name of this workstation', station_help: 'What each monitor shows is set up in Skipper under Workstations, with this name.',
    language: 'Language of this window', follow: 'As Windows', autostart: 'Start when this user logs in to Windows', awake: 'Keep the monitors on', locked: 'Locked: only an engineer closes the client or changes these settings',
    locked_help: 'To get in without a server: start skipper-client.exe --setup.', save: 'Save and connect', cancel: 'Cancel',
    cert_help: 'Compare this fingerprint with the one in the log of the server. The connection is only safe when both are the same.', cert_warn: 'It was approved before, but the server now has another certificate. That is right after a new installation or a renewed certificate. Otherwise somebody may be listening in: ask first.',
    cert_ok: 'I compared the fingerprint, it is the same', trust: 'Approve certificate',
  },
  nl: {
    connecting: 'Verbinden met Skipper…', lost: 'Geen verbinding met Skipper', lost_sub: 'De client blijft het proberen. De schermen komen vanzelf terug.',
    failed: 'De server toont zijn schermen niet', cert_new: 'Het certificaat van de server is nog niet goedgekeurd', cert_changed: 'Het certificaat van de server is veranderd',
    cert_sub: 'Een engineer keurt het goed in de clientinstellingen, na het vergelijken van de vingerafdruk.', settings: 'Instellingen', quit: 'Sluiten', monitor: 'Monitor {n}',
    title: 'Skipper-client', servers: 'Adres van de Skipper-server', servers_help: 'Eén per regel, bijvoorbeeld https://scada-a:8443. Bij twee servers gaat de client naar de andere als de eerste uitvalt.',
    near: 'Gevonden op dit netwerk', near_again: 'Opnieuw zoeken', near_busy: 'Zoeken…', near_use: 'Toevoegen', near_used: 'Toegevoegd', near_screen: 'Schermserver', near_plc: 'PLC-server', near_test: 'test', near_simulation: 'simulatie',
    near_help: 'Iedereen op het netwerk kan hier antwoorden. Keur het certificaat alleen goed als de vingerafdruk klopt.', near_none: 'Niets gevonden. Servers in een ander deel van het netwerk (VLAN) komen hier niet te staan: vul het adres zelf in.', near_failed: 'Zoeken lukt niet op deze pc: vul het adres zelf in.',
    station: 'Naam van deze werkplek', station_help: 'Wat elke monitor toont stel je in Skipper in bij Werkplekken, onder deze naam.',
    language: 'Taal van dit venster', follow: 'Zoals Windows', autostart: 'Starten als deze gebruiker inlogt in Windows', awake: 'Monitoren aan houden', locked: 'Vergrendeld: alleen een engineer sluit de client of wijzigt deze instellingen',
    locked_help: 'Zonder server erin komen: start skipper-client.exe --setup.', save: 'Opslaan en verbinden', cancel: 'Annuleren',
    cert_help: 'Vergelijk deze vingerafdruk met die in het logboek van de server. De verbinding is alleen veilig als ze gelijk zijn.', cert_warn: 'Er was al een certificaat goedgekeurd, maar de server heeft nu een ander. Dat klopt na een nieuwe installatie of een vernieuwd certificaat. Anders luistert er misschien iemand mee: vraag het eerst na.',
    cert_ok: 'Ik heb de vingerafdruk vergeleken, hij is gelijk', trust: 'Certificaat goedkeuren',
  },
};
const lang = D.language || (navigator.language.startsWith('nl') ? 'nl' : 'en');
const T = k => (TEXTS[lang] || TEXTS.en)[k];
document.documentElement.lang = lang;
document.querySelectorAll('[data-t]').forEach(e => { e.textContent = T(e.dataset.t); });
const send = m => window.ipc.postMessage(JSON.stringify(m));
