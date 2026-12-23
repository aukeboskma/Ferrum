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

Je kunt meer schermservers naast elkaar zetten. Valt er een uit, open dan de andere.

De schermserver moet bij poort 8443 van de PLC-servers kunnen. Kloppen de adressen niet die de
database ziet, bijvoorbeeld door NAT, zet dan op de PLC-server bij `[api]`:
`url = "https://192.168.1.64:8443"`.

## Bedienen

Een opdracht of bevestiging gaat naar de actieve server van het paar waar de tag bij hoort. Die
voert hem uit. Rechten, bevestiging en de audit trail regelt de schermserver, want daar is de
gebruiker ingelogd.

Komt er geen antwoord, dan meldt het scherm dat je moet controleren of de opdracht is uitgevoerd.
Hij wordt nooit vanzelf herhaald.

## Als er iets uitvalt

| Wat | Wat je ziet |
|---|---|
| De actieve server van een paar | Ongeveer 3 seconden slechte waarden, daarna neemt de reserve het over |
| Beide servers van een paar | Een rode balk op elk scherm. De waarden van dat paar zijn slecht, de alarmen blijven staan zoals ze het laatst bekend waren |
| De schermserver | De PLC-servers lezen, bewaken en loggen gewoon door. Hun eigen scherm werkt ook nog |
| De configuratiedatabase | De schermserver houdt zijn verbindingen, maar de PLC-servers stoppen met lezen |

## Wat nog niet kan

- De pagina *Parameterback-ups* werkt alleen op de PLC-servers zelf, want elk paar bewaart de
  back-up van zijn eigen PLC's.
- Verhuist een PLC naar een ander paar, dan zijn zijn alarmen op het scherm een halve seconde weg.
