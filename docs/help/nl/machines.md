# De machines

Skipper draait op virtuele machines (VM's) met elk één taak. Aan het begin van de naam zie je welke:
`plc-1a` leest PLC's, `hmi-1` toont de schermen. Je hebt ze niet allemaal nodig: zie
[Welke heb je nodig?](#welke-heb-je-nodig)

## Hoe data loopt

![De machines en de data ertussen](../../images/machines-data.nl.svg)

- **Van de fabriek naar het scherm:** een PLC-server leest de waarde, een schermserver haalt die daar op
  en stuurt hem naar de browser of de Windows-client.
- **Van een knop naar de PLC:** de schermserver controleert je rechten en schrijft de audit trail. De
  actieve PLC-server van het juiste paar schrijft daarna naar de PLC.
- **Naar de historie:** de PLC-servers slaan waarden, alarmen en batches op in `hist`. Is die weg, dan
  bewaren ze alles op hun eigen schijf en sturen ze het later na.
- **Van ontwikkelen naar de fabriek:** wat een engineer maakt, staat in `conf`. Na een deploy werken de
  PLC-servers ermee.

Het verkeer tussen de machines is versleuteld. Het verkeer met de PLC's over S7 niet, want dat kan het
protocol niet: houd dat in een eigen netwerk.

## Alle soorten machines

| Naam | Taak | Nodig? | Hoeveel | Als hij uitvalt |
|---|---|---|---|---|
| `plc-1a`, `plc-1b` | PLC's lezen en schrijven, alarmen, batches, e-mail | Ja; de reserve `b` is optioneel | Eén of meer servers of paren | De reserve neemt het binnen seconden over |
| `conf-1` | Configuratie, gebruikers, audit trail, bewaking | Ja | 1, of 2 met een kopie | Zonder kopie stoppen alle PLC-servers met lezen |
| `hist-1` | Waarden, alarmen en batches | Ja | 1, of 2 met een kopie | Lezen gaat door; even geen trends |
| `witness-1` | Derde stem: welke server is actief | Alleen als databases een kopie hebben | 1 | Niets, zolang de andere twee stemmen draaien |
| `hmi-1` | Alle schermen voor operators | Optioneel bij één paar PLC-servers, dat dan zelf de schermen toont; nodig bij meer | 1 of meer | De Windows-client gaat naar de andere |
| `ide-1` | Ontwikkelen | Optioneel; zonder ontwikkel je op `hmi-1` | 1 | Operators merken niets; even niet ontwikkelen |
| `script-1a`, `script-1b` | Scripts, los van het lezen van PLC's | Optioneel; zonder draaien scripts op de PLC-servers | 1 server of paar | De reserve neemt het over, met het geheugen van de scripts |
| `mqtt-1` | Broker voor sensoren, camera's en andere systemen | Optioneel | 1 | Alleen waarden via MQTT worden slecht |
| `dwh-1` | Datawarehouse voor rapporten over lange perioden | Optioneel | 1 | Rapporten wachten |
| `manage-1` | Richt alle andere in, werkt ze bij en maakt back-ups | Ja, om te installeren en bij te werken | 1 | Alles draait door; even niet bijwerken |
| `update-1` | Geeft updates door als de VM's geen internet hebben | Alleen als de VM's geen internet hebben | 1 | Alles draait door; even niet bijwerken |
| `plc-sim` | Nagebootste PLC's voor de [demofabriek](demo-plant.md) | Alleen voor de demo, nooit in een echte fabriek | 1 | De demo staat stil |
| `db-1` | `conf` en `hist` samen, voor een kleine test | Alleen voor een kleine test, in plaats van `conf` en `hist` | 1, of 2 met een kopie | Zoals bij `conf-1` |

Een installatie van voor deze namen houdt de oude: daar heet `manage-1` nog `beheer-1`, `hmi-1` nog
`scherm-1` en `witness-1` nog `stem-1`. Ze doen hetzelfde.

## Hoe je ze beheert

![Eén beheer-VM voor alle andere](../../images/machines-manage.nl.svg)

| Wat je wilt doen | Waar |
|---|---|
| Een VM maken, Skipper of Ubuntu bijwerken, een back-up maken, de belasting van Proxmox zien | Beheerpagina van `manage-1`, of daar `sudo skipper-fleet` |
| Een back-up van `manage-1` en `hist-1` | Proxmox, *Datacenter > Backup* |
| Zien of alles draait, en zo nee waarom niet | *Systeem* (`/system`) en *Logs* (`/logs`) |
| Omschakelen naar de reserve | *Dashboard* (`/dashboard`), of de beheerpagina |
| Gebruikers, rechten en e-mail | Werkruimte *Beheer* |
| Objecten, beelden, scripts en deployen | `ide-1`; zonder die VM op `hmi-1` |
| Welk paar welke PLC leest | *PLC's per serverpaar* (`/nodes`), op `ide-1` |
| Wat elke monitor toont, en updates van de Windows-client | *Werkplekken* (`/stations`) |

Een paar wordt één server tegelijk bijgewerkt: eerst de reserve, dan een controle, dan omschakelen, dan
de andere. De fabriek draait door.

## Welke heb je nodig?

| Situatie | Machines |
|---|---|
| Uitproberen | `manage-1`, `db-1`, `plc-1a`, `plc-sim` |
| Een fabriek met weinig PLC's | `manage-1`, `conf-1`, `hist-1`, `plc-1a`, `plc-1b`, `hmi-1` |
| Elke server mag uitvallen | Die hierboven, met `conf-1a`/`b`, `hist-1a`/`b`, `witness-1` en een tweede `hmi`, op drie fysieke servers |
| Veel PLC's, engineers en rapporten | Ook paren `plc-2a`/`b` enzovoort, `script-1a`/`b`, `ide-1` en `dwh-1` |

Zet de `a` en de `b` van een paar nooit op dezelfde fysieke server.

Meer: [Elke VM en hoe je hem installeert](../../beheer-vm.md) · [De beheerpagina](../../beheer-pagina.md) ·
[Databases met een kopie](../../databases-dubbel.md) · [Schermserver](../../schermserver.md) ·
[Ontwikkelserver](../../ontwikkelserver.md) · [Scriptserver](../../scriptserver.md) ·
[MQTT-broker](../../mqtt-broker.md) · [Updateserver](../../updateserver.md).
