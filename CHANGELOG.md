# Changelog

Alle noemenswaardige wijzigingen in Skipper staan in dit bestand.
Het formaat volgt [Keep a Changelog](https://keepachangelog.com/nl/1.1.0/) en Skipper
gebruikt [Semantic Versioning](https://semver.org/lang/nl/).

## [Unreleased]

## [0.2.0] - 2026-12-26

Eerste versie met een nummer: Skipper leest en bedient PLC's, bewaart de gegevens en draait op
meer servers met een reserve. Vrijwel alles is getest met gesimuleerde apparaten, nog niet
met echte PLC's in een fabriek.

**In het kort**
- PLC's en apparaten: S7, OPC UA, Modbus TCP, MQTT, SNMP, DALI-verlichting, REST en SQL.
- Bedienen: procesbeelden met eigen editor, alarmen, trends, batches, recepten, handmatige
  invoer en een Windows-client voor meer monitoren.
- Ontwikkelen: templates en objecten met versies en uitchecken, Python-scripts, pakketten en
  import uit STEP 7, DEXPI en AVEVA System Platform.
- Gegevens: historian, audit trail, datawarehouse, Excel, SQL-toegang voor andere software.
- Beheer: installeren en bijwerken vanaf één beheer-VM, reserveservers voor PLC's, scripts en
  databases, systeembewaking, logs en rollen per area.

**Let op bij het bijwerken**
- Werk alle servers bij vóór de volgende deploy: alarmprioriteiten lopen nu van 1 tot en met 999.
- Onderdrukken van alarmen staat standaard uit; alarmen die nog onderdrukt zijn, komen terug.
- Een operator mag standaard geen parameters meer schrijven; geef dat zo nodig op `/rights`.
- Koppel een Proxmox-server die al aan de beheerpagina hing één keer opnieuw.
- Een installatie van vóór de naam Skipper zet je eerst om, zie `docs/ferrum-naar-skipper.md`.

### Gewijzigd
- Alarmprioriteit loopt van 1 tot en met 999 in plaats van 1 tot en met 4. Bestaande alarmen,
  historie en oude importbestanden worden eenmalig omgezet (1, 2, 3, 4 wordt 100, 300, 600,
  900). De import uit AVEVA neemt de prioriteit ongewijzigd over. Werk bij meer servers
  alle servers bij vóór de volgende deploy.
- De alarmregel toont het laatst binnengekomen alarm dat nog niet geaccepteerd is, in plaats
  van het meest urgente. De hele regel heeft de kleur van de prioriteit.
- De boom op de alarmpagina toont de area's uit het objectmodel, met het gekozen gebied als titel.
- In het Nederlands heet het *accepteren* in plaats van *bevestigen* van alarmen.
- Schermen krijgen alleen de gewijzigde alarmen in plaats van steeds de hele lijst.
- `/api/ws` stuurt de alarmlijst hoogstens eens per seconde.
- MQTT: een onderdrukt alarm krijgt `shelved_until`; het overzicht telt het onder `shelved`.
- Bouwen vraagt nu Rust 1.92 of nieuwer (was 1.85).
- De audit trail legt bij elke bediening ook de functie, de naam van het commando, de
  bevestiging en de toestand vooraf vast, en ook pogingen die zijn geweigerd.
- Een Proxmox-server die al aan de beheerpagina gekoppeld was, moet je na deze versie één keer opnieuw koppelen.
  De pagina zegt het erbij; tot dan werkt alles nog zonder updateserver.
- Elke pull request zet zijn changelogregels in een eigen bestand in `changelog.d/`, zodat
  pull requests elkaar niet meer blokkeren in `CHANGELOG.md`. `scripts/changelog.py`
  voegt ze bij een release samen; CI controleert de afspraak.
- Een parameter schrijven is een eigen recht, `parameter.write`. Een operator heeft dat standaard niet
  meer; geef het hem op `/rights` als dat wel moet. Een parameter met een eigen functie houdt die.
- Een wijzigingsset zonder regel vraagt de rol teamleider in plaats van engineer.
- De knop die alles in één keer deployt, heet nu *Alles deployen*.
- Duidelijkere, gekleurde icoontjes in de procesbeelden-editor voor gereedschap,
  werkbalken en menu's: blauw is het element of de selectie, rood de hulplijn of een
  verwijderactie, groen draaien en inzoomen, amber het klembord. Ongedaan maken en opnieuw
  zijn nu ook icoontjes, en de menu's tonen het icoon van de werkbalk ernaast.
- Machines hebben een Engelse naam en rol: `manage-1` (was `beheer-1`), `hmi-1` (was `scherm-1`, rol
  `scherm`) en `witness-1` (was `stem-1`, rol `stem`). Bestaande VM's houden hun naam en blijven werken; er
  is niets voor nodig. De oude rollen mag je ook nog typen.
- `deploy/setup-beheer.sh` heet `deploy/setup-manage.sh`. De oude naam werkt nog.
- Is er een schermserver, dan kun je op de PLC-servers niet meer bedienen of ontwikkelen. Zonder
  skipper-fleet stel je dat in met `[api] screens`.
- Alle schermen gebruiken één gedeelde stijl (`/style.css`) voor kleuren, knoppen, focusrand en
  schaduwen, in plaats van een eigen kopie per scherm. De regels staan in `docs/ui-style.md`.
- Kleine tekst is overal minstens 12 px en grijze tekst is iets donkerder. Knoppen naast elkaar
  zijn even hoog, en kolommen beginnen recht onder de kop van het blok.
- In de nachtmodus zijn ook schuifbalken, aankruisvakjes en datumvelden donker.
- Het inlogscherm heeft een rustig bewegende achtergrond van stromende lijnen, in een
  lichte en een donkere versie. Hij staat stil als in het systeem animaties uit staan.
- `deploy/install-test-ubuntu.sh` werkt ook op Ubuntu 26.04: het gebruikt de PostgreSQL- en
  Rust-versie van Ubuntu zelf, gaat verder zonder TimescaleDB als daar geen pakket voor is, en
  voegt swap toe op een machine met weinig geheugen.
- `skipper-agent` mag het journaal van de VM lezen (groep `systemd-journal`). PostgreSQL schrijft
  zijn log nu ook naar het journaal.
- Een adres dat niet bij de soort van zijn apparaat past, wordt geweigerd bij het opslaan.
- Een simulatieomgeving simuleert elke soort apparaat, niet alleen S7.
- Met meer paren PLC-servers publiceert elk paar een eigen `_alarms/summary/<paar>` en
  `_skipper/active/<paar>`. Eerst schreven ze over elkaar heen.
- Neutrale namen in code, scherm en documentatie. `skipper step7` maakt tanks, lijnen en
  xfers nu met `--units` (de oude optienaam vervalt), het voorbeeld heet `units_demo_plc`
  en de symboolstijl heet *Blokstijl*. Bestaande importbestanden, templates en beelden
  blijven werken.
- Omgevingen: het commando voor de database verschijnt pas bij *Nieuwe omgeving*, en voor elke
  databaseserver apart met zijn naam. Eerder werd alleen de configuratiedatabase gecontroleerd.
- Op een schermserver kun je alleen een simulatie maken, geen omgeving met echte PLC's.
- skipper-fleet: de schermserver is standaard Nederlands.
- De links *Engineering* openen de ontwikkelomgeving. Het oude scherm blijft op `/eng`.
- Open procesbeelden van operators verversen vanzelf na het publiceren of terugzetten van een pakket.
- Een control module mag onder een andere control module hangen, zoals ISA-88
  toestaat.
- Excel-export van een trend met een stap van 24 uur: een dag loopt nu van middernacht tot
  middernacht op de klok van de gebruiker, in plaats van in UTC.
- `skipper step7 --parameters`: recepten in `<unit>_Recipes` zijn schrijfbaar in een simulatie. Alle
  andere parameters blijven alleen-lezen.
- Met een schermindeling krijgt een nieuw procesbeeld de maat van het midden. Een beeld mag
  nu kleiner zijn dan 100 pixels (vanaf 10), voor menu's.
- Een script met de trigger *wijziging* start alleen nog bij een andere, goede waarde. Een tag die
  slecht wordt en met dezelfde waarde terugkomt, start het niet meer. Een wijziging tijdens een
  omschakeling start het daarna alsnog.
- Een deploy maakt `state` niet meer leeg.
- Procesbeelden staan standaard vast, ook bestaande beelden: het scrollwiel en slepen doen niets
  en de zoomknoppen zijn weg, tenzij *Scrollen en zoomen* aan staat.
- Onderdrukken van alarmen staat standaard uit, ook na het bijwerken van een bestaande
  installatie. Alarmen die dan nog onderdrukt zijn, komen terug in de alarmlijst.
- Het product heet voortaan Skipper in plaats van Ferrum: schermen, documentatie, commando's
  (`skipper`, `skipper-runtime`, …), services, mappen, databases, variabelen (`SKIPPER_…`) en de
  Windows-client. `deploy/ferrum-naar-skipper.sh` zet een bestaande installatie om met behoud van
  alle gegevens, zie [docs/ferrum-naar-skipper.md](docs/ferrum-naar-skipper.md). In regels van
  vóór deze versie is de naam ook aangepast.
- MQTT: het standaardprefix is `skipper` en de status van de servers staat onder
  `<prefix>/_skipper/…`. Een omgezette installatie houdt het prefix dat zij had.
- `skipper-fleet update` werkt ook de instellingen van de PLC-, script- en schermservers bij. Een paar
  schakelt daarvoor niet extra om.
- De lichte schermen zijn iets grijzer en actieve apparaten zijn zachtgroen.
- Een storing heeft overal dezelfde kleur rood. Bij kleppen was dat geel of oranje, afhankelijk van de
  symboolstijl.
- Leidingen met een medium hebben rustiger kleuren: product was felrood en CIP felroze.
- Trendtool: tags die alleen in de historian staan krijgen hun soort ook uit het
  datatype (BOOL = digitaal); `Material…` geldt als identificatie.
- Trendtool: met de pijltjestoetsen ga je door de grafiek. ← en → gaan terug en vooruit in de
  tijd, ↑ zoomt uit en ↓ zoomt in, rond de cursor. Het scrollwiel zoomt niet meer, maar schuift
  de pagina.
- Een object, template of PLC opent alleen-lezen tot je het uitcheckt. `POST /api/eng/save`
  weigert een wijziging van een object dat je niet hebt uitgecheckt; met `"take": true` (voor
  imports) alleen als een ander het heeft.
- De balk met de werkruimtes en de alarmregel daaronder blijven staan als je een scherm naar
  beneden scrolt.
- De telling bevat alleen verbindingen die een plaats innemen, en niet meer de processen van PostgreSQL
  zelf. De drie plaatsen die PostgreSQL voor de beheerder vrijhoudt, tellen niet mee als beschikbaar.
- De beheerpagina laat een mislukte opdracht niet meer als actueel staan als het daarna, ook in de
  terminal, wel is gelukt. Met **Verslag sluiten** haal je een verslag van de pagina.
- Een eigen faceplate voor een template gaat voor de standaard faceplate.
- In- en uitloggen geldt meteen voor alle vensters en tabbladen van dezelfde browser.
- De schermen zijn verdeeld over vijf werkruimtes: Bediening, Analyse, Recepten, Ontwikkelen en
  Beheer. De kop heeft de kleur en de naam van de werkruimte en toont alleen de schermen daarvan;
  wisselen gaat met de knop linksboven. Zie `docs/workspaces.md`.
- `/` opent de werkruimte waar je het laatst was, de eerste keer de procesbeelden. De lijst met
  live tags staat nu onder Ontwikkelen (`/#live`), objecten onder Bediening (`/#objects`) en de
  audit trail onder Analyse (`/#audit`).
- Een procesbeeld krijgt alleen de livewaarden van de tags die het toont. Valt de verbinding
  weg, dan staan de waarden als slecht gemarkeerd in beeld.
- De historie wordt met maximaal vier verbindingen tegelijk weggeschreven, zodat de database meer
  cores gebruikt.
- Processchermen tekenen alleen wat echt verandert, verdeeld over beelden. Een vol scherm blijft
  daardoor bedienbaar. Verborgen lagen en vensters op de achtergrond kosten geen rekentijd.
- De audit-database mag bij het starten ontbreken: de runtime blijft opnieuw verbinden en
  zet events zolang in de spool. Een verbroken verbinding wordt automatisch hersteld.
- DEXPI-import: objectnamen zonder streepje (`YV-110311` wordt `YV110311`), gelijk aan
  de tags in PLC, EPLAN en SCADA; uit te zetten met `strip_dashes = false`. Het
  voorbeeldpatroon leest gebied en sectie uit 2-4 letters + 6 cijfers.
- README is nu een Engelstalig overzicht met features, screenshots en roadmap; de
  uitgebreide Nederlandse handleiding staat in `docs/handleiding.md`.

### Toegevoegd
- Alarmregel, alarmlijst en areaboom als elementen in de schermeditor (`alarm_line`,
  `alarm_list`, `alarm_areas`), te plaatsen op elk beeld en in de vaste vlakken van een
  schermindeling.
- Venster *Actieve alarmen* achter de knop *Alarmlijst*, met een knop naar de volledige lijst.
- Elk alarm krijgt een nummer dat binnenkomst, acceptatie, onderdrukken en herstel koppelt. De
  tabel `alarm_occurrence` heeft één rij per alarm met tijden, operator en duur; de historie
  toont die rijen. De lijst telt hoe vaak een alarm terugkwam voordat iemand het accepteerde.
- Klassen voor alarmprioriteiten: grenzen, kleuren en namen stel je in op de alarmpagina.
- Een area kan onder een andere area hangen.
- Schermindeling (`/hmi/layout`): *Vaste alarmregel bovenin* is uit te zetten, zodat u het element
  *Alarmregel* zelf een plaats geeft, bijvoorbeeld in de header. Standaard blijft de balk staan.
  Zie `docs/screen-layout.md`.
- Alarmregel bovenin elk bedienscherm: aantallen per prioriteit, het urgentste alarm,
  doorbladeren, bevestigen en een uitklapbare alarmlijst.
- Alarmpagina `/alarms` met de actuele alarmen, de onderdrukte alarmen en de historie, met
  filters en aantallen per gebied, unit of sectie. Zie `docs/alarms.md`.
- Alarmen tijdelijk onderdrukken met een reden en een eindtijd (hoogstens 7 dagen), in de
  historie en de audit trail. Blijft bestaan na een herstart of overname.
- Meer alarmen tegelijk bevestigen.
- `skipper step7 --units` geeft elke klep, motor, in- en uitgang en teller een storingsalarm.
- AVEVA-import: statusbits (`me.Status.03`) worden het bitadres in het statuswoord.
- AVEVA-import: attributen in de gebieden die de scripts via `IOAdr_Control` en
  `IOAdr_Parameter` schrijven, worden schrijfbaar; het rapport noemt ze.
- AVEVA-import: knop om meerdere DI-objecten van dezelfde PLC (`PLC1_Slow1`, `PLC1_Slow3`)
  aan één Skipper-PLC te koppelen.
- AVEVA-import: een DI-object dat zelf in de dump staat (ook een redundant DI-object met
  primaire en reservebron) wordt een PLC met de scantijden van zijn scangroepen, geen
  template. De import toont de primaire en reservebron.
- AVEVA-import: van een SQL-dataobject toont de import de tabel, de kolommen en een
  `INSERT`-opdracht voor een databaseverzoek. De verbindingsinstellingen worden geen
  attributen; de AVEVA-login (gebruiker en versleuteld wachtwoord) wordt nooit overgenomen.
- AVEVA-import: meerdere dumpbestanden tegelijk (unit en contained objecten apart
  geëxporteerd), in `/eng` en `skipper aveva a.csv b.csv`.
- AVEVA-import: voorstel om templates met precies dezelfde attributen samen te voegen
  (bijvoorbeeld één template per transfer), met één klik.
- AVEVA-import: stap-teksten uit tekstarrays (`StepNum_Steps`) naar de stap-tekstcatalogus.
- AVEVA-import: adrespatronen met een tweede en derde DB (`db2`/`base2`, `db3`/`base3`).
- `tools/galaxy-export`: Windows-programma dat een hele Galaxy via GRAccess uitleest (alleen
  lezen): Galaxy dump plus `templates.json` met alle templates en de code van hun scripts,
  ook van vergrendelde scripts. De AVEVA-import neemt `templates.json` mee.
- De runtime maakt batch-events uit de batchkoppeling van units: batch- en stapstart/-einde,
  hold en restart komen in `batch_event` (historian-database, bron `plc-tag`). Open
  batches worden na herstart of failover hervat (`skipper_events::store::open_batches`,
  `UnitTracker::resume`), slechte kwaliteit wordt genegeerd.
- Batchrapport (`/batches`): per batch de stappen met tijden, pauzes, alarmen, bedieningen,
  notities, trends en de andere batches van hetzelfde work-ID, ook als PDF (PDF/A) in de
  taal van de gebruiker. De trends zijn te kiezen en per template op te slaan.
- `skipper step7 --units` koppelt lijnen en productie-units (`TP_Lijn`, `TP_Unit`) aan hun
  WorkID, BatchID en stap, zodat de runtime hun batches vastlegt.
- **Bediening in de simulatie:** kleppen, motoren, fases en transfers uit `skipper step7 --units`
  hebben hun commando's uit het PLC-programma. De faceplates van klep en motor hebben een tab
  Bediening. De gesimuleerde PLC reageert met terugmelding: een klep loopt open, een fase start,
  een transfer komt in de wachtrij en een tank loopt vol. Zie `docs/operating.md`.
- **Rechten per functie** op `/rights`: per rol, met uitzonderingen per gebruiker, en per functie
  een minimale bevestiging (venster, eigen wachtwoord, of een tweede persoon erbij).
- Per attribuut in Engineering: het recht, de bevestiging, de toegestane waarden en het
  attribuut dat het resultaat toont.
- Webpagina op de beheer-VM: zien of er een nieuwe versie is en wat die verandert, alle VM's bijwerken,
  Ubuntu bijwerken, omschakelen en back-ups maken, zonder opdrachten te typen. Zie
  `docs/beheer-pagina.md`.
- `skipper-fleet` houdt bij wie wat wanneer deed, en `skipper-fleet list --json` geeft de lijst voor
  andere programma's.
- Beheerpagina: Proxmox-servers koppelen, ook een heel cluster in één keer, en per server de belasting,
  opslag, schijven en fouten zien. Zie `docs/beheer-pagina.md`.
- Beheerpagina: een nieuwe VM maken en meteen inrichten. `skipper-fleet create` kent daarvoor `--storage`,
  `--bridge`, `--cores`, `--memory`, `--disk`, `--plan` en `--yes`, en vraagt voor een gekoppelde server geen
  wachtwoord meer.
- Beheerpagina: een updateserver maken, alle VM's eraan koppelen en testen of alles erdoorheen komt. In de
  terminal: `skipper-fleet create <Proxmox-adres> update-1` en `skipper-fleet update-server check`. Zie
  `docs/updateserver.md`.
- Eén pakket (`.deb`) voor alle servers en `skipper-fleet` op een eigen beheer-VM: VM's vanaf een
  sjabloon inrichten met een rol per VM (configuratie, historian, PLC-server, datawarehouse),
  de staat van alles bekijken en alles bijwerken met de reserve eerst. Is een server met de
  nieuwe versie niet gezond, dan gaat hij terug en blijft de actieve server ongemoeid.
  Dagelijkse back-up van configuratie en audit trail. Stappen in `docs/beheer-vm.md`.
- Berekende waarden over het verleden: op *Engineering > Berekende waarden* (`/calc`) kies je
  vanaf wanneer Skipper een berekende tag alsnog berekent, met voortgang en een knop om te
  stoppen. Gemeten waarden worden nooit vervangen, en het datawarehouse volgt vanzelf. Zie
  `docs/calculations.md`.
- Berekende waarden: typ in de trendtool een formule over tags, zoals
  `avg(PA100100.Power, 1h) / avg(PA100100.Flow, 1h)`, en zie de lijn naast de gemeten waarden. Bewaar
  hem als tag en Skipper berekent en bewaart hem doorlopend, voor trends, beelden, alarmen,
  Excel en het datawarehouse. Een formule kan ook op een template, in het adresveld na `=`.
  Een eigen server of paar kan het rekenen doen; na een overname, stilstand of te late
  meetwaarden worden de uitkomsten bijgewerkt. Zie `docs/calculations.md`.
- De Windows-client blijft ingelogd als hij naar een andere schermserver overstapt.
- De Windows-client vraagt meteen bij het instellen om het certificaat van elke server, niet pas
  als de andere is uitgevallen. Is er later een niet goedgekeurd, dan staat dat bij die pc op
  Werkplekken.
- De Windows-client zoekt zelf de Skipper-servers op het netwerk en toont ze in zijn instellingen.
  Hij stelt één vraag (mDNS) en loopt geen adressen of poorten af, zodat oude PLC's er geen last
  van hebben. Voor een server in een ander VLAN vul je het adres nog zelf in. Uit te zetten met
  `[api] discovery = false`.
- De Windows-client werkt zichzelf bij vanaf de Skipper-server, ook zonder internet. Een engineer
  zet het nieuwe programma klaar op Werkplekken en ziet daar per pc of die bij is. De client werkt
  zich bij na het starten of als er niemand is ingelogd; anders kiest de operator het moment. Start
  de nieuwe versie niet, dan komt de vorige vanzelf terug.
- `skipper step7` maakt nu ook de control modules uit de PLC-bron: kleppen, motoren, analoge
  en digitale in- en uitgangen, PID-regelaars en tellers, alleen-lezen, met templates
  `TP_Klep`, `TP_Motor`, `TP_AI`, `TP_AO`, `TP_DI`, `TP_DO`, `TP_PID` en `TP_FQ`.
- Alleen-lezen faceplates per soort (`TP Klep`, `TP Motor`, `TP Meting`, `TP Signaal`,
  `TP Regelaar`, `TP Teller`); de kleppen houden het tabblad Config.
- De demo-PLC simuleert de control modules mee.
- DALI-verlichting via een router met TCP-poort 50000: groepen en lampen schakelen en dimmen,
  scènes oproepen, en niveau, vermogen en lampstoringen uitlezen. Skipper haalt de groepen en
  scènes met hun namen uit de router en maakt er objecten van, met een alarm bij een storing.
  Nieuw recht `light.operate`. Zie `docs/dali.md`.
- Dashboard (`/dashboard`) van alle VM's en engines: per VM CPU, geheugen, schijf en services;
  per engine (serverpaar of scriptpaar) welke server actief is, de PLC's, de scangroepen met
  gevraagd en werkelijk interval, cyclustijd en laatst goed gelezen, en de objecten per
  scangroep. Een engineer kan een gedwongen omschakeling naar de reserve geven (geaudit). Ook
  als elementen *Servers* en *Engines* in de schermeditor. Uitleg in `docs/dashboard.md`.
- Andere software, zoals een datawarehouse op Microsoft SQL Server, DBeaver of Power BI, kan metingen, alarmen, gebeurtenissen en batches uit Skipper ophalen. De views staan in het schema `export` van de historian; zie `docs/data-for-others.md`.
- `skipper-fleet reader`: leesaccounts per pc of server, die alleen vanaf hun eigen adres binnenkomen, niets kunnen wijzigen en begrensd zijn, met de tekst om een SQL Server te koppelen.
- De configuratiedatabase en de historian kunnen een kopie hebben op een tweede VM, die het bij
  uitval vanzelf overneemt (`skipper-fleet`, namen op `a` en `b`). Zie `docs/databases-dubbel.md`.
- `[redundancy] votes`: drie stemmen kiezen welke server van een paar actief is, in plaats van de
  configuratiedatabase. PLC's worden doorgelezen als die database uitvalt.
- Een databaseverbinding mag twee servers noemen (`host=a,b`). Skipper neemt de actieve.
- Systeemalarm als de verbindingen van een database opraken, vanaf 80 %.
- Datawarehouse fase 2 (`docs/datawarehouse.md`): soort en unit van elke tag uit het
  gedeployde model (`skipper-dwh --config --node`, een handmatige soort blijft staan,
  `kind <patroon> auto` geeft hem terug aan het model); stapstatistiek telt de tags van
  kleppen en motoren onder een unit mee.
- ISA-95-apparatuurdimensie `dim_equipment` met historie per versie (`rpt.equipment`).
- Alarmvoorvallen in `fact_alarm` uit `alarm_occurrence`, met unit, batch, gedeelde
  acceptatie, shelving en chattering; alarmcijfers per uur en unit volgens ISA-18.2
  (`rpt.alarm`, `rpt.alarm_kpi_hour`).
- Tijddimensie `dim_time` in de tijdzone van de fabriek en ploegen
  (`skipper-dwh shift set/list/remove`, `rpt.batch_shift`). Rapportviews versie 1.1.0.
- De demofabriek draait batches: de pasteur elk kwartier een, en elke tank van vullen tot leeg, met
  product, recept, werkorder en stappen. `skipper-fleet demo` voegt ze ook toe aan een demo die er
  al staat.
- `skipper-runtime --load-displays` laadt ook stapteksten (`step_texts`).
- Demofabriek met beelden: een menu, een overzicht, drie P&ID-beelden (ontvangst, pasteur en opslag)
  met trends, en kleppen, pompen en regelaars in de gesimuleerde PLC. `skipper-fleet apply` zet hem
  in een lege Skipper met een `plc-sim`; `skipper-fleet demo` voegt hem toe aan een bestaande
  installatie, zonder iets te overschrijven. Zie `docs/beheer-vm.md`.
- `skipper-runtime --load-displays <bestand>`: beelden, faceplates en schermindelingen uit een
  bestand laden zonder login, voor installatiescripts. Wat al bestaat, blijft staan.
- Rollen *onderhoud* (apparaten met de hand, storingen en servicestand) en *teamleider* (bedienen,
  recepten en parameters), naast kijker, operator en engineer. Per functie aan te passen op `/rights`.
- De demofabriek heeft voor elke rol een gebruiker, met de naam als wachtwoord.
  `sudo skipper-fleet demo` voegt ze toe aan een bestaande demo, alleen als alle PLC's gesimuleerd zijn.
- Helppagina over de demofabriek, in het Engels en Nederlands: wat erin zit, wat je kunt proberen
  en hoe je hem installeert. Ook te vinden op de voorpagina op GitHub.
- Deploy en Undeploy voor één of meer geselecteerde objecten in de ontwikkelomgeving, met de
  rechtermuisknop en in de knoppenbalk. Je ziet eerst wat er start, wijzigt of stopt. Werkt ook
  vanaf een schermserver en met meer PLC-servers, zie `docs/ontwikkelomgeving.md`.
- Procesbeelden-editor: hulplijnen bij het slepen (uitlijnen op randen en midden van andere
  elementen, Ctrl = vrij) en een automatisch concept in de browser dat je na een gesloten
  tabblad of crash kunt herstellen.
- Testwaarden in de procesbeelden-editor: *Testen* tekent het beeld zoals de operator het
  ziet, met live waarden en/of eigen testwaarden per tag (tabblad *Testwaarden*), zonder
  PLC en zonder te schrijven.
- Formules in procesbeelden: voorwaarden (`{ "expr": "Draait and not Storing" }`) en
  waarden van waarde-elementen, balken en animaties (`expr`, bv. `Niveau / Max * 100`),
  met rekenkunde, vergelijkingen, en/of/niet en functies zoals `round`, `if` en `bit`. De
  editor herkent formules in voorwaardevelden en controleert ze tijdens het typen.
- Gebeurtenissen met een reden: een voorwaarde, zoals een machine die stilstaat, geeft een lijst
  met periodes. Op `/events` kiest een operator de reden en staat de tijd per reden; een
  engineer beheert de lijsten met redenen. Ook als balk in de trend, over het verleden, in
  Excel en in het datawarehouse (`rpt.event`). Zie `docs/events.md`.
- De pagina *Parameterback-ups* werkt ook op een schermserver, met een keuze per PLC-paar.
- **Handmatige invoer:** operators vullen zelf een waarde in en schrijven die naar de PLC,
  bijvoorbeeld een labuitslag die niet vanzelf is binnengekomen. Dat kan op de pagina
  Handmatige invoer (`/entry`) en met een klik op de waarde in een procesbeeld of faceplate.
  Een engineer zet het per attribuut aan, met een minimum en een maximum. Wie wat invulde, met
  opmerking, staat in de audit trail. Zie `docs/manual-entry.md`.
- HTTPS in de runtime (`[api] tls = true`, rustls): eigen certificaat (`tls_cert`,
  `tls_key`, herladen bij vervanging zonder herstart) of een zelfgemaakt certificaat in
  `tls_dir` met de vingerafdruk in de log; `http_redirect` stuurt http door naar https.
  Beveiligingsheaders op elke pagina, HSTS met HTTPS.
- Hulp bij Skipper (`/help`): 17 pagina's voor operators en engineers, in het Engels en Nederlands,
  met zoeken. Dezelfde bestanden staan op GitHub in `docs/help`. De knop **?** en F1 openen op elk
  scherm de pagina over dat scherm. De technische documentatie is er ook te lezen, zonder internet.
- `deploy/setup-demo-screen.sh`: Skipper met een gesimuleerde PLC en een eerste gebruiker in
  één stap, zonder echte PLC. Stappenplan in `docs/installatie-ubuntu.md`.
- Centrale IO-lijst (`/io`): elk PLC-adres staat één keer in de lijst onder een tagnaam, en
  een attribuut koppel je met `@TAGNAAM`. Bewerken en plakken als in een spreadsheet,
  importeren uit STEP 7 (symbolentabel en AWL), CSV en Excel, en veel attributen in één keer
  koppelen op naam of adres. Je ziet welke IO nergens gebruikt wordt en welke attributen nog
  geen IO hebben. Zie `docs/io-list.md`.
- Koppeling op de template met `@{name}.Attribuut` geldt voor alle objecten van die template.
- Meldingen per e-mail (`/mail`): regels bepalen wie welke alarmen krijgt, op prioriteit,
  objecten, dagen en uren, na een wachttijd en eventueel alleen als niemand accepteert. Ook bij
  een verbroken PLC, een overname of een scriptfout. Na een overname gaat er niets dubbel en
  raakt er niets kwijt. Zie `docs/mail.md`.
- Inloggen met Windows-accounts (`/directory`): groepen in Active Directory bepalen de rol, ook
  voor bevestigen met een wachtwoord of een tweede persoon. Eigen gebruikers blijven werken als
  de domeincontroller weg is. Zie `docs/windows-accounts.md`.
- Export naar Excel van trends, alarmhistorie, batches en de audit trail, met echte tijden en
  getallen. Zie `docs/excel.md`.
- Procesbeelden: *Kruisende leidingen* onderbreekt de horizontale leiding waar een verticale
  hem kruist.
- Symbolen in blokstijl: parameters voor de kleuren van een platensectie, voor wanneer een
  sectie of tank actief is, voor het niveaubereik van een tank en voor de rand van een
  verwijzing. Nieuw: *Van beeld, pijl rechts*.
- `deploy/load-displays.sh` laadt ook klepinstellingen, voor objecten die er nog geen hebben.
- `deploy/load-displays.sh`: procesbeelden, symbolen en faceplates uit een JSON-bestand in
  een draaiende Skipper laden via de API. Nieuwe beelden worden opgeslagen en vrijgegeven;
  een beeld met dezelfde naam blijft ongemoeid.
- Pagina *Logs* (`/logs`, werkruimte Beheer, alleen engineers): de technische logs van alle VM's
  bij elkaar, met zoeken en filters op machine, service, tijd en ernst, meelopen met nieuwe regels,
  alle machines rond één moment en opslaan als bestand. `skipper-agent` leest het journaal van
  elke VM en gaat na een storing verder waar hij was. Bewaard: 14 dagen, hoogstens een miljoen
  regels per VM. Uitleg in `docs/logs.md`.
- Twee tekeningen van alle soorten machines, op de voorpagina van GitHub en in de hulp (*De machines*):
  hoe data loopt en hoe je ze beheert. Met een tabel van elke machine en wat er gebeurt als hij uitvalt.
- E-mail bij een gebeurtenis, bijvoorbeeld als een lijn langer dan 15 minuten stilstaat. Per regel
  kies je welke voorwaarden, na hoeveel minuten, of het alleen geldt als niemand een reden heeft
  gekozen, en of er ook een mail komt als het voorbij is, met de duur en de reden
  (`docs/mail.md`).
- Procesbeelden: element *Menu* voor de vaste header, met drie niveaus tegelijk in beeld. Je
  vult de knoppen zelf in de schermeditor. Een knop toont het dringendste alarm op de beelden
  eronder en krijgt een geel kader als daar een unit in held staat; met zoekveld en klok. Zie
  `docs/menu.md`.
- Modbus TCP: energiemeters, frequentieregelaars, weegschalen en andere apparaten uitlezen en
  beschrijven naast de S7-PLC's, ook seriële apparaten achter een gateway. Kies bij een
  nieuw apparaat de *Soort apparaat*; adressen zoals `HR100`, `40101` of `3/HR100(INT*0.1)`
  gaan in dezelfde velden als een STEP 7-adres. Zie `docs/modbus.md`.
- `{name}` werkt ook in een rechtstreeks adres, niet alleen in een koppeling met de I/O-lijst.
- MQTT-broker (Mosquitto) op een eigen VM: rol `mqtt` in `skipper-fleet`, versleuteld en met een
  account per sensor, camera of ander systeem (`skipper-fleet mqtt add`). Zie `docs/mqtt-broker.md`.
- Pagina **MQTT** (`/mqtt`) om in te stellen op welke broker Skipper waarden en alarmen publiceert,
  met een verbindingstest en de toestand per server. `[mqtt]` in het configuratiebestand geldt zolang er op
  de pagina niets is opgeslagen.
- Pagina Systeem: belasting van de broker (clients, berichten per seconde, weggegooide berichten, CPU en
  geheugen), en een systeemalarm als hij niet antwoordt.
- Waarden ontvangen via MQTT, bijvoorbeeld van slimme sensoren en camera's. Kies bij een
  nieuw apparaat de *Soort apparaat* *MQTT (ontvangen)*. Met *Meeluisteren en tags kiezen…*
  zie je wat er op de broker langskomt en zet je het in de I/O-lijst. Adressen zoals
  `mqtt:hal1/sensor3#temperatuur` gaan in dezelfde velden als een STEP 7-adres. Een sensor die
  te lang niets zendt, krijgt een slechte kwaliteit. Zie `docs/mqtt-receive.md`.
- CI-controle `scripts/names.py`: geen namen van leveranciers, klanten of fabrieken.
- De back-up van skipper-fleet bevat ook extra omgevingen; `restore --environment` zet er een terug.
- Omgevingen (`/environments`): volledig gescheiden Skippers op één server, elk met een eigen
  proces, poort en databases. Leeg te maken of als kopie. De naam staat boven elk scherm.
- Soort *simulatie*: elke PLC wordt nagebootst, een echte PLC wordt nooit benaderd.
- Ontwikkelomgeving (`/ide`): templates en visualisaties in eigen mappen, objecten in de
  weergaven Model, Deployment en Afgeleiden, en alles wat je opent als tabblad. Zie
  `docs/ontwikkelomgeving.md`.
- Visualisaties dupliceren, exporteren en importeren als JSON-bestand.
- **Ontwikkelserver**: een eigen VM voor engineers, met de rol `ide` van `skipper-fleet`. Zodra die
  draait, kun je op de schermservers niet meer ontwikkelen, ook niet via de API. Oude links gaan vanzelf
  naar de ontwikkelserver. Extra omgevingen, zoals een simulatie, verhuizen mee. Zonder ontwikkelserver
  verandert er niets. Zie `docs/ontwikkelserver.md`.
- PLC's via OPC UA, vooral voor de S7-1500, naast de S7-driver. Je kiest de soort bij de PLC,
  test de verbinding en keurt het certificaat van de PLC goed op het scherm. Met *Tags kiezen*
  blader je door de PLC en zet je tags in de I/O-lijst. Zie `docs/opc-ua.md`.
- Waarden via SQL ophalen zoals met de ophaalmanieren van AVEVA Historian: `export.full`, `export.delta`, `export.cyclic` en `export.average` (tijdgewogen, met minimum en maximum). De uitkomsten zijn gelijk aan die van het scherm Tabel.
- Hulppagina "Gegevens ophalen met SQL" met alle tabellen, kolommen en voorbeelden om te kopiëren.
- Pakketten (`/packages`): wijzigingen in meerdere visuals samen voorbereiden, testen met live
  waarden terwijl operators de oude versie houden, laten goedkeuren, in één keer publiceren en
  zo nodig terugzetten. Commando's uit een test naar een echte PLC zijn geblokkeerd tot de tester
  ze toestaat. Zie `docs/packages.md`.
- Berichten voor operators (`/notices`): bij het publiceren of terugzetten van een pakket, bij een
  deploy (optioneel) of los geschreven. Zoeken op object, beeld of tekst; gelezen per gebruiker.
- Dagelijkse back-up van parameters uit de PLC (scherm *Parameters*, `/parameters`). Wat
  afwijkt van de vorige back-up komt in een aparte tabel met oude en nieuwe waarde, en of
  het via Skipper of daarbuiten is gewijzigd. Attributen markeer je in de template met
  *Param.*; tijdstip en tijdzone stel je op het scherm in.
- `skipper step7 --parameters parameters.json` maakt van alle PLC-parameters
  objecten die meteen in de dagelijkse back-up meedoen.
- Scangroep `parameters`: eens per minuut als de PLC er geen eigen interval voor heeft.
- `skipper step7` met `--units` en `--parameters` samen hangt de parameters onder de klep,
  motor, meting of unit met dezelfde tag. Eerder geïmporteerde parameterobjecten houden hun
  naam en dus hun back-ups.
- `skipper step7 --parameters parameters.csv` maakt van een PLC-programma een lijst
  van alle parameters (kleppen, motoren, analoge ingangen, regelaars, units) met object,
  waarde in de bron, eenheid, adres en omschrijving.
- PLC's verdelen over meerdere servers of paren op één historian. Op het scherm *Servers*
  (`/nodes`) kies je welk paar welke PLC leest; een deploy gaat naar alle paren tegelijk. Een PLC
  wordt nooit door twee paren gelezen, en alarmen met hun bevestiging verhuizen mee. Zie
  `docs/plc-verdeling.md`.
- Eén regel in de shell van Proxmox maakt een complete beheer-VM, met Ubuntu en Skipper. Daarna maakt
  `sudo skipper-fleet create` de andere VM's op elke Proxmox-server. Je ziet eerst wat er gemaakt wordt, en
  bestaande VM's blijven ongemoeid. Zie `docs/beheer-vm.md`.
- Python-scripts hebben kleuren, regelnummers en inspringen in de editor. Een `me.X` die niet
  bestaat wordt onderstreept, en een lijst met functies staat erboven.
- Eigen tags: een tag zonder PLC die Skipper zelf bijhoudt. Vul als adres `:= 5` in. De waarde
  blijft bewaard na een herstart of omschakeling.
- Scripts starten ook op een tijdstip (met dagen van de week) of als een tag van een ander object
  verandert.
- `quality()` en `is_good()` vertellen of een waarde goed is.
- `history()` en `history_stats()` halen gelogde waarden, gemiddelden en draaitijden op.
- Gedeelde functies: een script met functies die alle andere scripts kunnen gebruiken
  (`from shared.Naam import functie`). Zie `docs/scripts.md`.
- Scherm `/query`: waarden van tags, alarmen, gebeurtenissen, batches en de audit trail als tabel,
  zonder SQL. Kies gegevens, periode en tags; het adres is als bladwijzer of link te bewaren.
  Niet in het menu, wel te openen met de knop *Tabel* in de trendtool.
- Receptenbeheer (`/recipes`): recepten per unit volgens ISA-88, met versies, goedkeuring door
  een tweede persoon, overnemen uit de PLC, voortdurend vergelijken met de PLC, import en export.
  Een goedgekeurd recept gaat via een wijzigingsset naar de PLC, alleen in een simulatie-omgeving.
- Rechten `recipe.edit`, `recipe.approve` en `recipe.download`; een operator heeft ze standaard niet.
- Referentiebatch: zet een goede batch vast en Skipper vergelijkt de volgende batches van die unit
  ermee. Het batchrapport toont het verschil per stap, de referentie als streepjeslijn in de
  trends en waar een meting het meest afwijkt. In de trendtool komt de referentie vanzelf mee
  (`docs/batch-report.md`).
- Waarden uit andere software, zoals een lab-, onderhouds- of ERP-systeem: via een webservice
  (REST, met JSON) of uit een database (Microsoft SQL Server of PostgreSQL), alleen lezen. Met
  *Proberen* zie je het antwoord op het scherm en zet je waarden in de I/O-lijst. Zie
  `docs/rest-sql.md`.
- Eigen rollen op `/roles`, bijvoorbeeld een operator per afdeling. Per rol en per area kies je
  *bedienen*, *alleen kijken* of *niet zichtbaar*. Dat geldt voor commando's, het accepteren en shelven
  van alarmen, recepten, trends, batches, parameters en exports. Ook de vaste rollen kun je per area
  instellen; zonder instelling blijft alles zoals het was. Een engineer ziet en bedient altijd alles.
- Eigen rollen kun je geven aan gebruikers en aan Windows-groepen, en per functie aanpassen op `/rights`.
- De demofabriek heeft drie area's en een gebruiker `ontvangst` die alleen de ontvangst bedient.
  `sudo skipper-fleet demo` voegt ze toe aan een bestaande demo.
- Rondleiding: onder elk scherm staat een smalle footer met de knop **Rondleiding**. Het scherm wordt
  grijs, behalve het deel waar de uitleg over gaat. Je kiest uitleg over dit scherm of over Skipper
  in het algemeen, en ziet alleen stappen over wat je zelf mag gebruiken. De rondleiding bedient
  niets, de alarmregel blijft in kleur en een nieuw alarm stopt hem.
- Procesbeelden-editor als ontwikkelomgeving: animaties per element (kleur op conditie of
  waarde, knipperen, vullen, verplaatsen, draaien, tekst bij aanwijzen, klikbaar-als),
  klikacties op elk element (beeld, faceplate, schrijven, bit omzetten), groepen met
  eigen zichtbaarheid, elementenlijst per laag, zoeken en vervangen van objectnamen en
  tags, kopiëren en plakken tussen beelden en tabbladen, verdelen en gelijke maten,
  `/hmi/edit?d=<beeld>`.
- Symbolen met parameters: een symbool declareert `params` (attr, tag, tekst, getal,
  kleur) en gebruikt `{Naam}` in vormen, toestanden en niveau; elk element op een beeld
  geeft zijn eigen waarden.
- Editor ingedeeld als een klassieke SCADA-grafische editor: menubalk (Scherm, Bewerken,
  Beeld, Schikken, Opmaak, Extra, Help), werkbalken voor opmaak en schikken (uitlijnen,
  verdelen, volgorde, groeperen, 90° draaien, spiegelen, zoom), gereedschap als iconen
  met de elementenlijst eronder, rechts een eigenschappenraster met inklapbare
  categorieën en tabbladen Toolbox, Objecten en Lagen, een taalkeuze om vertalingen van
  teksten in te voeren, zichtbaar raster, statusbalk met selectie en coördinaten, en
  automatische elementnamen (`Pipe3`, `Rectangle2`).
- Leidingen met een medium (product, CIP, water, stoom, regelsignaal gestippeld) en
  bijbehorende kleur.
- Werkplekken: per vak een eigen schermindeling (header en footer), de standaard of geen.
- Schermindeling (`/hmi/layout`): vaste gebieden met een eigen maat rond de procesbeelden,
  bijvoorbeeld een header met het menu en een footer met het ondermenu. Bij navigeren wisselt
  alleen het midden, ook voor alarmen en trend. Menu's zijn gewone beelden; het ondermenu
  volgt het gebied van het open beeld. Zie `docs/screen-layout.md`.
- Klikacties *Alarmen, trend of live waarden openen* en *Een menu in een vast gebied tonen*.
- Navigatie in de procesbeelden: tabbladen per gebied (`area`, `order`, `home`) met een
  stip in de kleur van het hoogste actieve alarm, knoppen terug/vooruit/startscherm, en
  klikacties `popup` (beeld als versleepbaar venster met live waarden), `back`,
  `forward`, `home` en `close`.
- **Schermserver**: een server die de waarden en alarmen van alle PLC-servers samen op één scherm
  toont, en van daaruit laat bedienen en alarmen laat bevestigen. Antwoordt een paar servers niet,
  dan staat dat op elk scherm. Aan te zetten met `[config_db] screen = true` of met de rol
  `hmi` van `skipper-fleet`. Zie `docs/schermserver.md`.
- Screenshots mailen vanuit Skipper: knop *Mailen* na het maken en op de pagina *Screenshots*, met
  eigen bericht en de afbeelding als bijlage, via de mailserver van de pagina *E-mail*. Voor
  operators en engineers, alleen naar het domein van de afzender en domeinen die een engineer
  toestaat. Elke mail staat in de audit trail. Zie `docs/screenshots.md`.
- Screenshots: een cameraknop bovenaan elk scherm (of F8 / Print Screen) legt het hele scherm
  vast, op een werkplek met alle vakken, met een regel eronder met omgeving, beeld, gebruiker en
  tijd. Direct te kopiëren of te downloaden om door te sturen.
- Pagina *Screenshots* (`/screenshots`) om ze terug te zien, met zoeken, notitie, link en
  verwijderen (alleen de maker of een engineer, in de audit trail). Opslag in de
  historian-database (`screenshot`). Zie `docs/screenshots.md`.
- **First scan** voor scripts: `first_scan` is waar bij de eerste run na een start van de server of
  een deploy van het object, en niet na een omschakeling. Een script kan ook alleen bij de start
  draaien (`"trigger": { "on": "start" }`). Zie `docs/handleiding.md`, *First scan*.
- Scripts in procesbeelden: klikactie *Script uitvoeren* en een script bij openen en
  sluiten van een beeld (schrijven via rechten en audit trail, als/dan, popup, faceplate,
  bericht), met controle terwijl je typt in de editor.
- **Scriptserver**: scripts op een eigen server of een paar, los van het lezen van PLC's en met de
  waarden van alle paren. Aan te zetten met `[config_db] scripts = true` of met de rol `script` van
  `skipper-fleet`, en te kiezen op het scherm *Servers*. Zie `docs/scriptserver.md`.
- Het geheugen van een script (`state`) blijft bewaard bij een omschakeling, een herstart en een
  deploy, met of zonder scriptserver. Bij het object is het te zien en leeg te maken.
- Procesbeelden: *Scrollen en zoomen* bij de eigenschappen van een beeld bepaalt of operators
  het beeld kunnen verschuiven en zoomen.
- Inloggen via een sessie: inlogscherm `/login`, sessiecookie (`HttpOnly`,
  `SameSite=Strict`, met HTTPS `Secure`) en een knop *Uitloggen* op elk scherm. Sessies
  staan ook in de configuratiedatabase (tabel `app_session`), zodat bedienaars bij failover
  of herstart ingelogd blijven. Instelbaar met `[api] session_idle_minutes` en
  `session_max_hours`.
- Schakelaar *Onderdrukken instellen…* op de alarmpagina: een engineer zet het onderdrukken
  (shelven) van alarmen aan of uit voor de hele fabriek. In de audit trail.
- Alarmlijst op een beeld: optie *Knop om te onderdrukken* (`shelve`), standaard uit.
- Logo in de kop van de schermen, op de inlogpagina, in het tabblad van de browser en in de
  Windows-client. De bestanden staan in `assets/`.
- Switches en UPS'en via SNMP (versie 1, 2c en 3): soort apparaat *SNMP* op het tabblad PLC's,
  met uitlezen, kiezen welke poorten aan moeten zijn en tags kiezen voor de I/O-lijst.
- Pagina Systeem: onderdeel *Netwerk en stroom* met de poorten van elke switch en de accu van
  elke UPS, en vijf systeemalarmen: geen antwoord, poort weggevallen, op de accu, accu bijna
  leeg en storing in een UPS.
- Uitleg in `docs/snmp.md`.
- *Status van deze server*: de enige pagina op een PLC-server als er een schermserver is, met de
  PLC-verbindingen, de status van de datapunten en het log van die machine.
- Stored procedures en SQL-opdrachten uitvoeren in SQL Server en PostgreSQL, ook als ze gegevens
  wijzigen. Een engineer geeft per opdracht toestemming, met recht en bevestiging. Starten kan met
  een knop, een beeldscript, een Python-script (`run(...)`), een wijziging van een tag, een
  voorwaarde, een interval of een vast tijdstip. Elke uitvoering die iets kan wijzigen staat in de
  audit trail. Zie `docs/stored-procedures.md`.
- Waarden van tags in een SQL-query of REST-pad: `{TA100100.Level}`, `{me.BatchId}` en `{me}`. In
  SQL gaan ze als parameter mee.
- 29 symbolen in blokstijl, en per beeld een symboolstijl:
  blokstijl (standaard, open of draait is groen) of ISA-101.
- Kleppen per object instelbaar op de tab *Config* van de faceplate: lijntjes in het blokje,
  utility type en plek van de tagnaam, met dezelfde bitwaarden als het bestaande bedieningssysteem.
- Symbolenbibliotheek met 98 nieuwe symbolen (kleppen, pompen, tanks, warmtewisselaars,
  separatoren, instrumenten, leidingdelen, machines), in de editor per groep en met een
  zoekveld. Zie `docs/symbolen.md`.
- Een object op het beeld slepen kiest het symbool op de tagletters (`HV` wordt een
  handklep, `PU` een centrifugaalpomp).
- Niveauvulling volgt de vorm van de tank (`level.shape`), en symboolteksten kennen
  `{object}`, `{letters}` en `{number}`.
- Grenswaarden en systeemalarmen: op de pagina *Systeem* stel je de grenzen voor schijf,
  geheugen en CPU in, voor alle VM's en per VM; de agents lezen ze centraal. Een VM die
  wegvalt, een service die niet draait, een grens die overschreden wordt, een omschakeling,
  fencing, bufferen van de historian en een mislukt script worden systeemalarmen in de
  gewone alarmlijst en banner van elke server, en per mail met het nieuwe onderwerp
  *Systeemalarmen*. Uitleg in `docs/systeembewaking.md`.
- Centrale systeembewaking: `skipper-agent` op elke VM meldt CPU per core, geheugen, schijven,
  netwerk en de services van de rol aan een eigen database `skipper_monitor` op de
  configuratieserver. De runtime meldt elke omschakeling, fencing, periode van bufferen,
  verbroken PLC-verbinding en scriptfout met de oorzaak, ook als de database even weg is
  (buffer op schijf). Alles op de nieuwe pagina *Systeem* (`/system`). Uitleg in
  `docs/systeembewaking.md`.
- Scriptfouten met de tekst van de foute regel, wat de run startte en de templateversie; bij
  een time-out de regel waarop het script bleef hangen. Nieuw in scripts: `warn(...)` en
  `error(...)`.
- Operatorscherm: knop *Tags* (Alt+T) toont de object- en tagnamen op het procesbeeld; klik
  op een naam om hem te kopiëren.
- Tanks (`TP_Tank`) hebben de unit-timers `RemainTimeCleaned` (resterende
  schoontijd, uren) en `ActualProductTime` (producttijd, minuten) met de waarschuwingen
  `CleanedTimeWarning`, `ProductTimeWarning` en `ProductTimeFault`. Tankkaarten en de
  faceplate *TP Tank* tonen beide tijden als uren:minuten.
- Kaartrijen en waarden in een faceplate kunnen met `duration` (`s`, `min` of `h`) een
  tijdsduur als uren:minuten tonen, met dagen ervoor boven 24 uur.
- `deploy/setup-redundancy-test.sh`: redundantie testen met vier VM's (database, gesimuleerde
  PLC's en twee Skipper-servers), met een rapport van omschakelingen, onderbrekingen en dubbele
  waarden. Stappen in `docs/test-redundantie.md`.
- `deploy/install-test-ubuntu.sh`: opties `--db-host` (database op een andere machine) en `--no-db`.
- `deploy/setup-demo-screen.sh --empty`: een lege Skipper met een eerste gebruiker, zonder
  gesimuleerde PLC en zonder objecten.
- Stappenplan voor een test met een echte S7-300 in `docs/test-s7-300.md`.
- Themakleuren: één vaste kleur per betekenis (actief, storing, gepauzeerd, product, enzovoort) voor
  alle procesbeelden. In de editor kies je de betekenis; *Opmaak › Themakleuren…* wijzigt een kleur
  voor de hele fabriek en open beelden veranderen meteen mee. Eigen kleuren toevoegen kan ook. Zie
  `docs/theme-colours.md`.
- *Opmaak › Vaste kleuren vervangen…* zet de vaste kleuren van een bestaand beeld om naar themakleuren.
- Procesbeelden: element *Tijdkiezer* dat de periode van het beeld instelt, element
  *Alarmhistorie* dat die periode volgt (zo teken je een alarmhistoriepagina), trends met
  *Volg de tijdkiezer*, en element *Webpagina* (eigen pagina's of https-sites in een sandbox;
  alleen https/http/eigen paden, melding bij http binnen https).
- Trend in procesbeelden en faceplates (`/trend-embed.js`): nieuw beeldelement `trend` en
  het faceplate-control `trend` met `inline: true` tonen historie zoals de trendtool
  (getrapte lijnen, stap als achtergrond met staptekst, alarmgrenzen, digitale balken),
  live ververst, met periodeknoppen en een link naar de trendtool. TP Tank en TP Lijn
  hebben een tabblad *Grafiek*.
- Trendtool: trendbibliotheek in de configuratiedatabase (`trend_set`, mappen, delen met
  iedereen, `?set=<id>`), met import van trends die nog in de browser stonden.
- Trendtool: notities op de tijdlijn (tijdstip of periode, optioneel bij een tag) in de
  historian-database (`trend_note`), geaudit en nooit gewist; bedieningen uit de audit
  trail (schrijfacties en alarmbevestigingen op de pennen) als markeringen.
- Trendtool: alarmgrenzen als stippellijn, gestapelde weergave (elke feit-pen een eigen
  strook) en tijdverschoven pennen om met gisteren of vorige week te vergelijken.
- Trendtool: knop *Object…* (`/trend-objects.js`) kiest een object in een boom met zoeken
  en voegt gelogde tags toe van het object en alles eronder (kinderen in het model en
  objecten met de naam als deel), met filter op soort en een beginselectie. Een keuze
  kan als groep (bv. Temperaturen) worden opgeslagen en werkt dan voor elk object van
  hetzelfde template.
- Trendtool: tijdlijn met de fasen van de units in de trend (`/api/trend/phases`,
  `web/trend-runs.js`): een balk per actieve periode uit het fasestatuswoord, met begin,
  eind, duur, vasthouden, resultaat en alarmen van de fase; klikken zoomt in op de fase.
- Uitchecken van objecten, templates en PLC's in de ontwikkelomgeving, zodat er maar één persoon
  tegelijk een object wijzigt. Met inchecken, ongedaan maken en overnemen, zie
  `docs/ontwikkelomgeving.md`.
- CIP in de faceplate van units: `skipper step7 --units` maakt van elk CIP-circuit van een lijn of
  unit een object `<unit>_CIP` (`TP_CIP`, afgeleid van `TP_Fase`), met programma, wachtrij,
  interlocks en running faults met tekst, en wat het CIP-station doet. Welk circuit bij welke
  unit hoort en alle adressen komen uit het PLC-programma.
- Faceplate *TP Unit* heeft een tabblad CIP (programma en mee te reinigen machines kiezen,
  aanvragen, intrekken, volgen) en toont CIP tussen de fases. Een circuit van een lijn heeft
  de faceplate *TP CIP*.
- Een simulatieomgeving bootst de wachtrij, het CIP-station en het leeglopen na.
- `skipper step7 --units` maakt van elke fase van een unit een eigen object (`TP_Fase`, onder de
  unit) met toestand, stap, commando en alle interlocks en running faults met de tekst uit
  het PLC-programma. Xfers krijgen hun voorwaarden ook.
- Units met een receptdatablok krijgen de template `TP_Unit` (afgeleid van `TP_Lijn`): recept,
  materiaal en hoeveelheden van de lopende batch en de wachtrij.
- Faceplate *TP Unit* met een kop (huidig, wachtrij) en de tabbladen Productie, Fases,
  Parameters, Alarmen, Notities, Trends en Synoptic. De onderdelen zijn ook in eigen
  faceplates te gebruiken (`batchtable`, `unitboard`, `parameters`, `notes`, `synoptic`).
- Een faceplate kan controls boven de tabbladen hebben (`header`) en mag tot 1100 px breed zijn.
- De import in `/ide` neemt stapteksten en voorwaardeteksten uit het importbestand mee.
- De demo-PLC simuleert fases, recepten en voorwaarden van units.
- Een updateserver voor een omgeving zonder internet: één VM in de DMZ waar de andere VM's Ubuntu,
  TimescaleDB, Rust en Skipper vandaan halen. Koppelen met `skipper-fleet update-server`; zie
  `docs/updateserver.md`.
- De beheerpagina zegt het als de updateserver GitHub niet kan bereiken.
- Per databaseserver zie je hoeveel verbindingen in gebruik en nog vrij zijn: op *Systeem* (met een
  grafiek), op het dashboard, op de beheerpagina en in `skipper-fleet list`.
- Knop **Herstarten** op de beheerpagina voor VM's die na een Ubuntu-update opnieuw moeten starten: per VM, allemaal
  (één voor één, reserve eerst) of de beheer-VM zelf. In de terminal: `skipper-fleet restart`.
- Faceplates, beelden en symbolen horen bij een template en gaan over op afgeleide templates.
  Met *Variant maken* krijgt een afgeleide een eigen kopie.
- `{me}` in een beeld staat voor het object waarvoor een knop het beeld opent.
- Visualisaties hernoemen en verwijderen; je ziet eerst waar ze worden gebruikt.
- Skipper-client voor Windows: toont de webschermen schermvullend op elke monitor, start mee met
  Windows, speelt alarmgeluid en gaat naar de andere server als de eerste uitvalt. Een
  zelfgemaakt certificaat werkt pas na goedkeuring van de vingerafdruk.
- Pagina `/stations` (werkplekken): per monitor de indeling (een tot vier vakken), welk
  procesbeeld, alarmen of trend erin staat, en op welke monitor gekozen beelden openen. Zie
  `docs/workstations.md`.
- Teksten en knoppen op een werkplek schalen mee met de resolutie van de monitor.
- Uitloggen, screenshots en berichten in de kop van elk scherm, ook waar ze ontbraken (onder andere
  Dashboard, Systeem, Diagnose en Parameters).
- Wijzigingssets voor parameters (`/parameter-sets`): een voorstel met reden en voorbeeld,
  grenzen en rol per parameter, en per rij een controle, schrijfopdracht en teruglezing. Voor
  elke rij gelden dezelfde rechten als voor een losse schrijfopdracht.
- Diagnosepagina (`/diagnostics`) voor PLC-scangroepen, historian, MQTT en browserverbindingen.
- JavaScript-tests in CI en `AGENTS.md` voor andere ontwikkeltools.
- XY-grafiek in de trendtool: twee metingen tegen elkaar, zoals druk tegen flow, met kleur per
  tijd, stap of batch en de best passende lijn (`docs/trend-xy.md`).
- Zware belasting in een simulatieomgeving (`/simulation`): elke waarde van elke gesimuleerde PLC
  verandert bij elke scan, desgewenst met een alarmstorm. De pagina toont wijzigingen en opslag per
  seconde, de wachtrij en het gebruik per core. Stopt vanzelf en zet de simulatie terug. Zie
  `docs/performance.md`.
- `deploy/tune-postgres.sh` stelt PostgreSQL in op veel schrijven. De installatiescripts doen dit
  vanzelf.
- `skipper step7 --units`: PLC-programma's met standaardblokken voor units worden
  templates `TP_Tank`, `TP_Lijn` en `TP_Xfer` met objecten op de echte adressen uit de
  AWL (xfer-status uit de `_USR_Xfer`-structs in het tank-DB, fasestatus als woord,
  stap, WorkID, BatchID). Afwijkende DB's krijgen I/O-overrides. Ingebouwde faceplates
  *TP Tank*, *TP Lijn* en *TP Xfer*; `routes` kan met `checked` een ander attribuut voor
  het vinkje lezen dan het schrijft. Zie `docs/plc-units.md`.
- `skipper step7 --units` leest ook xfer-structs in units die geen tank zijn
  (WW-units, lijnen), zoals `"WW200500".PL200100_XferIn`. Zo komen lijnen die alleen op
  een WW-unit aangesloten zijn ook in het importbestand.
- Voorbeeld `units_demo_plc`: een gesimuleerde S7 voor een importbestand met units
  (tanks vullen en legen, lijnen produceren, xfers in de wachtrij of actief), om de
  processchermen zonder PLC te proberen. `TP_Tank.Level` heeft eenheid `%` en kaarten van
  `TP_Tank`/`TP_Lijn` tonen standaard de zinvolle waarden (materiaal, temperatuur,
  gewicht; stap, materiaal, batch-id).
- Store-and-forward naar schijf (nieuwe crate `skipper-spool`, `[storage] spool_dir`):
  procesdata, alarmovergangen en audit-events die hun database niet bereiken gaan naar
  de lokale schijf en worden later in volgorde weggeschreven, ook na een herstart.
  Instelbaar maximum per spool; de systemd-unit maakt `/var/lib/skipper` schrijfbaar.
- Gebruikersbeheer in de browser op `/users`: accounts, rollen, taal en uitschakelen in
  de configuratiedatabase (tabel `app_user`), eigen wachtwoord wijzigen, alles in de
  audit trail. `[[api.user]]` blijft als noodaccount.
- Redundantie: de alarmlijst (met bevestigingen) gaat mee naar de node die het overneemt
  en blijft bewaard over een herstart (tabel `alarm_current`, gevuld uit het journaal).
- Procesbeelden: tank/lijn-overzichten. Objectkaarten (`card`:
  status, rijen, niveaubalk, waarde in de kop), xfer-symbolen ▽/△ met volgnummer en
  faceplate *Xfer*, en een generator *Tank/lijn-matrix* in de editor. Faceplates kunnen
  tabbladen hebben en nieuwe bedienelementen: `routes` (bron/bestemming = xfers aanvragen),
  `interlocks` (voorwaarden met ✓/⛔) en `phaselist` (meerdere fasen per unit, Start
  geblokkeerd zolang een voorwaarde niet klopt). Ingebouwde faceplate *Lijn*. Waarden en
  kaartrijen kunnen een stapnummer als staptekst tonen. Demo uitgebreid met drie lijnen en
  xfers.
- Import uit AVEVA System Platform (Wonderware): een Galaxy dump (CSV, ook UTF-16) wordt
  omgezet naar Skipper-templates, objecten en PLC's. Templates worden opgebouwd uit hun
  instances (UDA's, extensions, I/O, alarmen, historisering, deadband, eenheden); S7-
  adressen (`PLC01.Fast.DB110,REAL4`, `DB10.DBD4`, `MX10.3`, ...) worden een adrespatroon
  met `db`/`base` per object, afwijkingen worden overrides. Tagnamen naar de conventie
  (`YV_110311` → `YV110311`), ontbrekende areas, ISA-88/95-niveaus uit de containment.
  In `/eng` onder Importeren met preview, PLC-mapping, versies na opslaan en fouten;
  ook `skipper aveva`. Zie `docs/aveva-import.md`.
- Engineering: Skipper-bestanden (JSON of CSV) importeren via bestandskeuze, objecten
  exporteren als Skipper-bestand (templatebibliotheek), alarmen per object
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
- MQTT-publisher (`skipper-mqtt`, `[mqtt]` in de runtime): waarden en alarmen naar een
  broker in een unified namespace met topics volgens de ISA-95-hiërarchie. Per attribuut
  `publish` en `publish_deadband` op de template, per instantie te overschrijven, in het
  engineeringscherm. Alleen bij wijziging, bundelen per `flush_ms`, retained, begrensde
  wachtrij (alleen de nieuwste waarde per tag), alles opnieuw na een reconnect, oude topics
  opruimen na een deploy. Alarmen als retained toestand per alarm, eventstroom en
  overzicht. Node-status met last will, alleen de actieve node publiceert. TLS (eigen CA,
  optioneel clientcertificaat) en login. Status in `/api/info` en het bedienscherm.
  Belastingstest: `cargo run --release -p skipper-mqtt --example bench`.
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
- `skipper-events`: tabel `batch_event` (ISA-88: batch en stap start/einde, hold, restart,
  met workid en batchid) in de historian-database, en afleiding van events uit de
  contexttags per unit.
- `skipper-dwh` en `skipper-dwh`-CLI: datawarehouse in een aparte database met sterschema;
  tijdgewogen uur- en minuutwaarden (correct bij deadband), soorten per tag (feit of
  dimensie), batches, stappen en waarden per stap, rapportviews `rpt.*`, herladen bij
  laat binnenkomende data, actief/stand-by via een advisory lock.
- `skipper-sim` en `skipper-sim`-CLI: gesimuleerde zuivelinstallatie met werkorders,
  batches, stappen, holds en deadband-logging, als historie of live.
- `deploy/install-test-ubuntu.sh`: testmachine op kale Ubuntu 24.04 inrichten
  (PostgreSQL + TimescaleDB, databases, Rust, bouwen, PLC-netwerkkaart, Claude Code, demo),
  en `deploy/skipper-dwh.service`.
- Historian: tabel `backfill_range` registreert tijdvakken waarin samples te laat zijn
  geschreven (`HistorianConfig::late_after`, standaard 5 minuten).
- Rust-workspace met `skipper-core` (waarden, kwaliteit, samples, SemVer-hulpfuncties).
- `skipper-s7`: S7Comm-driver voor S7-300/400 met STEP 7-adressen (Engels en Duits),
  leesoptimalisatie, echte bit-writes, per-item foutafhandeling, scan groups,
  automatisch herverbinden en statusinformatie.
- `skipper-s7` CLI om de driver tegen een echte PLC te testen (`info`, `read`, `write`, `poll`, `bench`).
- Gesimuleerde PLC (`cargo run -p skipper-s7 --example simulator`).
- `skipper-historian`: procesdata naar PostgreSQL, TimescaleDB-hypertable met compressie
  als die extensie er is; bulk-writes met `COPY BINARY`, buffer bij databasestoring,
  ruwe en geaggregeerde queries.
- `skipper-audit`: audit trail in een aparte database, append-only (trigger) met
  SHA-256-hashketen en verificatie.
- `skipper-runtime`: datalogger-service (PLC's naar historian, systeemgebeurtenissen naar
  audit), TOML-configuratie met CSV-import van tags, systemd-unit.
- `skipper-model`: objectmodel met templates (overerving, adrespatronen), instanties,
  ISA-88/95-hiërarchie, SemVer per object afgeleid uit de wijziging, deployplan,
  bulk-aanmaak uit CSV, JSON en genummerde series.
- `skipper-config`: configuratiedatabase met onveranderlijke versies per object,
  deployments per node en rapportage van draaiende versies.
- `skipper` CLI: import, series, delete, validate, tags, export, deploy, history, running.
- `skipper-runtime` kan zijn configuratie uit de configuratiedatabase halen (`[config_db]`),
  logt alleen attributen met *historize*, en pikt nieuwe deployments automatisch op.
- `skipper-runtime` (was `skipper-logger`): bedien-API met REST en WebSocket, HTTP Basic
  login met Argon2 en rollen (viewer/operator/engineer), bediening met audit van elke
  poging, historie-endpoint, en een eerste HTML5-bedienscherm (live, trend, schrijven, audit).
- `skipper-alarms`: alarmen op attributen (boven/onder met deadband, discreet), prioriteit,
  ISA-18.2-toestanden, alarmjournaal; in de runtime: alarmlijst, bevestigen (geaudit) en
  alarmpaneel in het bedienscherm.
- Redundantie: twee of meer runtimes met dezelfde `[redundancy] group` vormen een
  actief/stand-by-paar via een lease in de configuratiedatabase. Alleen de actieve node
  pollt PLC's; de stand-by neemt over na `ttl_ms` (standaard 3 s), bij netjes stoppen direct.
- `skipper-dexpi`: DEXPI 2.0-import (apparatuur, instrumenten, kleppen) met instelbare
  mapping naar templates en ISA-95-hiërarchie uit tagnummers; `skipper dexpi` maakt er een
  CSV-voorstel van om in Excel aan te vullen.
- Scripts in Python op templates (interval of bij wijziging), uitgevoerd in een aparte
  script host die de runtime bewaakt: timeouts, herstart, vastlopende scripts uitgezet tot
  de volgende deploy, fouten en mislukte writes in de audit trail, `GET /api/scripts`.
- Deployplan toont nu ook gewijzigde templates (bijv. een aangepast script).
- `skipper-step7` en `skipper step7`: symbooltabel (.SDF/.ASC/.SEQ) en AWL-bronnen
  (UDT's, DB's, FB-interfaces) inlezen en per DB-element het absolute adres berekenen;
  uitvoer in het tag-CSV-formaat van de runtime.
- Bedienscherm: tab Objecten met ISA-95-objectboom en faceplate per object (waarden,
  schrijven, alarmen, scripts, versies); `GET /api/objects`.
- Alarmmeldingen tonen REAL-waarden met hooguit 2 decimalen.
- Deadband-logging: `log_deadband` per attribuut, override per instantie, maximaal
  interval `[historian] max_interval_s`; statistiek in het runtime-log.
- Belastingstest voor de historian (`skipper-historian` example `load`).
- `role` per attribuut (analog, flow, counter, digital, state, identity) en `batch` op
  unit-templates: welke attributen batch-id, work-id, stap, product en recept zijn.
- CI met rustfmt, clippy en tests (inclusief PostgreSQL/TimescaleDB).

### Opgelost
- Een nieuwe server zonder deployment maakt de alarmlijst van de andere servers niet meer leeg
  bij de eerste start na het bijwerken.
- Na een herstart stonden lopende alarmen alleen in de basistaal in de lijst.
- AVEVA-import: een trendgrens die naar een ander attribuut verwijst
  (`EUValue.TrendHi.InputSource`) werd een los attribuut.
- AVEVA-import: arrays en `EngUnitsMax.EngUnits` stonden onterecht bij "niet overgenomen".
- AVEVA-import: regeleinden in scripts die de dump als `\n` schrijft, worden weer regeleinden.
- AVEVA-import: `stat` en `Stat` zijn één scangroep (AVEVA let niet op hoofdletters).
- AVEVA-import van echte Galaxy-dumps: kolomnamen met type (`Level(MxFloat)`) en lege
  UDA-definities gaven geen attributen; contained templates (`$Unit.Fase`), discrete alarmen
  zonder `.Alarmed`, bitnummers met twee cijfers (`X14.03`), `IODevice`, scripts zonder code
  en scriptinstellingen worden nu herkend.
- Gebieden tellen niet meer mee bij de controle op de tagnaamconventie.
- Trend: een pen op een vierde of latere schaal werd niet getekend.
- De Windows-client gaat ook naar de andere server als de huidige vastloopt: die neemt dan nog wel
  verbindingen aan, maar geeft geen antwoord.
- Uitloggen op de ene server geldt binnen vijf minuten ook op een andere server met dezelfde
  configuratiedatabase.
- Na een herstart van PostgreSQL maakt de runtime weer verbinding met de configuratiedatabase.
  Eerder merkte hij nieuwe deployments pas op na een herstart van de runtime zelf.
- Fencing bij redundantie werkt ook als de configuratiedatabase niet meer antwoordt zonder
  de verbinding te verbreken (netwerk weg): de lease-aanroep heeft een korte maximale
  wachttijd, de controle valt op 4/5 van de leasetijd en de schermen hebben een eigen
  verbinding, zodat een lange engineeringactie de lease niet ophoudt.
- Valt de historian tegelijk met de actieve server uit, dan houdt de reserve de alarmlijst met
  bevestigingen, en worden open batches niet opnieuw gestart.
- Een databaseserver die zonder bericht wegvalt, wordt na enkele seconden opgemerkt.
- De systeembewaking op de VM met de configuratiedatabase kan nu ook zijn eigen meldingen opslaan.
- `skipper-fleet apply` stopte bij een opstelling met negen VM's, omdat PostgreSQL op `conf-1` geen vrije
  verbindingen meer had. De databases staan er nu 300 toe, en meer als er meer VM's zijn. Daarvoor herstart
  PostgreSQL een keer tijdens `apply`. Een hogere waarde die iemand zelf heeft gezet, blijft staan.
- Verbindingen van een VM die zonder stroom kwam, blijven niet meer twee uur bezet.
- De melding zegt nu dat er geen vrije verbindingen zijn, en niet meer dat versleutelen niet lukt.
- Bij het maken van een VM staan er geen honderd regels `transferred` meer in het verslag.
- Datawarehouse: samples die 2 tot 5 minuten te laat bij de historian binnenkwamen, konden in
  de uurwaarden ontbreken. `skipper-dwh` laadt een uur nu 6 minuten na afloop (`--lag-s`
  standaard 360, was 120), langer dan de 5 minuten waarna de historian een sample als laat
  noteert; bij een kortere `--lag-s` volgt een waarschuwing.
- Hold op een fase van een tank in de demofabriek geeft nu een gele rand in het menu.
- Vaste teksten en teksten bij een waarde (`map`) in een procesbeeld verschijnen in de taal van de
  gebruiker als er een vertaling is.
- Procesbeelden opent met het startscherm (`home`) in plaats van het eerste beeld op alfabet.
- Het scherm *Gebeurtenissen* staat in het menu van de werkruimte *Analyse* en heeft dezelfde
  kleurbalk als de andere schermen. De knop in de trendtool is daarmee vervallen.
- Een omgeving kopiëren mislukte zodra iemand één keer *Werkplekken* of *Recepten* had geopend.
  Recepten en de indeling van de werkplekken gaan nu mee in de kopie; de Windows-client niet.
- *Dashboard* en *Systeem* telden de eigen tags mee als een extra PLC. Is de enige PLC van een
  server weg, dan is dat nu weer een storing en geen waarschuwing.
- De pagina *Rechten* toont een naam bij het recht om procedures in een database uit te voeren.
- `skipper-fleet backup` en de nachtelijke back-up mislukten met `de back-up is niet compleet`,
  sinds de systeembewaking haar database op `conf-1` heeft.
- Systeemalarm "bewaart samples op schijf" kwam op een actieve PLC-server zonder PLC's, waar
  niets te bewaren is.
- Een systeemalarm over de historian of een PLC bleef staan als de server intussen was
  herstart, reserve was geworden of de PLC aan een ander paar was gegeven.
- Het logboek van de servers stond vol meldingen van PostgreSQL over tabellen die al bestaan.
- De pagina *Parameters* op een schermserver zegt in de taal van de gebruiker op welke
  PLC-server de parameters staan.
- Op een telefoon of kleine tablet vielen de knoppen in de kopbalk buiten beeld en was het menu weg.
- In de nachtmodus was de legenda van een trend in een procesbeeld niet te lezen.
- De knoppen voor hulp en schermafdruk stonden niet op elk scherm in dezelfde volgorde.
- Livescherm: de lijst met tags en de objectweergave stopten bij de eerste aan/uit-waarde.
- Voorbeelden van symbolen met parameters tonen de standaardwaarden.
- Nachtmodus: de alarmknoppen buiten de alarmlijst (Accepteren, bladeren en Alarmlijst in de
  alarmregel, de knoppen boven de alarmpagina en in de pop-up) waren wit met lichte tekst. Ze
  nemen nu de donkere kleur van het scherm over. Hetzelfde voor het notitieveld in de trend.
- Nachtmodus: gekleurde knoppen (Opslaan, gekozen tabbladen) zijn donkerder blauw
  (`--accent-fill`), zodat de witte tekst goed leesbaar is.
- Een kopie van een omgeving maken lukte niet meer sinds de themakleuren ("table `theme` ... cannot be
  copied").
- Een server die start met andere objecten meldt de alarmen van een andere server niet meer af.
- Hele getallen komen in een script binnen als heel getal (`5` in plaats van `5.0`), en
  `me.Teller += 1` werkt nu ook op een tag van het type INT.
- Excel-export van een trend: had een tag meer dan 500.000 waarden, dan bleef de laatste gelezen
  waarde tot het einde van de periode staan. De regels stoppen nu bij die laatste waarde.
- `skipper-dwh` startte niet op een machine met `SKIPPER_CONFIG_DB` maar zonder
  `SKIPPER_DWH_NODE`, zoals na `install-test-ubuntu.sh`. Zonder node telt nu elke node mee die
  een deployment heeft.
- Trendtool: een periode waarin geen server gegevens verzamelde, trok een vlakke lijn alsof er
  gemeten was. De runtime legt nu vast wanneer hij verzamelt (`collect_span` in de historian,
  `src/collecting.rs`) en de trend (ook in procesbeelden) toont de tijd daarbuiten als gat.
  Waarden die door deadband-logging lang gelijk blijven, worden geen gat.
- Trendtool en trends in procesbeelden en faceplates: de cursor trilde. Hij blijft nu onder de muis
  als een live grafiek ververst, het kader met de waarden verandert niet meer steeds van breedte en
  de grafiek wordt niet meer bij elke muisbeweging opnieuw getekend.
- Faceplate *TP Unit*: een commando wordt niet meer verstuurd als de fase of xfer veranderde
  terwijl het bevestigingsvenster open stond.
- Faceplate *TP Unit*: bij een geselecteerde xfer of een xfer in de wachtrij heet de knop nu
  *Vrijgeven*, want dat is wat hij doet.
- Faceplate *TP Unit*: er staat nu bij waarom bedienen niet kan (geen recht, of geen
  simulatie-omgeving).
- *Systeem* toont de grafieken nu meteen als je er vanaf het dashboard naartoe gaat, en niet pas na een minuut.
- Een template, object of PLC met de naam van een eerder verwijderd exemplaar kon niet worden
  opgeslagen. De versies lopen nu door na de verwijderde versie.
- Veel tags in één PLC kostten onnodig veel rekentijd bij elke scan.
- Bij een afgebroken databaseverbinding kon een blok historie verloren gaan dat al als opgeslagen
  was geteld.
- De schermeditor opende niet bij meer dan ongeveer 100.000 tags.

### Beveiliging
- Nieuwe toegang `simulation` voor attributen: schrijven kan alleen in een simulatie-omgeving.
  De runtime weigert het in elke andere omgeving, ook voor scripts en ongeacht de rechten.
- Na 5 verkeerde wachtwoorden binnen 10 minuten is inloggen met die gebruikersnaam 5
  minuten geblokkeerd. Elke inlogpoging en elk uitloggen komt in de audit trail.
- Een nieuw wachtwoord of een uitgeschakeld of verwijderd account beëindigt de sessies
  van die gebruiker.
- De browser toont geen eigen wachtwoordvenster (Basic auth) meer; scripts kunnen Basic
  auth blijven gebruiken.
- Het verkeer naar de databases en tussen de VM's is versleuteld, ook bij databases met een kopie
  (Patroni en etcd). `skipper-fleet` maakt de certificaten. Een bestaande opstelling gaat vanzelf
  over bij `skipper-fleet update`, zonder dat het lezen van de PLC's stopt.
- Het wachtwoord van de mailserver staat versleuteld in de configuratiedatabase. De sleutel staat op
  de servers (`[secrets] key_file`). Een wachtwoord dat er al leesbaar stond, wordt vanzelf versleuteld.
