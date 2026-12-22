# De ontwikkelomgeving (`/ide`)

Alles wat je bouwt, op één scherm. Je hebt de rol *engineer* nodig en een
configuratiedatabase (`[config_db]`). De naam van de [omgeving](omgevingen.md) waarin je
werkt, staat bovenaan.

| Plek | Wat |
|---|---|
| Linksboven | **Templates** en **Visualisaties** (beelden, faceplates, symbolen), in eigen mappen |
| Linksonder | De objecten: **Model** (wat zit waarin), **Deployment** (op welke PLC, wat draait) en **Afgeleiden** (welke template, welke afgeleiden en objecten) |
| Midden | Wat je opent, als tabbladen. Een ● betekent: nog niet opgeslagen |

## Werken

- **Openen:** dubbelklik, of Enter. De rechtermuisknop toont wat je met iets kunt.
- **Mappen:** maak een map met 📁+ en sleep templates of visualisaties erin. Met Ctrl of
  Shift kies je er meer. Een map verwijderen laat de inhoud bestaan. Een andere map geeft
  geen nieuwe versie.
- **Nieuw object:** sleep een template naar een object in het model; het komt daaronder.
- **Variatie op een template:** rechtermuisknop, *Afgeleide van …*. De afgeleide erft alles.
- **Dupliceren:** voor templates, objecten, PLC's en visualisaties. Een kopie van een
  faceplate hoort nog bij geen template.
- **Opslaan:** per tabblad, ook met Ctrl+S (bij visualisaties opent dat het opslagvenster).
- **Exporteren en importeren:** wat je selecteert (ook een hele map) wordt één JSON-bestand.
  Bij importeren kies je per regel of hij meegaat; een visualisatie kan een andere naam
  krijgen. Er gaat niets draaien door te importeren.
- **Alle objecten:** de lijsten met bulk-import uit CSV of een Galaxy-dump.

De stip voor een object: groen draait, oranje heeft een nieuwere versie dan wat er draait,
open draait nog niet, rood is verwijderd en stopt bij de volgende deploy. Bij een
visualisatie gaat het om vrijgeven aan de operators.

Een object dat onder een ander zit en met diens naam begint, toont ook zijn korte naam:
`TA100100_CIP [CIP]`.

## Bestandsformaat

```json
{ "ferrum": "export", "format": 1,
  "templates": [], "instances": [], "devices": [],
  "visuals": [ { "kind": "display", "name": "Hoofdmenu", "version": "1.0.0", "doc": {} } ] }
```

Mappen staan niet in het bestand.
