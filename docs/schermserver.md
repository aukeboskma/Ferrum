# Schermserver: alle PLC-servers op één scherm

Een schermserver leest zelf geen PLC's. Hij haalt de waarden en alarmen op bij de actieve server
van elk paar en toont alles samen: beelden, alarmlijst, trends en engineering. Operators openen
alleen nog de schermserver.

```text
   PLC's ── plc-1a / plc-1b ──┐
   PLC's ── plc-2a / plc-2b ──┼── scherm-1 ── browsers
   PLC's ── plc-3a / plc-3b ──┘
```

Er hoeft niets ingesteld te worden om de servers te vinden. Elke PLC-server zet zijn adres,
certificaat en een geheim in de configuratiedatabase, en de schermserver leest die daar. Wie de
configuratiedatabase kan lezen, kan dus ook bedienen. Houd die afgeschermd.

## Installeren

Met [skipper-fleet](beheer-vm.md):

```bash
sudo skipper-fleet add scherm-1 scherm 192.168.1.67
sudo skipper-fleet apply
```

Zonder skipper-fleet: gebruik de `runtime.toml` van een PLC-server, haal `[redundancy]` weg en maak
van `[config_db]`:

```toml
[config_db]
conn = "..."
node = "scherm-1"
screen = true
```

Zet daarna de schermen op de PLC-servers uit, zie [hieronder](#alleen-status-op-de-plc-servers).

Je kunt meer schermservers naast elkaar zetten. Valt er een uit of loopt er een vast, dan gaat de
[Windows-client](workstations.md#two-servers) vanzelf naar de andere en blijf je ingelogd. In een
gewone browser open je zelf de andere en log je daar in.

Ontwikkelen gaat op de schermserver, tenzij je er een aparte [ontwikkelserver](ontwikkelserver.md) voor
hebt.

De schermserver moet bij poort 8443 van de PLC-servers kunnen. Kloppen de adressen niet die de
database ziet, bijvoorbeeld door NAT, zet dan op de PLC-server bij `[api]`:
`url = "https://192.168.1.64:8443"`.

## Bedienen

Een opdracht of bevestiging gaat naar de actieve server van het paar waar de tag bij hoort. Die
voert hem uit. Rechten, bevestiging en de audit trail regelt de schermserver, want daar is de
gebruiker ingelogd.

Komt er geen antwoord, dan meldt het scherm dat je moet controleren of de opdracht is uitgevoerd.
Hij wordt nooit vanzelf herhaald.

## Alleen status op de PLC-servers

Zodra er een schermserver is, heeft een PLC-server nog maar één pagina: *Status van deze server*. Wie
zijn adres opent, komt daar altijd uit, ook een engineer. Bedienen, analyse en ontwikkelen kan er niet.
Is er geen schermserver, dan houdt de PLC-server gewoon zijn eigen schermen.

![Status van deze server](images/server-status.png)

- **Deze server:** actief of stand-by, hoe lang hij draait, versie, en of hij de historiedatabase bereikt.
- **PLC-verbindingen:** verbonden of niet, de laatste goede scan en de foutmelding.
- **Datapunten:** waarde, status en tijd, met zoeken en een filter op wat geen goede waarde heeft. Een
  gebruiker ziet alleen de gebieden van zijn rol. Een stand-by server heeft geen waarden.
- **Log van deze machine:** alleen voor engineers. Het komt uit de monitoringdatabase, net als op *Logs*.
  Antwoordt die niet, gebruik dan op de VM zelf `journalctl -u skipper-runtime`.

De pagina verandert niets. Inloggen gaat met dezelfde accounts als op de schermserver.

Met skipper-fleet gebeurt dit vanzelf bij `sudo skipper-fleet update`. Geef na het toevoegen of
weghalen van een schermserver `sudo skipper-fleet apply` (alle VM's, dus zonder naam erachter). De paren
schakelen daarbij één keer om.

Zonder skipper-fleet zet je op elke PLC-server bij `[api]`:

```toml
screens = ["https://192.168.1.67:8443"]   # alle schermservers; de pagina verwijst ernaar
```

- **Ook dicht:** de rest van de API, ook met naam en wachtwoord bij elk verzoek. Laat eigen scripts en
  koppelingen naar de schermserver gaan.
- **Blijft open:** de verbinding met de schermservers en de scriptservers.
- **Windows-client:** vindt alleen nog de schermserver. Staat er een PLC-server in de instellingen,
  dan zegt de client dat je het adres van de schermserver moet invullen.

Er is geen achterdeur: werkt de enige schermserver niet, dan kan niemand bedienen. Moet dat altijd
kunnen, zet dan een tweede schermserver neer.

## Als er iets uitvalt

| Wat | Wat je ziet |
|---|---|
| De actieve server van een paar | Ongeveer 3 seconden slechte waarden, daarna neemt de reserve het over |
| Beide servers van een paar | Een rode balk op elk scherm. De waarden van dat paar zijn slecht, de alarmen blijven staan zoals ze het laatst bekend waren |
| De schermserver | De PLC-servers lezen, bewaken en loggen gewoon door. Bedienen kan alleen via een andere schermserver |
| De configuratiedatabase | De schermserver houdt zijn verbindingen, maar de PLC-servers stoppen met lezen |

## Wat nog niet kan

- Verhuist een PLC naar een ander paar, dan zijn zijn alarmen op het scherm een halve seconde weg.
