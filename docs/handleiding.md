# Skipper: handleiding (Nederlands)

> Zoek je hulp bij een scherm? Zie [Hulp bij Skipper](help/nl/README.md), ook in Skipper zelf met F1.
>
> This is the detailed Dutch manual. For the English overview, see the [README](../README.md).

Skipper is een SCADA-platform voor Siemens-PLC's, geschreven in Rust, bedoeld om op
Linux (Ubuntu) te draaien. Het ontwerp staat in het projectdocument; deze repository
bevat de code.

> Status: fase 1 in opbouw. Nog niet geschikt voor productie.

## Wat er nu is

| Crate / app            | Inhoud                                                                 |
|------------------------|------------------------------------------------------------------------|
| `crates/skipper-core`   | Gedeelde typen: `Value`, `DataType`, `Quality`, `Sample`, SemVer-hulp  |
| `crates/skipper-s7`     | S7Comm-driver voor S7-300/400 (en S7-1200/1500 met PUT/GET)            |
| `crates/skipper-opcua`  | OPC UA-client voor de S7-1500 en andere OPC UA-servers, zie [opc-ua.md](opc-ua.md) |
| `crates/skipper-fetch`  | Waarden uit andere software via REST en SQL, zie [rest-sql.md](rest-sql.md) |
| `crates/skipper-historian` | Procesdata naar PostgreSQL/TimescaleDB, bulk-writes, queries        |
| `crates/skipper-analytics` | Formules over tags en tijd, voor berekende waarden                   |
| `crates/skipper-audit`  | Audit trail in een aparte database, append-only met hashketen          |
| `crates/skipper-model`  | Objectmodel: templates, instanties, ISA-88/95-hiërarchie, SemVer per object, deployplan, bulk-import |
| `crates/skipper-alarms` | Alarmengine met ISA-18.2-toestanden en alarmjournaal                    |
| `crates/skipper-dexpi`  | DEXPI 2.0-import: apparatuur, instrumenten en kleppen uit P&ID's als voorstel voor objecten |
| `crates/skipper-step7`  | STEP 7 Classic-import: symbooltabel (.SDF/.ASC/.SEQ) en AWL-bronnen met adresberekening van DB's |
| `crates/skipper-config` | Configuratiedatabase: elke wijziging een nieuwe versie, deployments, "wat draait waar" |
| `crates/skipper-events` | Batch-events (ISA-88) in de historian-database, afgeleid uit workid, batchid, product en stap per unit |
| `crates/skipper-dwh`    | Datawarehouse: tijdgewogen uur- en minuutwaarden, batches, stappen en KPI-basis in een apart sterschema |
| `crates/skipper-monitor` | Systeembewaking: gebeurtenissen met hun oorzaak, gezondheid per proces en machinecijfers in een aparte database `skipper_monitor` |
| `crates/skipper-mqtt`   | MQTT-publisher: waarden en alarmen in een unified namespace met ISA-95-topics, TLS, alleen bij wijziging |
| `crates/skipper-sim`    | Gesimuleerde zuivelinstallatie (pasteur, twee fermentatietanks) met batches, stappen en deadband |
| `crates/skipper-snmp`   | Status en waarden van switches en UPS'en via SNMP ([snmp.md](snmp.md)) |
| `apps/skipper-agent`    | Agent op elke VM: CPU per core, geheugen, schijven, netwerk en de services van de rol ([systeembewaking.md](systeembewaking.md)) |
| `apps/skipper-cli`      | Engineering-CLI `skipper`: importeren, series aanmaken, valideren, deployen, historie |
| `apps/skipper-s7-cli`   | Commandoregeltool `skipper-s7` om de driver tegen een PLC te testen      |
| `apps/skipper-runtime`  | Runtime-node: PLC's → historian, bedien-API (REST/WebSocket) en HTML5-bedienscherm, audit |
| `apps/skipper-dwh-cli`  | Laadtool `skipper-dwh`: vult het datawarehouse vanuit de historian (actief/stand-by) |
| `apps/skipper-sim-cli`  | `skipper-sim`: vult een historian met gesimuleerde fabrieksdata, als historie of live |

### De S7-driver

- STEP 7-adressen zoals in SIMATIC Manager, Engels én Duits: `DB10.DBX4.0`,
  `DB10.DBD8:REAL`, `DB1.DBB20:STRING[32]`, `E0.1`/`I0.1`, `AW4`/`QW4`, `MW10`, `PEW256`, `T5`, `Z3`.
- Leesoptimalisatie: tags in hetzelfde gebied worden samengevoegd en de PDU's
  zo vol mogelijk gepakt (max. 20 items per job). 1.000 WORD-tags in één DB
  zijn zo een handvol jobs per cyclus.
- Fouten per item: één fout adres (bijv. een DB die niet geladen is) maakt
  alleen die tag *bad*; de driver isoleert zo'n tag automatisch.
- Echte bit-writes (transport size BIT): een commando-bit schrijven raakt de
  andere 7 bits in die byte niet.
- Writes gaan voor polling, en na een write wordt de betreffende scan group
  direct opnieuw gelezen.
- Kwaliteit per tag (`good`, `bad (CommFailure)`, ...), laatste waarde blijft bewaard.
- Automatisch herverbinden met exponentiële back-off.
- Status: cycli, jobs, overruns, itemfouten en cyclustijd per scan group.

