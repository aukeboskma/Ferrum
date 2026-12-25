# Ontwikkelserver: ontwikkelen los van de operators

Een ontwikkelserver is de machine waarop engineers werken: objecten, templates, beelden, I/O-lijst,
berekende waarden, pakketten en deployen. Zodra hij draait, kan dat op de schermservers niet meer. Een
zware import of een paar mensen die tegelijk ontwikkelen, vertragen de operators dan niet.

```text
   operators ── scherm-1, scherm-2 ──┐
                                     ├── conf-1 (hier staat alles in)
   engineers ── ide-1 ───────────────┘
```

`conf-1` bewaart alleen wat je maakt. Het rekenwerk van het ontwikkelen doet `ide-1`.

## Installeren

Met [skipper-fleet](beheer-vm.md), op de beheer-VM:

```bash
sudo skipper-fleet create 192.168.1.10 ide-1    # het adres van je Proxmox-server
sudo skipper-fleet apply
```

Daarna open je `https://<adres van ide-1>:8443/ide`. Je logt in met hetzelfde account.

- Er is één ontwikkelserver. Meer mensen werken er tegelijk op; met
  [uitchecken](ontwikkelomgeving.md) zitten ze elkaar niet in de weg.
- Hij hoort bij een [schermserver](schermserver.md). Is er geen schermserver, dan ontwikkel je op de
  PLC-server zelf.
- De schermservers sluiten het ontwikkelen pas als `ide-1` is ingericht en werkt.

## Wat waar zit

| Werkruimte | Schermserver | Ontwikkelserver |
|---|---|---|
| Bediening, Analyse, Recepten | ja | ja, om je werk te bekijken en te testen |
| Ontwikkelen | nee | ja |
| Beheer | ja, zonder *PLC's per serverpaar* | ja |
| Nieuwe [omgevingen](omgevingen.md) en simulaties | nee | ja |

- **Beheer** staat op allebei: gebruikers, rechten, logs en omschakelen moeten ook kunnen als `ide-1`
  uit staat. *PLC's per serverpaar* hoort bij het deployen en zit alleen op de ontwikkelserver.
- **Pakketten** testen en goedkeuren doe je ook op de ontwikkelserver, met het recht dat je daarvoor al had.
- **Oude links** naar bijvoorbeeld `/ide` op een schermserver gaan vanzelf naar de ontwikkelserver.
- **De API** voor ontwikkelen is op de schermserver ook dicht, ook voor een engineer en met naam en
  wachtwoord bij elk verzoek. Laat eigen scripts, zoals `load-displays.sh`, naar `ide-1` gaan.
- **De Windows-client** vindt de ontwikkelserver niet vanzelf: die is niet voor operators.

## Extra omgevingen verhuizen mee

Stond er al een simulatie op een schermserver, dan zet `sudo skipper-fleet apply` die over naar `ide-1`.
De databases blijven waar ze zijn. De schermserver is daarbij ongeveer een halve minuut weg. Is de poort
op `ide-1` al bezet, dan krijgt de omgeving de volgende vrije.

## Als hij uitvalt

Operators merken er niets van en alles wat gedeployd is draait door. Alleen ontwikkelen en de extra
omgevingen staan stil. Duurt het lang, haal hem dan uit de lijst. De schermservers doen het ontwikkelen
dan weer zelf:

```bash
sudo skipper-fleet remove ide-1
sudo skipper-fleet apply
```

De extra omgevingen gaan dan niet mee terug: hun lijst staat op `ide-1`, de databases op `conf-1` en
`hist-1`.

## Zonder skipper-fleet

De ontwikkelserver is een gewone schermserver. Zet daar bij `[api]`:

```toml
discovery = false    # Windows-clients gaan hier niet vanzelf heen
```

En op elke schermserver bij `[api]`:

```toml
engineering = "https://192.168.1.68:8443"
```
