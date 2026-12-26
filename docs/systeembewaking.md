# Systeembewaking

Op de pagina **Systeem** (`/system`, link bij Engineering en Diagnose) zie je hoe alle
servers ervoor staan en **wat er gebeurde, en waarom**. Elke omschakeling, elke periode van
bufferen, elke verbroken PLC-verbinding, elke scriptfout en elke gestopte service staat er
met de oorzaak in gewone taal. Je hoeft daarvoor niet in logbestanden te zoeken of op een
server in te loggen. De volledige technische logs van alle VM's staan op de pagina **Logs**, zie
[logs.md](logs.md); een engineer komt daar ook met de link bij een melding.

```text
  plc-1a   plc-1b   hist-1   dwh-1   ...      elke VM: skipper-agent (elke 10 s)
     │        │        │       │              runtime: gebeurtenissen en gezondheid
     └────────┴────────┴───────┴──────────►  conf-1: database skipper_monitor
                                                 │
                                   pagina Systeem in elke runtime
```

## Wat je ziet

- **Servers:** een tegel per VM met CPU (en de drukste core, zodat je ziet of één core de
  bottleneck is), geheugen, de volste schijf, hoeveel services draaien van het aantal dat er
  hoort te draaien, en wat er mis is. Een VM die drie rondes niets meldt staat op
  *onbekend*: de VM, de agent of het netwerk ligt eruit.
- **Details van een server** (klik op de tegel): trends van het laatste uur, 24 uur of 7
  dagen, de services met hun laatste resultaat en het aantal herstarts, de schijven, en per
  runtime de PLC-verbindingen en scripts. Op een databaseserver ook verbindingen, grootte
  per database en replicatie. Op de tegel staat hoeveel verbindingen in gebruik en nog vrij
  zijn. Dat is iets minder dan `max_connections`: PostgreSQL houdt er drie apart voor de beheerder.
- **MQTT-broker:** clients, berichten per seconde, weggegooide berichten, en CPU en geheugen
  van Mosquitto. Alleen met een VM met de rol `mqtt`, zie [mqtt-broker.md](mqtt-broker.md).
- **Netwerk en stroom:** een tegel per switch en UPS die via SNMP gelezen wordt, met de
  poorten of de accu. Instellen gaat in het engineeringscherm, zie [snmp.md](snmp.md).
- **Wat er gebeurde, en waarom:** de tijdlijn over alle servers, te filteren op server, ernst
  en tekst. Klik op een regel voor de details: de laatste lease-verlengingen voor een
  omschakeling, of de traceback van een script (alleen voor engineers).

## Welke oorzaken Skipper zelf vaststelt

De oorzaak wordt vastgesteld waar de kennis is, niet achteraf uit logtekst geraden.

| Gebeurtenis | Oorzaak die je ziet |
|---|---|
| Omschakeling naar de reserve | de andere server verlengde zijn lease niet meer (en hoe lang geleden), of hij stopte netjes, of het is de eerste start |
| Fencing (server stopt zelf met lezen) | geen antwoord van de configuratiedatabase binnen de tijd: verbinding geweigerd, time-out, verbroken, inloggen geweigerd, database start opnieuw |
| Fencing met drie stemmen, zie [databases-dubbel.md](databases-dubbel.md) | minder dan twee van de drie stemmen bereikbaar |
| Lease-verlenging traag | voorbode van fencing: de configuratiedatabase antwoordt traag |
| Historian buffert | waarom de historian-database niet bereikbaar is; daarna duur en aantal gebufferde samples, en wanneer alles is nagestuurd. Waarschuwing bij 50 % en 80 % volle buffer |
| PLC-verbinding weg of terug | geweigerd, time-out, netwerk; bij terugkomst hoe lang hij weg was |
| Scriptfout | type fout, de tekst van de foute regel, wat de run startte (interval of welke tag met welke waarde), template en versie. Een fout die terugkomt wordt per uur geteld |
| Script hangt | op welke regel het script bleef hangen (Python schrijft net voor de time-out waar het is), en dat het uit staat tot de volgende deploy |
| Service gestopt of herstart | foutcode, signaal (crash of kill), geheugen op (OOM), bewust gestopt of herstart, niet geïnstalleerd |
| Schijf, geheugen, CPU, klok | schijf boven 85 % of 95 %, geheugen boven 90 %, CPU langer dan 2 minuten boven 90 %, klok niet gesynchroniseerd (NTP) |

Het voorbeeld van een omschakeling na een crash:

> **plc-1b is nu actief voor pair1** · Oorzaak: plc-1a verlengde zijn lease niet meer,
> 382 ms geleden: gecrasht, vastgelopen, of de configuratiedatabase of het netwerk kwijt.

## Grenswaarden en systeemalarmen

Met **Grenswaarden en alarmen…** op de pagina Systeem stelt een engineer in:

- **Grenzen voor alle VM's:** schijf waarschuwing (85 %) en bijna vol (95 %), geheugen (90 %),
  CPU (90 %, pas na 120 s), en na hoeveel seconden een VM die niets meldt *weg* is (60 s,
  minstens drie rondes van de agent).
- **Andere grenzen per VM,** bijvoorbeeld een lagere schijfgrens voor de historian. Een leeg
  veld neemt de grens voor alle VM's.
- **Welke systeemalarmen er zijn en hun prioriteit** (1 tot 999, net als procesalarmen).

De agents lezen de grenzen elke minuut uit `skipper_monitor`. Zolang niemand iets heeft
opgeslagen, of de database weg is, gelden de grenzen uit `agent.toml` of de laatst gelezen
grenzen. Wijzigingen staan in de audit trail (`system_settings`).