De verbinding (COTP en PDU-onderhandeling) komt uit de crate
[`snap7-client`](https://crates.io/crates/snap7-client); de lees- en schrijfjobs
codeert Skipper zelf, omdat de high-level API van die crate geen per-item
resultaten en geen bit-writes heeft.

## Testen tegen een S7-300

Stap voor stap, met een lege VM: [test-s7-300.md](test-s7-300.md).

Benodigd: Rust 1.92+ (`curl https://sh.rustup.rs -sSf | sh`) op een Ubuntu-machine
die de PLC kan bereiken (TCP-poort 102 open in de firewall/VLAN).

```bash
cargo build --release
B=target/release/skipper-s7

# Verbinden en CPU-gegevens tonen (S7-300 via CP: rack 0, slot 2)
$B --host 192.168.0.10 --rack 0 --slot 2 info

# Eenmalig lezen
$B --host 192.168.0.10 read DB10.DBD0:REAL DB10.DBX4.0 MW20

# Schrijven (let op: dit schrijft echt in de PLC)
$B --host 192.168.0.10 write DB99.DBW0:INT 42

# Wijzigingen volgen
$B --host 192.168.0.10 poll --interval 500 DB10.DBD0:REAL DB10.DBX4.0

# Doorvoer meten: 1.000 WORDs uit DB10, 30 seconden
$B --host 192.168.0.10 bench --db 10 --count 1000 --seconds 30
```

Gebruik `RUST_LOG=debug` voor details over verbinding en leesplan.
Slot: 2 voor S7-300, meestal 3 voor S7-400 (kijk in HW Config), 1 voor S7-1500.

Zonder hardware kan het met de simulator:

```bash
cargo run -p skipper-s7 --example simulator -- 127.0.0.1:10102
cargo run -p skipper-s7-cli -- --host 127.0.0.1:10102 poll DB1.DBD0:REAL DB1.DBX4.0
```

## Runtime: datalogger en bedienscherm

De eerste bruikbare toepassing: alle wijzigingen van de geconfigureerde tags
gaan naar de historian, en systeemgebeurtenissen (start/stop, PLC verbonden of
weg) naar de aparte auditdatabase.

```bash
sudo -u postgres createuser -P skipper
sudo -u postgres createdb -O skipper skipper_history
sudo -u postgres createdb -O skipper skipper_audit
cp deploy/runtime.example.toml runtime.toml       # aanpassen
SKIPPER_DB_PASSWORD=... target/release/skipper-runtime -c runtime.toml --check
SKIPPER_DB_PASSWORD=... target/release/skipper-runtime -c runtime.toml
```

Is TimescaleDB geïnstalleerd, dan maakt de historian er automatisch een
gecomprimeerde hypertable van; anders werkt het op gewone PostgreSQL.
Zie `deploy/skipper-runtime.service` voor draaien als systemd-service.

De TOML-configuratie is tijdelijk: in fase 2 komt de configuratie in de database
en bewerk je die in de engineering-GUI.

### Bedienscherm en API

Met een `[api]`-sectie in `runtime.toml` start de runtime ook een webserver:

```toml
[api]
bind = "0.0.0.0:8443"
tls = true                     # HTTPS, zie hieronder
[[api.user]]
name = "auke"
password_hash = "..."           # skipper-runtime --hash-password 'wachtwoord'
role = "engineer"               # viewer | operator | maintenance | supervisor | engineer
```

Op `https://<server>:8443/` staat een eerste HTML5-bedienscherm: live waarden via
WebSocket, kwaliteit per tag, trend uit de historian en schrijven naar schrijfbare
attributen (rol *operator*). Elke bediening, ook een geweigerde, komt met oude en nieuwe
waarde, gebruiker en opmerking in de audit trail. Engineers zien de audit trail in het scherm.
Alarmen definieer je op attributen in de template (zie `deploy/examples/library.json`):
grens boven/onder met deadband, of een discreet alarm op een bit, met prioriteit 1–999 (1 is het meest urgent; zie [alarms.md](alarms.md)).
Ze volgen ISA-18.2: een alarm dat vanzelf herstelt blijft in de lijst tot iemand het
bevestigt. Elke overgang gaat naar het alarmjournaal, elke bevestiging naar de audit trail.

Dit is een begin; de echte procesbeelden (SVG, editor) volgen in fase 3.

### HTTPS

Met `tls = true` in `[api]` spreekt de runtime zelf HTTPS; een nginx- of Caddy-proxy is
niet meer nodig. Wachtwoorden, sessiecookies en live waarden (WebSocket, dan `wss://`)
gaan dan versleuteld over het netwerk.

```toml
[api]
bind = "0.0.0.0:8443"
tls = true
# Eigen certificaat van de bedrijfs-CA (PEM). Weglaten = zelfgemaakt certificaat.
# tls_cert = "/etc/skipper/tls/scada.crt"
# tls_key  = "/etc/skipper/tls/scada.key"
# tls_names = ["scada-a.fabriek.local", "10.10.1.20"]  # extra namen, alleen zelfgemaakt
http_redirect = "0.0.0.0:8080"   # oude http://-links sturen door naar https://
```

- **Zonder eigen certificaat** maakt de runtime bij de eerste start een zelfondertekend
  certificaat (10 jaar geldig) in `/var/lib/skipper/tls` en gebruikt dat daarna steeds.
  Het geldt voor de hostnaam, `localhost`, het bind-adres en `tls_names`. De browser
  waarschuwt de eerste keer; de SHA-256-vingerafdruk staat in de log
  (`TLS certificate fingerprint`), zodat je kunt controleren dat het de goede server is.
  Wil je geen waarschuwing, importeer het certificaat dan als vertrouwd op de
  bedienstations, of gebruik een certificaat van de eigen CA.
- **Met eigen certificaat** (`tls_cert` en `tls_key`) kijkt de runtime elke minuut of de
  bestanden zijn vervangen en laadt hij ze zonder herstart opnieuw. Tot het nieuwe paar
  klopt, blijft het oude in gebruik.
- Elke pagina krijgt beveiligingsheaders (`X-Content-Type-Options`, `X-Frame-Options`,
  `Referrer-Policy`), en met HTTPS `Strict-Transport-Security`.
- Poort 443 in plaats van 8443 kan ook; zet dan `AmbientCapabilities=CAP_NET_BIND_SERVICE`
  aan in de systemd-unit (staat er als commentaar in).
- Zonder `tls` werkt alles zoals voorheen over gewoon HTTP, met een waarschuwing in de log.

### Gebruikers beheren

Met een `[config_db]` beheer je de gebruikers in de browser op `/users` (rol
*engineer*, ook bereikbaar via de link *Users* in het engineeringscherm). Daar maak je
accounts aan, kies je de rol (viewer, operator, maintenance, supervisor, engineer) en taal, zet je een account
uit of verwijder je het. Elke wijziging komt in de audit trail (categorie *security*),
zonder wachtwoorden. Iedere gebruiker kan op dezelfde pagina zijn eigen wachtwoord
wijzigen; daarvoor is het huidige wachtwoord nodig. Wachtwoorden zijn minstens 8 tekens
en worden als Argon2-hash in de tabel `app_user` van de configuratiedatabase bewaard.

Alle runtime-nodes lezen de gebruikers elke 10 seconden opnieuw in, dus een wijziging
op de ene node werkt binnen seconden ook op de andere. Een uitgeschakeld account of een
nieuw wachtwoord werkt direct.

De gebruikers in `[[api.user]]` blijven bestaan als **noodaccounts**: ze werken ook als
de configuratiedatabase niet bereikbaar is. De pagina toont ze, maar je wijzigt ze
alleen in `runtime.toml`. Houd er minstens één engineer-noodaccount in.

### Inloggen met Windows-accounts

Op `/directory` koppel je groepen in Active Directory aan een rol. Gebruikers loggen dan in
met hun Windows-naam en -wachtwoord. Zie [windows-accounts.md](windows-accounts.md) (Engels).

### Inloggen en uitloggen

De schermen sturen je naar het inlogscherm `/login` als je niet ingelogd bent; na het
inloggen kom je terug op de pagina die je opende. Rechtsboven naast je naam staat op elk
scherm de knop *Uitloggen*. De runtime onthoudt het inloggen met een sessiecookie
(`HttpOnly`, `SameSite=Strict`, met HTTPS ook `Secure`); uitloggen beëindigt de sessie op
de server, dus een gekopieerde cookie is daarna niets meer waard.

De achtergrond van het inlogscherm beweegt langzaam. Staan de animatie-effecten van
Windows uit (*Instellingen > Toegankelijkheid > Visuele effecten*), dan staat hij stil.

```toml
[api]
session_idle_minutes = 720   # sessie vervalt na 12 uur niet gebruiken (standaard)
session_max_hours = 168      # en uiterlijk 7 dagen na inloggen (standaard)
```

- Met een `[config_db]` staan de sessies ook in de tabel `app_session` (alleen een
  SHA-256 van de sessiesleutel). Neemt de andere node het over of herstart de runtime,
  dan blijven de bedienaars ingelogd.
- De rol wordt bij elk verzoek opnieuw opgezocht: een andere rol of een uitgeschakeld
  account werkt direct. Een nieuw wachtwoord of een uitgeschakeld of verwijderd account
  beëindigt de sessies van die gebruiker; wie zijn eigen wachtwoord wijzigt, blijft op dat
  scherm ingelogd en wordt overal anders uitgelogd.
- Na 5 verkeerde wachtwoorden binnen 10 minuten is inloggen met die gebruikersnaam 5
  minuten geblokkeerd.
- Elke inlogpoging (gelukt, mislukt of geblokkeerd) en elk uitloggen komt in de audit
  trail (categorie *security*), met het station (browser of proxy-adres).
- Scripts en tools blijven HTTP Basic auth gebruiken (`curl -u naam:wachtwoord ...`).

### Store-and-forward

Valt de historian-, audit- of configuratiedatabase even weg, dan gaat er niets verloren
zolang `[storage] spool_dir` is ingesteld:

```toml
[storage]
spool_dir = "/var/lib/skipper/spool"   # de systemd-unit maakt /var/lib/skipper schrijfbaar
historian_spool_max_mb = 20480        # standaard 20 GB; daarboven gaat de oudste procesdata weg
```

- **Procesdata** gaat eerst naar een buffer in geheugen en, zodra de database niet
  bereikbaar is of de buffer vol raakt, naar `spool_dir/historian`. Is de database terug,
  dan schrijft de runtime eerst de nieuwe waarden en daarna de achterstand, oudste eerst,
  in porties zodat de live data blijft doorlopen. Late data wordt in `backfill_range`
  gemeld, zodat het datawarehouse die periode opnieuw berekent.
- **Alarmovergangen** en **audit-events** gaan naar `spool_dir/alarms` en
  `spool_dir/audit` en worden in de oorspronkelijke volgorde weggeschreven. Nieuwe events
  sluiten achter de wachtende aan, zodat de hash-keten van de audit trail de echte
  volgorde houdt.
- De spool staat op schijf en overleeft een herstart of crash van de runtime. Hooguit
  wordt na een crash een kleine portie dubbel geschreven, nooit iets overgeslagen.
- Hoeveel er wacht staat in het statusbericht van de historian in de log
  (`spool_bytes`, `forwarded`).

Ter vergelijking: zonder spool is de buffer in geheugen bij 25.000 samples per seconde
na ongeveer 80 seconden vol.

### Trendtool

`/trend` (rol `viewer`) tekent historie uit de historian. Hoe een pen getekend wordt
volgt uit de rol van het attribuut (feit: analoog, debiet, teller, digitaal; dimensie:
stap/toestand, identificatie); zonder rol schat Skipper het uit de tagnaam en kun je het
per pen wijzigen.

- **Trapjeslijn standaard.** Met deadband-logging geldt een waarde tot de volgende; elke
  pen begint met de laatste waarde van vóór het venster. Per pen kan ook `lijn`.
- **Stap als achtergrond.** Een stap-pen kleurt de achtergrond per stap met nummer en
  tekst, zodat je bij elk feit ziet in welke stap het was. Andere dimensies en digitale
  signalen krijgen een eigen baan.
- **Batches en fasen.** Boven de grafiek per unit de batches (batch-id, product,
  work-id, holds) en de fasen (opeenvolgende stappen met dezelfde fase in de
  staptekstcatalogus, of fase-events uit `batch_event`). Klik op een batch om erop in te
  zoomen, klik op een fase om een nieuwe trend te openen met de feiten van die unit. Een
  engineer bewaart de pennen daar als *faseweergave* voor die unit of dat type.
- **Alarmen** uit het alarmjournaal als baan, met de start als stippellijn.
- **Batches vergelijken**: tot 8 batches over elkaar vanaf hun start, met de stappen van
  de referentiebatch als achtergrond en Δ ten opzichte van die referentie.
- **Stapteksten** (knop *Stapteksten*, of *Teksten…* bij een stap-pen): tekst en fase per
  stapnummer, voor één unit, een template of alle units. Staat in de configuratiedatabase
  (`[config_db]` nodig) en elke wijziging komt in de audit trail. De werklijst toont
  stappen die de afgelopen 30 dagen liepen zonder tekst.
- **Grenslijnen.** De analoge alarmgrenzen van een tag (HI, LO, ...) staan als
  stippellijn in de kleur van hun prioriteit op de pen.
- **Bedieningen en notities** staan op een eigen tijdlijn (*acties*). Bedieningen komen
  uit de audit trail (schrijfacties en alarmbevestigingen op de pennen, mislukte in rood),
  met wie, oud → nieuw en de opmerking. Een operator zet een **notitie** op een tijdstip
  met de knop *Notitie* of met rechtsklik in de trend; staat er een referentiecursor, dan
  geldt de notitie voor de periode tussen beide cursors. Notities staan in de
  historian-database (`trend_note`), worden nooit gewist (verwijderen markeert ze) en
  komen in de audit trail.
- **Vergelijk met gisteren.** *Vergelijk…* bij een pen voegt dezelfde tag toe,
  verschoven met 1 uur tot 28 dagen, gestippeld getekend.
- **Gestapeld** zet elke feit-pen in een eigen strook met een eigen schaal.
- **Geen gegevens**: een periode waarin geen enkele Skipper-server gegevens verzamelde
  (alle servers uit of gecrasht) is een grijs gearceerd vlak; de lijnen stoppen aan het begin
  en gaan verder met de eerste waarde daarna. Een waarde die door de deadband lang gelijk
  blijft, is geen gat. De runtime houdt daarvoor in de historian bij wanneer hij verzamelt
  (`collect_span`); oudere gegevens van vóór die tabel tonen geen gaten.
- **Fasen** (vinkje naast *Batches*): een tijdlijn met per fase van de units in de trend
  (bv. WW100100 Prod, WW100100 CIP) een balk van het moment dat de fase *Running* wordt
  tot ze niet meer *Running* of *Held* is, met begin- en eindtijd en duur. Vasthouden is
  een oranje streep, een afgebroken of gestopte fase eindigt rood, alarmen van de fase
  staan als driehoekjes op de balk. Aanwijzen zet begin en eind als stippellijn in de
  trend; klikken zoomt in op die fase. De fasen komen uit het statuswoord in de historian
  (`<unit>_<fase>.State`, `<unit>.<fase>_State` of `_PL`).
- **Object…** kiest een object (bv. WW100100) in een boom met zoeken en voegt tags toe
  van het object en alles eronder: kinderen in het model en objecten met de naam als
  deel (WW100100_CIP, TA100101_WW100100_Xfer). Filter op soort of tekst; het begint met
  de eigen feiten en de stap van het object, binnen het maximum van 16 pennen.
  *Opslaan als groep* bewaart de keuze als groep (bv. Temperaturen) met `{object}` in
  plaats van de objectnaam; kies daarna een ander object van hetzelfde template en de
  groep vinkt daar dezelfde tags aan. Groepen staan in de trendbibliotheek, eventueel
  gedeeld.
- **Formule…** tekent een berekening over tags als pen, bv.
  `avg(PA100100.Power, 1h) / avg(PA100100.Flow, 1h)`. Een engineer bewaart hem in hetzelfde
  venster als tag; na de volgende deploy berekent en bewaart Skipper de waarde doorlopend en
  is hij te gebruiken in trends, beelden, alarmen en rapporten. Op *Ontwikkelen > Berekende
  waarden* (`/calc`) laat je hem ook over het verleden berekenen. Zie
  [calculations.md](calculations.md) (Engels).
- **Gebeurtenissen vastleggen** (bij *Bewaren als tag*) bewaart elke periode waarin een
  voorwaarde waar is, zoals `PA100100.Power < 1` voor stilstand. Op *Gebeurtenissen*
  (`/events`) kiest een operator de reden en zie je de tijd per reden; een engineer beheert
  daar de lijsten met redenen. In de trend staat er een balk per gebeurtenis. Op *E-mail*
  (`/mail`) kies je wie een mail krijgt als het te lang duurt. Zie
  [events.md](events.md) (Engels).
- **X tegen Y** zet twee metingen tegen elkaar uit, zoals druk tegen flow, met kleur per tijd,
  stap of batch. Klik op een punt om dat moment in de tijd te zien. Zie
  [trend-xy.md](trend-xy.md) (Engels).
- **Referentiebatch:** een engineer zet op *Batches* een goede batch vast; volgende batches van
  die unit worden daar vanzelf mee vergeleken. Zie [batch-report.md](batch-report.md) (Engels).
- **Trendbibliotheek** (*Trends…* en *Opslaan*): trends staan in de configuratiedatabase
  (`trend_set`) in mappen, dus op elke werkplek te vinden. Een operator of engineer kan
  een trend delen met iedereen; een gedeelde trend wijzigt alleen de eigenaar of een
  engineer. `?set=<id>` in de adresbalk opent een opgeslagen trend. Trends die nog in de
  browser stonden kun je met één knop importeren.
- Slepen = inzoomen, Shift+slepen = schuiven, pijltjestoetsen ← → = terug en vooruit in de
  tijd, ↑ ↓ = uit- en inzoomen, klik = referentiecursor, dubbelklik = vorige zoom. *Link* kopieert een link naar precies deze trend.

Over lange periodes stuurt de server per schermkolom eerste, laatste, minimum en maximum
in plaats van gemiddelden, zodat een piek van een seconde in een maand zichtbaar blijft.

### Procesbeelden, symbolen en faceplates

`/hmi` (rol `viewer`) toont de grafische procesbeelden, `/hmi/edit` (rol `engineer`) is
de editor. Alles staat in de configuratiedatabase (`[config_db]` nodig) met een eigen
SemVer-historie per beeld, symbool en faceplate (iets verwijderd = MAJOR, iets
toegevoegd = MINOR, verplaatst of anders ingesteld = PATCH). Operators zien alleen de
**vrijgegeven** versie; een engineer kan doorwerken, een concept bekijken met
*Voorbeeld* en een oudere versie opnieuw vrijgeven. Opslaan en vrijgeven komen in de
audit trail.

- **Lagen.** Een beeld begint met de lagen *P&ID*, *Tanks, lijnen en machines*,
  *Waarden* en *Tagnamen*; toevoegen, hernoemen, verschuiven en verwijderen kan. Per laag:
  standaard zichtbaar, vergrendeld in de editor, en of de operator hem aan/uit mag zetten.
  Een P&ID-tekening (PNG, JPEG of SVG) kan als ondergrond op de P&ID-laag.
- **Elementen** zet je vrij neer: leidingen (met stromingsanimatie op een tag), vlakken,
  teksten, symbolen, waarden, balken, knoppen (naar ander beeld, faceplate of waarde
  schrijven) en afbeeldingen. Waarden hebben een eigen opmaak (`T {value} {unit}`),
  decimalen, eenheid en een lijst waarde → tekst (bv. faseteksten).
- **Objecten koppelen.** Sleep een gedeployd object op het beeld: het krijgt het
  symbool en de faceplate van zijn template. Sleep een attribuut voor een waarde
  (temperatuur, niveau, …).
- **Tagnamen** staan standaard onder het symbool; kies boven/links/rechts of sleep ze naar
  een vrije plek. Ze kunnen op een eigen laag, zodat de operator ze aan/uit zet.
- **Symbolen** (klep, regelklep, pomp, motor, roerwerk, tank, silo, warmtewisselaar,
  instrument, filter, schakelaar en ruim negentig andere, zie [symbolen.md](symbolen.md))
  zijn ingebouwd, per groep te vinden met een zoekveld, en aan te passen in de symbooleditor:
  vormen tekenen en toestanden met voorwaarden (`IsOpen == true && IsDicht == true`),
  kleur en knipperen. Wie een ingebouwd symbool opslaat, vervangt het overal.
- **Trend in beelden en faceplates.** Het element *Trend* in de editor zet een kleine
  trend in een procesbeeld; in een faceplate toont het control *Trend* met *Grafiek hier
  tonen* de grafiek in een tabblad (TP Tank en TP Lijn hebben een tabblad *Grafiek*). De
  stap staat als gekleurd vlak op de achtergrond, met 1 u / 8 u / 1 d / 7 d en een link
  naar de volledige trendtool ([trend-in-beelden.md](trend-in-beelden.md)).
- **Faceplates** per template: waarden, toestandteksten, knoppen (bv. Auto/Hand,
  open/dicht, alleen als `Hand == true`), setpoints met grenzen, ISA-88-fasebediening
  (start, pauze, hervat, hold, stop, abort, reset; nummers en toegestane toestanden
  instelbaar), alarmen en trend. Het menu onder de rechtermuisknop op een symbool komt
  ook uit de faceplate. De editor toont een voorbeeld met live waarden.
- **Animaties en acties.** Elk element kan van kleur veranderen op condities of naar
  waarde, knipperen, deels gevuld worden, verschuiven of draaien naar een waarde, een
  tekst tonen bij aanwijzen en alleen klikbaar zijn als iets klopt. Een klik op elk
  element kan een beeld of faceplate openen, een waarde schrijven of een bit omzetten.
- **Ontwikkelen.** Groeperen (Ctrl+G), een elementenlijst per laag, zoeken en vervangen
  van objectnamen en tags (Ctrl+H, handig om een stuk beeld voor een andere tank te
  hergebruiken), kopiëren en plakken tussen beelden, verdelen en gelijke maten. De
  editor heeft een menubalk en werkbalken zoals een klassieke SCADA-grafische editor
  (uitlijnen, volgorde, draaien, spiegelen, opmaak op de selectie), een
  eigenschappenraster, een taalkeuze voor vertalingen en een statusbalk. Symbolen
  kunnen parameters hebben (`{Status}`), met een eigen waarde per element. Leidingen
  krijgen een medium (product, CIP, water, stoom, regelsignaal) met vaste kleur.
- **Menu in de header.** Eén element met knoppen in drie niveaus, alarmtekens, een geel kader bij
  een unit in held en een zoekveld ([menu.md](menu.md), Engels).
- **Navigatie en popups.** Tabbladen per gebied met alarmstip, terug/vooruit/startscherm,
  en elk beeld als popupvenster te openen vanaf een knop of symbool.
- **Testwaarden.** Met *Testen* in de editor zie je het beeld werken met live waarden of
  eigen testwaarden (een klep op storing, een tank op 80 %), zonder PLC en zonder te schrijven.
- **Hulplijnen en concept.** Bij slepen lijnt de editor uit op andere elementen (Ctrl = vrij);
  niet-opgeslagen werk blijft als concept in de browser en is na een crash te herstellen.
- **Scripts in beelden.** Een knop kan een kort script uitvoeren (schrijven, als/dan, popup,
  bericht), en een beeld een script bij openen en sluiten; schrijven gaat via rechten en audit trail.
- **Tijdkiezer, alarmhistorie en webpagina's.** Een tijdkiezer op een beeld stelt de periode in
  voor een alarmhistorie, trends en webpagina's op dat beeld; een webpagina-element toont een
  pagina van Skipper of van een andere server.
- **Tagnamen tonen.** De knop *Tags* (Alt+T) in het operatorscherm toont de object- en tagnamen
  op het beeld; klik op een naam om hem te kopiëren.
- **Formules.** Een waarde, balk, animatie of voorwaarde kan een formule gebruiken, zoals
  `Niveau / Max * 100`, `Draait en niet Storing` of `bit(Status, 3)`.
- **Tanks, lijnen en xfers.** Objectkaarten tonen een tank of lijn als blok met
  status, product, temperatuur, gewicht en niveaubalk. De knop *Tank/lijn-matrix…* tekent
  tanks als kolommen en lijnen als rijen met een xfer-blokje (▽ naar de tank, △ uit de
  tank) op elk kruispunt; een actieve xfer is groen met zijn volgnummer. De faceplate
  *Lijn* heeft tabbladen met bron- en bestemmingslijsten (aanvinken = xfer aanvragen) en
  een fasenlijst (Productie, CIP) met de voorwaarden (interlocks) per fase.
- Bediening gaat altijd via `/api/write`: rol `operator`, niet op de stand-by node, en
  elke actie in de audit trail met waar hij vandaan kwam (beeld en faceplate).
  Interlocks blijven in de PLC.

Uitproberen zonder PLC: `deploy/examples/hmi-demo.json` importeren en deployen, en
`cargo run -p skipper-runtime --example hmi_demo_plc` start een gesimuleerde S7 met drie
tanks, pompen, kleppen, een fase per tank en drie lijnen met xfers (L201 vult de
tanks, L202 en L203 halen eruit; bij L203 is "klepfout" actief om een geblokkeerde start
te laten zien). Zie [procesbeelden.md](procesbeelden.md)
voor het documentformaat.

Wijzigingen eerst testen en pas na goedkeuring in één keer aan operators geven, met een bericht
erbij: zie [packages.md](packages.md) (Engels).

### Redundantie (actief/stand-by)

Zet op twee servers dezelfde runtime-configuratie met een `[redundancy]`-blok:

```toml
[redundancy]
group = "hal1"        # zelfde groep = één paar
node_id = "scada-a"   # uniek per server (standaard de hostnaam)
ttl_ms = 3000         # overnametijd als de actieve node uitvalt
```

De nodes strijden om een lease in de configuratiedatabase; de tijd komt van de
databaseklok, dus de servers hoeven niet exact gelijk te lopen. Alleen de actieve node
verbindt met de PLC's en schrijft naar de historian. Verliest de actieve node de database,
dan stopt hij zelf met pollen voordat de lease verloopt (fencing), zodat er nooit twee
nodes tegelijk schrijven. Dat geldt ook als de database niet meer antwoordt zonder dat
de verbinding verbroken wordt (netwerk weg): elke aanroep heeft een korte maximale
wachttijd. Komt de database terug (bijvoorbeeld na een herstart van PostgreSQL), dan
verbindt de runtime zelf opnieuw en strijden de nodes weer om de lease; nieuwe
deployments worden dan weer opgemerkt. Bij netjes stoppen geeft hij de lease direct vrij. In het
bedienscherm staat achter de nodenaam of de node actief of stand-by is; schrijven kan
alleen via de actieve node.

De alarmlijst gaat mee bij het omschakelen: naast het alarmjournaal houdt de runtime de
tabel `alarm_current` bij (één rij per alarm in de lijst). De node die actief wordt leest
die in voordat hij met de PLC's verbindt. Een alarm dat nog actief is wordt dus niet
opnieuw gemeld, en een bevestiging blijft staan. Hetzelfde gebeurt na een herstart van een
enkele node. Een node die stand-by wordt, vergeet zijn alarmlijst.

Let op: de configuratiedatabase is nu het enige punt waar beide nodes van afhangen.
Voor productie hoort daar PostgreSQL met replicatie bij (zie de open vragen in de PR).
Zelf testen met virtuele machines: [test-redundantie.md](test-redundantie.md).
PLC's verdelen over meerdere paren: [plc-verdeling.md](plc-verdeling.md).
Alle paren samen op één scherm: [schermserver.md](schermserver.md).
Een eigen VM per functie, met inrichten en bijwerken vanaf één beheer-VM:
[beheer-vm.md](beheer-vm.md). Zonder internet: [updateserver.md](updateserver.md).

## Objecten maken en deployen (fase 2, eerste versie)

Zolang de engineering-GUI er nog niet is, gaat het via `skipper` (en scripts):

```bash
export SKIPPER_CONFIG_DB="host=127.0.0.1 user=skipper password=... dbname=skipper_config"
export SKIPPER_AUDIT_DB="host=127.0.0.1 user=skipper password=... dbname=skipper_audit"

skipper import deploy/examples/library.json          # PLC, templates (Tank, Motor, Pomp) en instanties
skipper series --name 'P{n}' --template Pomp --from 102 --to 120 \
       --device PLC_ONTVANGST --parent Tank1 --param db=10 --param base=10+10
skipper import pompen.csv                            # of uit Excel: name;template;parent;device;db;base
skipper validate
skipper deploy --node node1 --dry-run              # wat verandert er, met versies
skipper deploy --node node1 --comment "pompen ontvangst"
skipper history instance P101                        # alle versies, wie, wanneer, wat
skipper running --node node1                       # welke versie draait er echt
```

- Een template beschrijft attributen met een adrespatroon, bv. `DB{db}.DBD{base+2}`;
  een instantie geeft de parameters (`db=10`, `base=20`). Templates kunnen van elkaar erven.
- Elke opslag maakt per gewijzigd object een nieuwe SemVer-versie (zie
  [docs/versioning.md](versioning.md)); een templatewijziging hoogt ook de versie op van
  alle instanties waarvan de tags daardoor veranderen.
- Elke opslag en deploy komt in de auditdatabase.
- `skipper-runtime` met `[config_db]` in de TOML draait wat naar zijn node is gedeployd,
  pikt nieuwe deployments vanzelf op en meldt welke versies hij draait.

### Engineeringscherm in de browser

Met `[config_db]` en een gebruiker met rol `engineer` staat op `https://<node>:8443/eng`
het engineeringscherm; de [ontwikkelomgeving](ontwikkelomgeving.md) open je met de knop
**linksboven > Ontwikkelen** ([werkruimtes](workspaces.md), Engels). Alles wat de CLI kan
voor objecten kan hier ook, zonder bestanden:

- **Objecten**: ISA-95-boom, zoeken, nieuw object of kopie, template, onderdeel van
  (alleen hogere niveaus), PLC, parameters en per attribuut afwijkingen (adres,
  loggen, deadband, scangroep, eenheid, omschrijving). Na opslaan zie je de berekende
  PLC-adressen en de versiehistorie.
- **Templates**: niveau, overerving, parameters, attributen (type, adrespatroon,
  toegang, loggen, deadband, scangroep, rol), alarmen per attribuut, Python-scripts en
  de batchkoppeling (ISA-88).
- **IO-lijst** (link bovenaan, `/io`): alle PLC-adressen op één plek onder een tagnaam.
  In een adresveld kies je met `@TAGNAAM` een tag; het adres staat eronder. Importeren,
  in bulk koppelen en ongebruikte IO vinden: zie [io-list.md](io-list.md).
- **PLC's**: IP-adres, rack/slot, PDU, aan/uit en scangroepen met hun interval.
- **Deploy**: het plan (wat erbij komt, wijzigt of verdwijnt), deployen met opmerking
  en de laatste deploys.

Wijzigingen worden eerst lokaal verzameld. Onderin staat dan direct welke versies ze
krijgen (bv. `Pomp 1.0.0 → 1.1.0`, en elk object dat daardoor verandert) of waarom het
model ongeldig is; pas **Opslaan** legt ze vast. Zo kan een nieuwe template met zijn
objecten in één keer worden opgeslagen. **Import** neemt JSON in het formaat van
`skipper import` over, voor veel objecten tegelijk. Opslaan en deployen komen in de
audit trail, met gebruiker en opmerking, net als bij de CLI.

API (rol `engineer`): `GET /api/eng/model`, `POST /api/eng/preview`,
`POST /api/eng/save`, `GET /api/eng/tags?instance=`, `GET /api/eng/plan`,
`POST /api/eng/deploy`, `GET /api/eng/history?kind=&name=`, `GET /api/eng/deployments`.

### Rol per attribuut en batchkoppeling

Een attribuut kan een `role` hebben: `analog`, `flow`, `counter`, `digital`, `state` of
`identity`. Rapportages en het datawarehouse gebruiken dat om te weten hoe ze een tag
moeten samenvatten (gemiddelde, totaal, schakelmomenten, ...).

Een unit-template kan aangeven welke attributen de batchcontext bevatten (ISA-88):

```json
"batch": { "batch_id": "BatchId", "work_id": "WorkId", "step": "Stap",
           "product": "Product", "recipe": "Recept", "held": "Hold" }
```

`batch_id` en `step` zijn verplicht. Een afgeleide template erft de koppeling. Skipper
controleert bij opslaan dat de attributen bestaan (en dat `held` een BOOL is).

De actieve runtime volgt deze tags en schrijft de batch-events (batch en stap
start/einde, hold, restart) in de tabel `batch_event` van de historian-database, met
bron `plc-tag`. Samples met slechte kwaliteit worden genegeerd, dus een verbroken
PLC-verbinding beëindigt geen batch. Een batch-id `0` of leeg betekent: geen batch in de
unit. Na een herstart of failover leest de runtime de open batches uit de tabel terug,
zodat een lopende batch niet opnieuw start. Is de database even weg, dan blijven de
events in het geheugen (tot 20.000) en worden ze later alsnog weggeschreven.

### Deadband-logging

Per attribuut stel je in de template een deadband in (in de eenheid van de tag); per
instantie kun je die overschrijven (`0` = elke wijziging opslaan):

```json
{ "name": "Temp", "data_type": "REAL", "unit": "°C", "historize": true, "log_deadband": 0.2 }
"overrides": { "Temp": { "log_deadband": 0.5 } }
```

Een wijziging kleiner dan de deadband (ten opzichte van de laatst opgeslagen waarde) gaat
niet naar de historian. Een kwaliteitswijziging gaat altijd mee, en een kleine wijziging
wordt alsnog opgeslagen als de laatst opgeslagen waarde ouder is dan
`[historian] max_interval_s` (standaard 900 s). De bedienschermen en alarmen zien wel
elke wijziging; de deadband geldt alleen voor de opslag. Elke 5 minuten logt de runtime
per PLC hoeveel samples zijn opgeslagen en hoeveel de deadband heeft tegengehouden.

### Capaciteit van de historian

`cargo run --release -p skipper-historian --example load -- "<conn>" --fast 25000 --slow 10000 --slow-every 15`
belast een (lege) database zoals de fabriek dat zou doen. Op een kleine testmachine
(4 cores, gewone PostgreSQL, geen tuning) haalde de historian 26.500 samples/s zonder
achterstand en 104.000 samples/s als stresstest. Zonder compressie kost een sample
ongeveer 100 bytes; met TimescaleDB-compressie en deadband is dat een fractie daarvan.

### MQTT (camerasysteem, dashboards)

De actieve runtime-node publiceert waarden en alarmen naar een MQTT-broker, in te stellen op de
pagina **MQTT** (`/mqtt`). `skipper-fleet` kan die broker ook neerzetten, zie
[docs/mqtt-broker.md](mqtt-broker.md). De waarden staan in topics volgens de objecthiërarchie, bijvoorbeeld
`zuivelfabriek/Ontvangst/Tank1/Temp` → `{"v":72.1,"q":"good","t":"…","u":"°C"}`.
Welke attributen meegaan stel je per attribuut in de template in (kolommen **MQTT** en
**MQTT-db** in het engineeringscherm), per instantie te overschrijven. Alleen bij
wijziging (met een eigen deadband), retained, TLS en een login per afnemer. Gemeten: 25.000
tags die elke seconde veranderen, allemaal gepubliceerd, kosten de runtime 9 % van één
core en Mosquitto 21 %; met 10 % van de tags of met een deadband ongeveer 2 %. Alles over
topics, payloads, brokerinstellingen en metingen staat in [docs/mqtt.md](mqtt.md).

Andersom kan ook: waarden van slimme sensoren en camera's ontvangen via MQTT en als gewone tag
gebruiken. Zie [docs/mqtt-receive.md](mqtt-receive.md).

### Objectweergave

Draait de runtime met `[config_db]`, dan heeft het bedienscherm een tab **Objecten**: links
de ISA-95-boom van alle gedeployde objecten (gebied, proceslijn, unit, ...), rechts een
faceplate van het gekozen object met zijn waarden als tegels, schrijfknoppen, actieve
alarmen, de status van zijn scripts, template- en objectversie en de onderdelen eronder.
Objecten met een actief alarm staan rood in de boom. `GET /api/objects` levert de lijst.

## STEP 7 Classic-projecten

Uit de SIMATIC Manager heb je twee exports nodig:

1. **Symbooltabel**: Symbol Editor > Table > Export, als `.SDF` (of `.ASC`/`.SEQ`).
2. **Bronnen van de DB's, UDT's en FB's**: in de blokkenmap alles selecteren >
   *Generate Source* (`.AWL`). FB's zijn nodig voor instance-DB's, UDT's voor DB's die ze
   gebruiken.

```sh
skipper step7 --symbols symbolen.sdf --csv hal1.csv bronnen/*.awl
skipper step7 --symbols symbolen.sdf --db DB_Motoren --db "DB 20" bronnen/*.awl  # alleen deze DB's
skipper step7 --symbols symbolen.sdf --operands --csv io.csv                     # ook I/Q/M uit de symbooltabel
```

Skipper rekent voor elk DB-element het absolute adres uit
(`DB_Motoren.M[3].Speed` → `DB10.DBD50:REAL`) met de S7-300/400-regels: BOOL's worden
bit voor bit gepakt, BYTE/CHAR nemen de volgende byte, al het andere begint op een even
byte, STRUCT/ARRAY/UDT beginnen op een even byte en zijn een even aantal bytes groot,
`STRING[n]` is n+2 bytes. Instance-DB's volgen de FB-interface (IN, OUT, IN_OUT, STAT,
multi-instances); IN_OUT-parameters van een samengesteld type zijn een pointer van 6
bytes en worden overgeslagen.

