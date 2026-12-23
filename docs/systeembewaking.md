# Systeembewaking

Op de pagina **Systeem** (`/system`, link bij Engineering en Diagnose) zie je hoe alle
servers ervoor staan en **wat er gebeurde, en waarom**. Elke omschakeling, elke periode van
bufferen, elke verbroken PLC-verbinding, elke scriptfout en elke gestopte service staat er
met de oorzaak in gewone taal. Je hoeft daarvoor niet in logbestanden te zoeken of op een
server in te loggen.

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
  per database en replicatie.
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

- Grenzen (85 %, 95 %, ...) en bewaartermijnen staan nu in `agent.toml`, nog niet in de GUI.
- Systeemalarmen in de alarmlijst en meldingen per e-mail.
- Een service herstarten of een script weer aanzetten vanaf de pagina.
- De samenvatting per runtime op de tegel is nog Engelstalig.