| Systeemalarm | Prioriteit | Wanneer |
|---|---|---|
| VM weg | 200 | De agent meldt drie rondes (of de ingestelde tijd) niets |
| Service draait niet | 300 | Een service die op de VM hoort te draaien draait niet |
| Schijf boven de waarschuwingsgrens / bijna vol | 600 / 300 | Per schijf |
| Geheugen, CPU boven de grens | 600, 700 | CPU pas als het langer duurt dan ingesteld |
| Klok niet gesynchroniseerd | 700 | NTP |
| PostgreSQL antwoordt niet | 300 | Op VM's met een database |
| Verbindingen van de database raken op | 300 | Vanaf 80 % van wat PostgreSQL toestaat, zie [beheer-vm.md](beheer-vm.md#als-het-niet-werkt) |
| MQTT-broker antwoordt niet | 400 | Op de VM met de rol `mqtt` |
| Omschakeling naar de reserve | 400 | Alleen als de actieve server zijn lease niet meer verlengde; niet bij netjes stoppen of de eerste start |
| Server zelf gestopt (fencing) | 200 | Lezen van PLC's of uitvoeren van scripts, met de oorzaak |
| Historian buffert op schijf | 400 | Aan tot alles is weggeschreven |
| Historian is data kwijt | 250 | Buffer op schijf was vol |
| Switch of UPS geeft geen antwoord | 400 | Ook bij een geweigerde login; zie [snmp.md](snmp.md) |
| Poort van een switch weggevallen | 500 | Alleen poorten die aan moeten zijn |
| UPS op de accu / accu bijna leeg | 300 / 200 | Met de lading en de minuten die over zijn |
| Storing in een UPS | 400 | Wat de UPS zelf meldt, zoals een slechte accu of overbelasting |
| Script mislukt | 500 | Exceptie, syntaxfout of vastgelopen script |
| PLC-verbinding weg | 400, eerst uit | Mailen kan ook met het onderwerp *Verbinding met een PLC weg* |

Systeemalarmen staan in de **gewone alarmlijst**, de alarmbanner en de pop-ups van elke
server en schermserver, met gebied *System* en de VM als object (klik erop voor de pagina
Systeem). Ze volgen dezelfde toestanden als procesalarmen:

- een **toestand** (volle schijf, gestopte service, VM weg) is actief zolang hij duurt en wacht
  daarna op accepteren;
- een **moment** (omschakeling, scriptfout, fencing) is meteen voorbij en blijft staan tot
  iemand accepteert; komt het terug voor dat, dan telt het (`2×`). Een script dat steeds faalt
  geeft hoogstens één alarm per uur, zodat de lijst niet volloopt.

Accepteren kan op elke actieve server; het geldt meteen overal. Onderdrukken (shelven) kan
niet: los de oorzaak op of pas de grens aan. Een alarm dat je uitzet komt niet meer, en een
alarm van die soort dat in de lijst staat verdwijnt na accepteren.

**Per mail:** zet in een mailregel (pagina E-mail) het onderwerp *Systeemalarmen* aan. De
prioriteit van de regel telt, de objecten van de regel niet. Omschakelingen en scriptfouten
mailt Skipper al met hun eigen onderwerpen; kies er één van de twee om ze niet dubbel te
krijgen.

**Wie beoordeelt:** één runtime tegelijk zet de alarmen in `mon_alarm`: de houder van de lease
`system-alarms` in `mon_lease` (een actieve server die mails mag sturen, geen standby,
schermserver of simulatie). Valt hij weg, dan neemt binnen 20 seconden een andere het over en
gaat verder bij de laatste melding die hij bekeek. Die runtime mailt ook. Wie het nu is staat
naast de kop *Systeemalarmen*. Wat er met de alarmen gebeurde (in, voorbij, geaccepteerd door
wie) staat onder de lijst en in `mon_alarm_event`.

## Hoe het werkt

- **`skipper-agent`** draait op elke VM (systemd-service `skipper-agent`). Hij leest elke 10
  seconden `/proc` en `systemctl show` voor de services van de rol; CPU en geheugen van een
  service tellen de Python-processen van de script host mee. Instellingen staan in
  `/etc/skipper/agent.toml`, die `skipper-node` schrijft. De agent gebruikt minder dan 1 % van
  een core.
- **De runtime** meldt zijn gebeurtenissen en elke 5 seconden zijn gezondheid
  (`[monitor]` in `runtime.toml`, ook door `skipper-node` geschreven). Zonder `[monitor]`
  komen dezelfde meldingen alleen in de journal.
- **De database `skipper_monitor`** staat op de configuratieserver, maar is een eigen
  database: een script in een foutlus mag de database die bepaalt welke server actief is
  niet vertragen. Ruwe metingen blijven 30 dagen, minuutgemiddelden en meldingen een jaar.
- **Buffer op schijf:** is de database weg, dan wachten de meldingen op schijf
  (`/var/lib/skipper/spool/monitor` en `/var/lib/skipper-agent/spool`, maximaal 200 MB) en
  komen ze daarna alsnog binnen. De melding *waarom* een server stopte gaat dus niet
  verloren als de configuratieserver de oorzaak was.
- In de journal komt elke melding ook, een herhaalde melding hooguit eens per minuut.

## Nog niet

- Bewaartermijnen staan in `agent.toml`, nog niet in de GUI.
- Systeemalarmen staan niet in de alarmhistorie van de alarmpagina en niet in
  `alarm_occurrence`, wel onder de lijst op de pagina Systeem.
- Na het wisselen van de server die beoordeelt kan een open systeemalarm nog één keer gemaild
  worden.
- De tekst van een scriptfout (de Python-melding) blijft Engelstalig.
- Een service herstarten of een script weer aanzetten vanaf de pagina.
- De samenvatting per runtime op de tegel is nog Engelstalig.