De uitvoer is het CSV-formaat van de runtime (`name;address;group;comment`), dus je kunt
het direct in `tags_csv` van een `[[plc]]` zetten om te loggen. Commentaar uit de bron gaat
mee. Bestanden in Windows-1252 (zoals STEP 7 ze schrijft) worden gewoon gelezen.

Let op: de adresberekening is getest met eigen voorbeelden, nog niet met jullie projecten.
Vergelijk de eerste keer een paar adressen met de DB-weergave in STEP 7.

## Scripts (Python)

Scripts horen bij een template, net als in System Platform: elke instantie draait ze.
Een script start op een interval, als een attribuut van de eigen instantie of een tag van een
ander object verandert, op een tijdstip, of alleen bij de start (zie *First scan* hieronder).
Eigen tags zonder PLC, de kwaliteit van een waarde, historie en gedeelde functies staan in
[scripts.md](scripts.md).

```json
{ "name": "Pomp", "level": "control_module", "...": "...",
  "scripts": [
    { "name": "DroogloopBeveiliging",
      "trigger": { "on": "change", "attribute": "Debiet" },
      "code": "if me.Draait and me.Debiet < 0.5:\n    state['n'] = state.get('n', 0) + 1\n    if state['n'] >= 5:\n        me.Start = False\n        log('droogloop, pomp gestopt')\nelse:\n    state['n'] = 0" },
    { "name": "Teller", "trigger": { "on": "interval", "ms": 1000 }, "timeout_ms": 500,
      "code": "write('Lijn_1101.Teller', tag('Lijn_1101.Teller', 0) + 1)" }
  ] }
```

