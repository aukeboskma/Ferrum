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
- **Deployen:** rechtermuisknop op een object, of op meer geselecteerde objecten, en dan
  *Deploy*. Zie [Deployen en undeployen](#deployen-en-undeployen).
- **Exporteren en importeren:** wat je selecteert (ook een hele map) wordt één JSON-bestand.
  Bij importeren kies je per regel of hij meegaat; een visualisatie kan een andere naam
  krijgen. Er gaat niets draaien door te importeren.
- **Alle objecten:** de lijsten met bulk-import uit CSV of een Galaxy-dump.
- **IO-lijst:** alle PLC-adressen met een tagnaam, zie [io-list.md](io-list.md).

De stip voor een object: groen draait, oranje heeft een nieuwere versie dan wat er draait,
open draait niet, rood is verwijderd en stopt met *Undeploy* of *Alles deployen*. Bij een
visualisatie gaat het om vrijgeven aan de operators.

Een object dat onder een ander zit en met diens naam begint, toont ook zijn korte naam:
`TA100100_CIP [CIP]`.

## Deployen en undeployen

Opslaan verandert nog niets aan wat er draait. Dat doet een deploy.

| Knop | Wat |
|---|---|
| **Deploy** | Alleen wat je hebt geselecteerd: objecten, templates of PLC's |
| **Undeploy** | Stopt wat je hebt geselecteerd. Er zijn geen waarden, logging en alarmen meer. De instellingen en de historie blijven bewaard |
| **Alles deployen** | Overzicht van alles wat nog niet draait, om het in één keer te deployen. Start ook wat je met Undeploy had gestopt |

*Deploy* en *Undeploy* staan ook onder de rechtermuisknop. Je ziet eerst wat er gaat gebeuren en
bevestigt dat. Wijzigt iemand intussen iets, dan gebeurt er niets en zie je de nieuwe lijst.

Soms gaat er meer mee dan je koos. Dat staat in de lijst met *gaat mee*:

- het object waar het onder zit, en de PLC, als die nog niet draaien;
- een gewijzigde template, met alle draaiende objecten van die template. Er draait altijd maar
  één versie van een template;
- wat eronder zit. Bij een deploy kun je dat uitzetten, bij een undeploy niet.

Een PLC waarvan je de instellingen hebt gewijzigd, gaat alleen mee als je hem zelf kiest. Een PLC
stoppen kan pas als geen enkel draaiend object hem nog gebruikt. Een object dat je hebt verwijderd
en dat nog draait, staat bij *Deployment* onder *Verwijderd, draait nog*; daar kun je het stoppen.

Het werkt ook vanaf een [schermserver](schermserver.md) en met meer PLC-servers. Een server waarvoor
niets verandert, leest gewoon door. Een server waarvoor wel iets verandert, maakt de verbinding met
al zijn PLC's kort opnieuw, net als bij *Alles deployen*. Een andere verdeling van PLC's over de
servers gaat alleen mee met *Alles deployen*. Elke deploy en undeploy staat in de audit trail.

## Visualisaties bij een template

Een faceplate, beeld of symbool kan bij een template horen. Je ziet ze op het tabblad
*Visualisaties* van de template en van elk object, en onder de template in de boom.
Afgeleide templates erven ze mee.

- **Faceplate:** klikken op een object opent de faceplate van zijn template. Heeft die er geen,
  dan die van de template erboven. Een eigen faceplate gaat voor een standaard faceplate.
- **Variant maken:** een eigen kopie voor deze template, die je daarna aanpast. De template
  waarvan je erft, verandert niet.
- **Beeld:** schrijf `{me}` voor het object, bijvoorbeeld `{me}.Level` of `{me}_CIP`. Een knop
  met de actie *popup* opent het beeld voor het object dat je bij de knop invult. Zo heb je
  één beeld voor alle tanks. Operators zien zo'n beeld niet los in hun lijst.
- **Symbool:** objecten van de template krijgen dit symbool als je ze op een beeld sleept.

Bij hernoemen en verwijderen zie je waar een visualisatie wordt gebruikt. De versies van een
verwijderde visualisatie blijven bewaard in de tabel `hmi_removed`.

## Bestandsformaat

```json
{ "skipper": "export", "format": 1,
  "templates": [], "instances": [], "devices": [],
  "visuals": [ { "kind": "display", "name": "Hoofdmenu", "version": "1.0.0", "doc": {} } ] }
```

Mappen staan niet in het bestand.
