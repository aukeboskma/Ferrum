# Changelog

Alle noemenswaardige wijzigingen in Ferrum staan in dit bestand.
Het formaat volgt [Keep a Changelog](https://keepachangelog.com/nl/1.1.0/) en Ferrum
gebruikt [Semantic Versioning](https://semver.org/lang/nl/).

## [Unreleased]

### Gewijzigd
- De audit-database mag bij het starten ontbreken: de runtime blijft opnieuw verbinden en
  zet events zolang in de spool. Een verbroken verbinding wordt automatisch hersteld.
- DEXPI-import: objectnamen zonder streepje (`YV-110311` wordt `YV110311`), gelijk aan
  de tags in PLC, EPLAN en SCADA; uit te zetten met `strip_dashes = false`. Het
  voorbeeldpatroon leest gebied en sectie uit 2-4 letters + 6 cijfers.
- README is nu een Engelstalig overzicht met features, screenshots en roadmap; de
  uitgebreide Nederlandse handleiding staat in `docs/handleiding.md`.

### Toegevoegd
- Procesbeelden-editor als ontwikkelomgeving: animaties per element (kleur op conditie of
  waarde, knipperen, vullen, verplaatsen, draaien, tekst bij aanwijzen, klikbaar-als),
  klikacties op elk element (beeld, faceplate, schrijven, bit omzetten), groepen met
  eigen zichtbaarheid, elementenlijst per laag, zoeken en vervangen van objectnamen en
  tags, kopiëren en plakken tussen beelden en tabbladen, verdelen en gelijke maten,
  `/hmi/edit?d=<beeld>`.
- `ferrum step7 --plantmaster`: Tetra Pak PlantMaster-programma's (TPM6) worden
  templates `TP_Tank`, `TP_Lijn` en `TP_Xfer` met objecten op de echte adressen uit de
  AWL (xfer-status uit de `_USR_Xfer`-structs in het tank-DB, fasestatus als woord,
  stap, WorkID, BatchID). Afwijkende DB's krijgen I/O-overrides. Ingebouwde faceplates
  *TP Tank*, *TP Lijn* en *TP Xfer*; `routes` kan met `checked` een ander attribuut voor
  het vinkje lezen dan het schrijft. Zie `docs/plantmaster.md`.
- `ferrum step7 --plantmaster` leest ook xfer-structs in units die geen tank zijn
  (WW-units, lijnen), zoals `"WW123500".PL123100_XferIn`. Zo komen lijnen die alleen op
  een WW-unit aangesloten zijn ook in het importbestand.
- Voorbeeld `plantmaster_demo_plc`: een gesimuleerde S7 voor een PlantMaster-importbestand
  (tanks vullen en legen, lijnen produceren, xfers in de wachtrij of actief), om de
  processchermen zonder PLC te proberen. `TP_Tank.Level` heeft eenheid `%` en kaarten van
  `TP_Tank`/`TP_Lijn` tonen standaard de zinvolle waarden (materiaal, temperatuur,
  gewicht; stap, materiaal, batch-id).
- Store-and-forward naar schijf (nieuwe crate `ferrum-spool`, `[storage] spool_dir`):
  procesdata, alarmovergangen en audit-events die hun database niet bereiken gaan naar
  de lokale schijf en worden later in volgorde weggeschreven, ook na een herstart.
  Instelbaar maximum per spool; de systemd-unit maakt `/var/lib/ferrum` schrijfbaar.
- Gebruikersbeheer in de browser op `/users`: accounts, rollen, taal en uitschakelen in
  de configuratiedatabase (tabel `app_user`), eigen wachtwoord wijzigen, alles in de
  audit trail. `[[api.user]]` blijft als noodaccount.
- Redundantie: de alarmlijst (met bevestigingen) gaat mee naar de node die het overneemt
  en blijft bewaard over een herstart (tabel `alarm_current`, gevuld uit het journaal).
- Procesbeelden: tank/lijn-overzichten zoals in PlantMaster. Objectkaarten (`card`:
  status, rijen, niveaubalk, waarde in de kop), xfer-symbolen ▽/△ met volgnummer en
  faceplate *Xfer*, en een generator *Tank/lijn-matrix* in de editor. Faceplates kunnen
  tabbladen hebben en nieuwe bedienelementen: `routes` (bron/bestemming = xfers aanvragen),
  `interlocks` (voorwaarden met ✓/⛔) en `phaselist` (meerdere fasen per unit, Start
  geblokkeerd zolang een voorwaarde niet klopt). Ingebouwde faceplate *Lijn*. Waarden en
  kaartrijen kunnen een stapnummer als staptekst tonen. Demo uitgebreid met drie lijnen en
  xfers.
- Import uit AVEVA System Platform (Wonderware): een Galaxy dump (CSV, ook UTF-16) wordt
  omgezet naar Ferrum-templates, objecten en PLC's. Templates worden opgebouwd uit hun
  instances (UDA's, extensions, I/O, alarmen, historisering, deadband, eenheden); S7-
  adressen (`PLC01.Fast.DB110,REAL4`, `DB10.DBD4`, `MX10.3`, ...) worden een adrespatroon
  met `db`/`base` per object, afwijkingen worden overrides. Tagnamen naar de conventie
  (`YV_110311` → `YV110311`), ontbrekende areas, ISA-88/95-niveaus uit de containment.
  In `/eng` onder Importeren met preview, PLC-mapping, versies na opslaan en fouten;
  ook `ferrum aveva`. Zie `docs/aveva-import.md`.
- Engineering: Ferrum-bestanden (JSON of CSV) importeren via bestandskeuze, objecten
  exporteren als Ferrum-bestand (templatebibliotheek), alarmen per object
  (`overrides.<attr>.alarms`) en I/O per object loskoppelen (`-`).
- Bulk opslaan is veel sneller: configuratie indexeert op naam en gebruikt voorbereide
  statements, de audit trail schrijft een batch in één transactie (`record_many`);
  12.000 objecten in ±7 s in plaats van ±33 s (debug-build).
- Meertaligheid: Engels is de basistaal van alle schermen (operator, engineering, trend,
  procesbeelden, faceplates), Nederlands wordt meegeleverd. Taal per gebruiker
  (taalmenu, `language` per gebruiker, `[i18n] default_language`), extra talen als
  catalogusbestand in `[i18n] dir`, datum- en getalnotatie per taal. Vertaalbare
  omschrijvingen (`description_i18n`), alarmteksten (`message_i18n`), teksten in
  procesbeelden (`<veld>_i18n`) en staptekstcatalogus per taal met terugval. Zie
  `docs/i18n.md`.
- Grafische procesbeelden (`/hmi`) en editor (`/hmi/edit`): lagen (P&ID, tanks/lijnen/
  machines, waarden, tagnamen; operator mag lagen aan/uit zetten), vrij te plaatsen
  leidingen met stromingsanimatie, symbolen, waarden met eigen opmaak, balken, knoppen en
  afbeeldingen; tagnamen verschuifbaar of op een eigen laag. Symbooleditor met
  toestanden op voorwaarden, faceplate-editor per template (waarden, Auto/Hand-knoppen,
  setpoints, ISA-88-fasebediening, alarmen, trend) met rechtermuisknopmenu. Beelden,
  symbolen en faceplates hebben eigen SemVer-versies (`hmi_doc`) en een vrijgegeven
  versie voor operators (`hmi_release`); opslaan en vrijgeven geaudit.
- `/api/write` neemt een optioneel veld `via` mee in de audit trail.
- `deploy/examples/hmi-demo.json` en voorbeeld `hmi_demo_plc` (gesimuleerde S7).
- MQTT-publisher (`ferrum-mqtt`, `[mqtt]` in de runtime): waarden en alarmen naar een
  broker in een unified namespace met topics volgens de ISA-95-hiërarchie. Per attribuut
  `publish` en `publish_deadband` op de template, per instantie te overschrijven, in het
  engineeringscherm. Alleen bij wijziging, bundelen per `flush_ms`, retained, begrensde
  wachtrij (alleen de nieuwste waarde per tag), alles opnieuw na een reconnect, oude topics
  opruimen na een deploy. Alarmen als retained toestand per alarm, eventstroom en
  overzicht. Node-status met last will, alleen de actieve node publiceert. TLS (eigen CA,
  optioneel clientcertificaat) en login. Status in `/api/info` en het bedienscherm.
  Belastingstest: `cargo run --release -p ferrum-mqtt --example bench`.
- Trendtool (`/trend`): tot 16 pennen, trapjeslijn als standaard (deadband: een waarde
  geldt tot de volgende, en elke pen begint met de waarde van vóór het venster), lange
  periodes per schermkolom samengevat tot eerste/laatste/min/max zodat pieken zichtbaar
  blijven, feiten als lijn of baan en dimensies als baan of achtergrondvlak (stap met
  tekst), batch- en fasetijdlijn per unit, alarmen, cursor met referentie en Δ, zoomen
  en schuiven, live meelopen, batches vergelijken vanaf de start, CSV, opgeslagen trends
  en deelbare link. Klik op een fase opent een ingezoomde trend met de feiten van die
  unit (of de opgeslagen faseweergave).
- Stapteksten met fase per stapnummer (`step_text`, scope unit, template of `*`) en
  faseweergaven (`phase_view`) in de configuratiedatabase; bewerken door een engineer
  vanuit de trendtool, geaudit; werklijst van stappen zonder tekst (`/api/trend/missing`).
- Historian: `reader::catalog`, `last_before`, `count` en `envelope`.
- Engineeringscherm in de browser (`/eng`, rol `engineer`): objecten, templates
  (attributen, alarmen, scripts, batchkoppeling) en PLC's bewerken, wijzigingen vooraf
  controleren met de nieuwe versienummers, opslaan, deployen en historie bekijken;
  alles geaudit. `ConfigStore::preview` controleert wijzigingen zonder op te slaan.
- Het deployplan noemt ook oudertemplates van gebruikte templates.
- `ferrum-events`: tabel `batch_event` (ISA-88: batch en stap start/einde, hold, restart,
  met workid en batchid) in de historian-database, en afleiding van events uit de
  contexttags per unit.
- `ferrum-dwh` en `ferrum-dwh`-CLI: datawarehouse in een aparte database met sterschema;
  tijdgewogen uur- en minuutwaarden (correct bij deadband), soorten per tag (feit of
  dimensie), batches, stappen en waarden per stap, rapportviews `rpt.*`, herladen bij
  laat binnenkomende data, actief/stand-by via een advisory lock.
- `ferrum-sim` en `ferrum-sim`-CLI: gesimuleerde zuivelinstallatie met werkorders,
  batches, stappen, holds en deadband-logging, als historie of live.
- `deploy/install-test-ubuntu.sh`: testmachine op kale Ubuntu 24.04 inrichten
  (PostgreSQL + TimescaleDB, databases, Rust, bouwen, PLC-netwerkkaart, Claude Code, demo),
  en `deploy/ferrum-dwh.service`.
- Historian: tabel `backfill_range` registreert tijdvakken waarin samples te laat zijn
  geschreven (`HistorianConfig::late_after`, standaard 5 minuten).
- Rust-workspace met `ferrum-core` (waarden, kwaliteit, samples, SemVer-hulpfuncties).
- `ferrum-s7`: S7Comm-driver voor S7-300/400 met STEP 7-adressen (Engels en Duits),
  leesoptimalisatie, echte bit-writes, per-item foutafhandeling, scan groups,
  automatisch herverbinden en statusinformatie.
- `ferrum-s7` CLI om de driver tegen een echte PLC te testen (`info`, `read`, `write`, `poll`, `bench`).
- Gesimuleerde PLC (`cargo run -p ferrum-s7 --example simulator`).
- `ferrum-historian`: procesdata naar PostgreSQL, TimescaleDB-hypertable met compressie
  als die extensie er is; bulk-writes met `COPY BINARY`, buffer bij databasestoring,
  ruwe en geaggregeerde queries.
- `ferrum-audit`: audit trail in een aparte database, append-only (trigger) met
  SHA-256-hashketen en verificatie.
- `ferrum-runtime`: datalogger-service (PLC's naar historian, systeemgebeurtenissen naar
  audit), TOML-configuratie met CSV-import van tags, systemd-unit.
- `ferrum-model`: objectmodel met templates (overerving, adrespatronen), instanties,
  ISA-88/95-hiërarchie, SemVer per object afgeleid uit de wijziging, deployplan,
  bulk-aanmaak uit CSV, JSON en genummerde series.
- `ferrum-config`: configuratiedatabase met onveranderlijke versies per object,
  deployments per node en rapportage van draaiende versies.
- `ferrum` CLI: import, series, delete, validate, tags, export, deploy, history, running.
- `ferrum-runtime` kan zijn configuratie uit de configuratiedatabase halen (`[config_db]`),
  logt alleen attributen met *historize*, en pikt nieuwe deployments automatisch op.
- `ferrum-runtime` (was `ferrum-logger`): bedien-API met REST en WebSocket, HTTP Basic
  login met Argon2 en rollen (viewer/operator/engineer), bediening met audit van elke
  poging, historie-endpoint, en een eerste HTML5-bedienscherm (live, trend, schrijven, audit).
- `ferrum-alarms`: alarmen op attributen (boven/onder met deadband, discreet), prioriteit,
  ISA-18.2-toestanden, alarmjournaal; in de runtime: alarmlijst, bevestigen (geaudit) en
  alarmpaneel in het bedienscherm.
- Redundantie: twee of meer runtimes met dezelfde `[redundancy] group` vormen een
  actief/stand-by-paar via een lease in de configuratiedatabase. Alleen de actieve node
  pollt PLC's; de stand-by neemt over na `ttl_ms` (standaard 3 s), bij netjes stoppen direct.
- `ferrum-dexpi`: DEXPI 2.0-import (apparatuur, instrumenten, kleppen) met instelbare
  mapping naar templates en ISA-95-hiërarchie uit tagnummers; `ferrum dexpi` maakt er een
  CSV-voorstel van om in Excel aan te vullen.
- Scripts in Python op templates (interval of bij wijziging), uitgevoerd in een aparte
  script host die de runtime bewaakt: timeouts, herstart, vastlopende scripts uitgezet tot
  de volgende deploy, fouten en mislukte writes in de audit trail, `GET /api/scripts`.
- Deployplan toont nu ook gewijzigde templates (bijv. een aangepast script).
- `ferrum-step7` en `ferrum step7`: symbooltabel (.SDF/.ASC/.SEQ) en AWL-bronnen
  (UDT's, DB's, FB-interfaces) inlezen en per DB-element het absolute adres berekenen;
  uitvoer in het tag-CSV-formaat van de runtime.
- Bedienscherm: tab Objecten met ISA-95-objectboom en faceplate per object (waarden,
  schrijven, alarmen, scripts, versies); `GET /api/objects`.
- Alarmmeldingen tonen REAL-waarden met hooguit 2 decimalen.
- Deadband-logging: `log_deadband` per attribuut, override per instantie, maximaal
  interval `[historian] max_interval_s`; statistiek in het runtime-log.
- Belastingstest voor de historian (`ferrum-historian` example `load`).
- `role` per attribuut (analog, flow, counter, digital, state, identity) en `batch` op
  unit-templates: welke attributen batch-id, work-id, stap, product en recept zijn.
- CI met rustfmt, clippy en tests (inclusief PostgreSQL/TimescaleDB).