- `me.Attr` leest, `me.Attr = waarde` schrijft een attribuut van de eigen instantie;
  `tag("X.Y")` en `write("X.Y", waarde)` werken op elke tag. `state` is een dict dat
  tussen runs bewaard blijft, `log(...)` schrijft naar het runtime-log. `warn(...)` en
  `error(...)` geven een melding op de pagina *Systeem* met de naam van het script. `math`
  en `time` zijn al geïmporteerd.
- `first_scan` is waar bij de eerste keer dat het script draait, zie hieronder.
- De scripts draaien in een apart Python-proces (de *script host*) dat de runtime beheert.
  Een script dat crasht of vastloopt kan de runtime dus niet meenemen. Overschrijdt een
  run zijn `timeout_ms` (standaard 1000), dan wordt het proces herstart en dat script
  uitgezet tot de volgende deploy. De andere scripts lopen door.
- `run("ERP.melding", batch=me.BatchId)` voert een procedure in een database uit, zie
  [stored-procedures.md](stored-procedures.md).
- Schrijven gaat via dezelfde weg als het bedienscherm. Mislukte writes, scriptfouten
  en herstarts komen in de audit trail (categorie `script`). Op de pagina *Systeem* staat
  elke scriptfout met de tekst van de foute regel, wat de run startte en de templateversie;
  bij een time-out ook de regel waarop het script bleef hangen
  ([systeembewaking.md](systeembewaking.md)). Een fout die terugkomt wordt per uur geteld.
