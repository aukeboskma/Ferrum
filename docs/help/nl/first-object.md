# Je eerste object
<!-- screens: /ide /eng /io -->

Deze pagina brengt je van een PLC-adres naar een waarde op het scherm. Je hebt de rol *engineer* nodig.
Probeer het eerst in een [simulatie](servers-and-environments.md).

## Hoe het in elkaar zit

| Woord | Betekenis | Voorbeeld |
|---|---|---|
| PLC | waar de waarden vandaan komen | `PLC1` |
| Template | wat elk object van een soort heeft | `Tank`, met een niveau en een temperatuur |
| Object | één echt ding, gemaakt van een template | `TA100100` |
| Attribuut | één waarde daarvan | `Level` |
| Tag | object en attribuut samen | `TA100100.Level` |

Je beschrijft een tank één keer, in de template. Honderd tanks zijn dan honderd objecten. Een wijziging
in de template geldt voor allemaal.

## Stap voor stap

Open *Objecten en beelden* (`/ide`) in de werkruimte *Ontwikkelen*. Staat die werkruimte niet in de
lijst? Dan is er een aparte server voor ontwikkelen: open het adres daarvan.

1. **De PLC.** Kies **+ Nieuw ▾** en dan *Nieuwe PLC*. Vul het IP-adres in en het rack en slot: meestal
   0 / 2 voor een S7-300 en 0 / 3 voor een S7-400. Andere apparaten: zie
   [Verbindingen](connections.md).
2. **De template.** Kies **+ Nieuw ▾** en dan *Nieuwe template*, en voeg attributen toe met
   **+ Attribuut**. Vul het type en het PLC-adres in. Met een patroon zoals `DB{db}.DBD{base+4}` past
   één template bij alle tanks.
3. **Loggen en alarmen.** Zet **Log** aan om de historie te bewaren. De *deadband* laat kleine
   wijzigingen weg. Bij **Alarmen** voeg je grenzen toe.
4. **Het object.** Sleep de template naar het model linksonder. Geef een naam, kies de PLC en vul de
   parameters in, zoals `db` en `base`.
5. **Opslaan** (Ctrl+S). In de fabriek verandert er nog niets.
6. **Deployen.** Klik met de rechtermuisknop op het object en kies **Deploy**. Skipper laat zien wat er
   gaat gebeuren. Vanaf dan leest hij de waarden.

De stip voor een object laat zien hoe het ervoor staat:

| Stip | Betekenis |
|---|---|
| groen | draait zoals je het hebt opgeslagen |
| oranje | gewijzigd sinds de laatste deploy |
| open | draait niet |
| rood | verwijderd, maar draait nog |

## Uitchecken

Een object opent alleen-lezen. Klik op **Uitchecken** om het te wijzigen; collega's kunnen dat dan niet.
**Inchecken** slaat het op en geeft het terug. Een 🔒 met een naam betekent dat een collega het heeft.

## Alle adressen in één lijst

De *IO-lijst* (`/io`) bevat elk PLC-adres onder een tagnaam. Je kunt plakken vanuit Excel, of een
symbooltabel van STEP 7 met de bronnen importeren. Een attribuut verwijst dan naar de naam
(`@TA100100.Level`), zodat je een adres maar op één plek hoeft te wijzigen.

![IO-lijst](../../images/io-list.png)

## Veel objecten tegelijk

- **Importeren** leest een bestand dat met **Exporteren** is gemaakt.
- **Alle objecten** heeft de bulk-import uit CSV of uit AVEVA System Platform.

Meer: [De ontwikkelomgeving](../../ontwikkelomgeving.md) · [IO-lijst](../../io-list.md) (Engels) ·
[Import uit System Platform](../../aveva-import.md) (Engels) · [Versies](../../versioning.md) (Engels).
