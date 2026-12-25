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
- **Wijzigen:** check een object, template of PLC eerst uit. Zie [Uitchecken](#uitchecken).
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

## Uitchecken

Een object, template of PLC opent alleen-lezen. Pas als je het hebt uitgecheckt, kun je het
wijzigen, en een ander kan dat dan niet. Zo werkt er maar één persoon tegelijk aan.

De knoppen staan bovenin de editor en onder de rechtermuisknop in de boom. Daar werken ze ook
voor meer geselecteerde objecten tegelijk.

| Knop | Wat |
|---|---|
| **Uitchecken** | Alleen jij kunt het object nu wijzigen. Je krijgt meteen de nieuwste versie te zien |
| **Inchecken** | Slaat op wat nog open staat en geeft het object terug |
| **Uitchecken ongedaan maken** | Het object wordt weer zoals het was bij het uitchecken. Heb je intussen iets opgeslagen, dan komt de oude inhoud terug als nieuwe versie |
| **Uitchecken overnemen** | Voor als een collega vergeten is in te checken. Wat die nog niet had opgeslagen, gaat verloren |

In de boom staat ✎ bij wat je zelf hebt uitgecheckt, en 🔒 met de naam bij wat een ander heeft.

- **Opslaan** geeft een nieuwe versie; het object blijft uitgecheckt. Collega's kunnen die versie
  al zien en deployen.
- **Een tabblad sluiten** checkt het object in. Sluit je de hele browser, dan blijft het
  uitgecheckt.
- **Een nieuw object** is na de eerste keer opslaan door jou uitgecheckt.
- **Importeren, verwijderen, de IO-lijst en het programma `skipper`** vragen geen uitchecken, maar
  weigeren alles zodra een ander een van de objecten heeft uitgecheckt.
- **Een gewijzigde template** geeft ook objecten een nieuwe versie die een ander heeft uitgecheckt.
  Hun eigen instellingen veranderen daar niet door.
- **Visualisaties** kun je nog niet uitchecken.

Het gaat om de naam waarmee je bent ingelogd. Delen twee mensen een account, dan houdt Skipper ze
niet uit elkaar. Alles komt in de audit trail; wie wat heeft uitgecheckt, staat in de tabel
`object_checkout`.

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

Het werkt ook vanaf een [schermserver](schermserver.md) of [ontwikkelserver](ontwikkelserver.md) en met meer PLC-servers. Een server waarvoor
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