- Alleen de actieve node draait scripts; bij overname start de stand-by ze, met de `state`
  die ze hadden. Ze kunnen ook op een eigen server: zie [scriptserver.md](scriptserver.md).
- `GET /api/scripts` toont per script de trigger, het aantal runs en fouten, de laatste
  looptijd en de laatste fout.
- Een nieuw, gewijzigd of verwijderd script verhoogt de versie van de template (minor,
  patch of minor) en verschijnt in het deployplan.

### First scan

Net als in een PLC weet een script of het voor het eerst draait. Dat kan op twee manieren:

- In elk script is `first_scan` waar bij de eerste run:

  ```python
  if first_scan:
      state['teller'] = 0
      state['vorige'] = me.Niveau
  ```

- Kies als start **alleen bij de start (first scan)**, in JSON `"trigger": { "on": "start" }`. Het
  script draait dan één keer en daarna niet meer.

| Wat er gebeurt | First scan |
|---|---|
| De server of de runtime start opnieuw, en geen andere server nam de scripts over | ja |
| Deploy van een nieuw object, of van een andere versie van het object of zijn template | ja, alleen voor die objecten |
| Deploy van andere objecten | nee |
| De reserve neemt het over (omschakeling) | nee, het script gaat verder waar het was |
| De scripts gaan naar een [scriptserver](scriptserver.md) of terug | nee |
| De scripts stonden op alle servers langer dan een minuut stil | ja |
| Je maakt het geheugen van het script leeg | ja |

- Een first scan maakt `state` niet leeg. Wil je opnieuw beginnen, doe dat dan zelf, zoals in het
  voorbeeld.
- Net na de start zijn de PLC's nog niet verbonden. Een script dat `first_scan` gebruikt, wacht
  daarom tot de tags die erin staan een waarde hebben, hoogstens 30 seconden.
- Geeft het script een fout, dan is de first scan nog niet klaar: `first_scan` blijft waar tot een
  run goed gaat. Een script dat alleen bij de start draait, probeert het opnieuw na 1 seconde, en
  daarna steeds later, tot eens per minuut.

## Objecten uit P&ID's (DEXPI 2.0)

De DEXPI-export van de P&ID's (uit het AutoCAD-naar-DEXPI-project) levert de lijst
apparatuur, instrumenten en kleppen. Skipper maakt daar een voorstel voor objecten van:

```sh
skipper import deploy/examples/dexpi-templates.json   # Proceslijn, Meting, Schakelaar, Klep
skipper dexpi zuivelfabriek.xml --map deploy/examples/dexpi-mapping.toml --csv voorstel.csv
# voorstel.csv in Excel: device en parameters (db, base, ...) invullen
skipper import voorstel.csv
```

- De mapping zegt welke template een DEXPI-klasse (`Tank`, `CentrifugalPump`,
  `OperatedValve`) of ISA-lettercode (`TT`, `LSHH`) wordt. Wat niet in de mapping staat
  wordt overgeslagen en geteld in het rapport.
- Tags zijn in de hele fabriek gelijk (EPLAN, P&ID, PLC, SCADA): 2 tot 4 letters en
  6 cijfers, zonder streepje. `YV-110311` op de P&ID wordt dus object `YV110311`
  (`strip_dashes = true`, de standaard), dezelfde naam als het PLC-symbool.
- Gebied en sectie (ISA-95) volgen uit het tagnummer met een regex: `PU110310`
  wordt gebied `Gebied_11`, sectie `Lijn_1103` (de eerste 4 cijfers).
- Een instrument dat op een nozzle van een tank meet, komt onder die tank te hangen
  (als de templateniveaus dat toelaten), anders onder de proceslijn.
- Namen die geen tag zijn (`vlinderklep`, `PT (untagged)`) worden niet overgenomen.
- Bestaande instanties worden nooit overschreven; je kunt de import dus herhalen
  als er P&ID's bijkomen. Het DEXPI-id staat als parameter `dexpi_id` op elke instantie.
- Een P&ID kent geen PLC-adressen. Die vul je zelf in; zolang ze ontbreken weigert de
  configuratiedatabase de objecten.

Op het voorbeeldbestand (44 P&ID's, 25 MB): inlezen in 0,2 s, 3.005 voorgestelde objecten.

## Testmachine inrichten

Voor het eerst en zonder PLC? Volg [installatie-ubuntu.md](installatie-ubuntu.md), stap voor
stap. Op een kale Ubuntu 24.04 of 26.04 (minimaal 4 cores, 8 GB RAM, 50 GB SSD):

```bash
sudo apt install -y git
git clone https://github.com/aukeboskma/Skipper.git && cd Skipper
sudo deploy/install-test-ubuntu.sh --demo \
     --plc-nic enp2s0 --plc-ip 192.168.0.100/24 \
     --with-claude
```

Het script installeert PostgreSQL (met TimescaleDB als dat er voor deze Ubuntu is) en maakt de databases
(`skipper_history`, `skipper_audit`, `skipper_config`, `skipper_dwh`, `skipper_test`) met een
eigen wachtwoord in `/etc/skipper/skipper.env`. Daarna installeert het Rust, bouwt Skipper
en zet de binaries in `/usr/local/bin` en de systemd-units klaar. Met `--plc-nic`/`--plc-ip`
krijgt een tweede netwerkkaart een vast adres zonder gateway voor het PLC-testnetwerk.
`--with-claude` installeert Claude Code, zodat je met `claude remote-control` in de
repository Claude live laat meetesten. `--demo` vult de historian en het datawarehouse
met 72 uur gesimuleerde zuivelfabriek. Opnieuw draaien kan altijd; het wachtwoord blijft.

## Datawarehouse

Het datawarehouse is een aparte PostgreSQL-database (bij voorkeur met TimescaleDB) met
een sterschema. Het bevat geen ruwe samples, alleen aggregaten en context, zodat het
klein blijft en zware rapportquery's de historian nooit vertragen. `skipper-dwh` vult
het vanuit de historian.

```bash
sudo -u postgres createdb -O skipper skipper_dwh
export SKIPPER_HISTORY_DB="host=127.0.0.1 user=skipper password=... dbname=skipper_history"
export SKIPPER_DWH_DB="host=127.0.0.1 user=skipper password=... dbname=skipper_dwh"
skipper-dwh run              # blijft laden; een tweede exemplaar wacht als stand-by
skipper-dwh once             # één keer bijwerken
skipper-dwh status           # tot waar is geladen, aantallen rijen
```

**Feiten en dimensies.** Elke tag heeft een soort (`dim_tag.kind`):

| Soort | Rol | Wat het datawarehouse ermee doet |
|-------|-----|----------------------------------|
| `analog` | feit | tijdgewogen gemiddelde, min, max, eerste, laatste |
| `flow` | feit | idem, plus volume (`tw_sum / 3600`, bij een debiet per uur) |
| `counter` | feit | toename per periode, ook over een reset heen |
| `digital` | feit | tijd aan en aantal schakelingen |
| `state` | dimensie | nooit gemiddeld (stapnummer, toestand) |
| `identity` | dimensie | nooit gemiddeld (workid, batchid, product) |

Nieuwe tags krijgen `analog`; tekst-tags worden vanzelf overgeslagen. Tot de
engineering-GUI er is, zet je de soort met `skipper-dwh kind '<LIKE-patroon>' <soort>
[--minute]` of met een lijst `naam<TAB>soort` via `skipper-dwh kinds <bestand>`. Met
`--minute` bewaart het datawarehouse voor die tags ook minuutwaarden.

**Tijdgewogen.** Met deadband-logging is een gewoon gemiddelde over samples fout. Elke
waarde telt mee voor de tijd dat ze gold, vanaf haar eigen tijdstempel tot het volgende
sample, maar hoogstens `--max-hold-s` (standaard 3.600 s, moet langer zijn dan
`max_interval_s` van de runtime). Een langere stilte is ontbrekende data en telt niet als
goed (`good_pct`).

**Laat binnenkomende data.** Schrijft de historian samples die meer dan 5 minuten oud
zijn (bijvoorbeeld na een storing uit de buffer), dan noteert hij dat tijdvak in
`backfill_range`. `skipper-dwh` laadt die uren en de stappen erin opnieuw. Daarom laadt
`skipper-dwh` een uur pas 6 minuten na afloop (`--lag-s`, standaard 360): korter dan die
5 minuten mag niet, want een sample dat daartussen binnenkomt zou dan in geen van beide
terechtkomen. Een uur laden
vervangt het altijd in zijn geheel, dus twee keer laden geeft hetzelfde resultaat.

**Batches.** De tabel `batch_event` in de historian-database (crate `skipper-events`)
bevat per unit de ISA-88-events: batch en stap start/einde, hold, restart. Ze worden
afgeleid uit de contexttags die de PLC per unit bijhoudt: workid (werkorder, ISA-95),
batchid (ISA-88), product en stapnummer. Het datawarehouse maakt daar `dim_batch` en
`fact_step` van, en berekent per afgeronde stap de tijdgewogen waarden van de
feit-tags van die unit (`fact_step_tag`). Tags horen bij een unit via hun naam
(`FT01.TT.PV` hoort bij unit `FT01`), of via het model als dat gekoppeld is.

Soort en unit uit het model, de ISA-95-apparatuur, alarmcijfers en ploegen staan in
[datawarehouse.md](datawarehouse.md).

**Rapporten.** De views in schema `rpt` zijn het vaste contract voor Power BI, Excel en
de schermen (versie in `COMMENT ON SCHEMA rpt`): `rpt.tag_hour`, `rpt.tag_minute`,
`rpt.batch`, `rpt.batch_step`, `rpt.batch_step_tag`, `rpt.batch_tag` en `rpt.work_order`.

```sql
-- Gemiddelde fermentatietemperatuur per product
SELECT product, avg(avg) FROM rpt.batch_step_tag
 WHERE step_no = 30 AND attribute = 'TT.PV' GROUP BY product;
-- Volume per werkorder
SELECT work_id, sum(volume) FROM rpt.batch_tag WHERE attribute = 'FT.PV' GROUP BY work_id;
```

## Simulator

Zonder PLC's kun je testen met een gesimuleerde zuivelinstallatie: een pasteur (`PA01`)
en twee fermentatietanks (`FT01`, `FT02`) die yoghurt en kwark maken. Werkorders bevatten
twee tot vier batches; elke batch doorloopt zijn stappen (vullen, opwarmen, fermenteren,
koelen, legen), gevolgd door een CIP. Soms komt er een hold of een zelden gebruikte
wachtstap (45) voorbij. Waarden gaan met deadband en `max_interval_s` naar de historian,
net als bij de runtime, en batch-events komen uit dezelfde afleiding als voor echte PLC's.

```bash
skipper-sim --history "$SKIPPER_HISTORY_DB" --from 2026-11-02T00:00:00Z --hours 72 --extra-tags 2000
skipper-sim --history "$SKIPPER_HISTORY_DB" --realtime        # live, één tick per seconde
skipper-sim --history x --list-tags | skipper-dwh kinds -     # soorten in het datawarehouse zetten
```

Op een kleine testmachine: 72 uur met 2.035 tags (4,7 miljoen samples) simuleren duurt
14 s; het datawarehouse laden duurt daarna minder dan een minuut.

## Ontwikkelen

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
# met database-tests:
SKIPPER_TEST_PG="host=127.0.0.1 user=skipper password=skipper dbname=skipper_test" cargo test --workspace
```

Versiebeheer volgt Semantic Versioning, zie [docs/versioning.md](versioning.md)
en [CHANGELOG.md](../CHANGELOG.md).
