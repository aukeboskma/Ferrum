# Procesbeelden: documentformaat

Procesbeelden, symbolen en faceplates zijn JSON-documenten in de configuratiedatabase
(tabel `hmi_doc`, één rij per versie; `hmi_release` bevat de versie die operators zien).
Normaal bewerk je ze in `/hmi/edit`; dit document beschrijft het formaat voor wie ze met
een script wil maken (bijvoorbeeld uit DEXPI) via `POST /api/hmi/save`.

De server controleert alleen wat de schermen nodig hebben (unieke `id`'s, elk element op
een bestaande laag, bekende typen, afmetingen, ingesloten afbeeldingen, max. 8 MB). Extra
velden blijven bewaard, zodat het formaat kan groeien zonder migratie.

## Kleuren

Een kleur is de naam van een themakleur, zoals `@active` of `@fault`, of een vaste kleur
(`#5cb85c`). Gebruik themakleuren: dezelfde toestand heeft dan overal dezelfde kleur, en een
wijziging van het thema zie je meteen op alle beelden. De namen staan in
[theme-colours.md](theme-colours.md) (Engels).

## Versies

Opslaan maakt een nieuwe versie. De stap volgt uit de `id`'s in het document:

| Wijziging                                   | Stap  |
|---------------------------------------------|-------|
| Laag, element, vorm of bediening verwijderd | MAJOR |
| Iets toegevoegd                             | MINOR |
| Alleen verplaatst of anders ingesteld       | PATCH |

Meerdere beelden samen testen, laten goedkeuren en in één keer aan operators geven kan met een
pakket, zie [packages.md](packages.md) (Engels).

## Procesbeeld (`kind = display`)

```json
{
  "title": "Ontvangst rauwe melk", "width": 1920, "height": 1080, "background": "@background",
  "layers": [
    { "id": "pid",  "name": "P&ID", "visible": true, "operator": true },
    { "id": "eq",   "name": "Tanks, lijnen en machines" },
    { "id": "val",  "name": "Waarden" },
    { "id": "tags", "name": "Tagnamen", "locked": false }
  ],
  "elements": [
    { "id": "e1", "type": "symbol", "layer": "eq", "symbol": "Klep", "object": "XV101",
      "x": 200, "y": 547, "w": 60, "h": 26, "rot": 90, "manualAttr": "Hand",
      "label": { "text": "{object}", "pos": "above", "size": 13, "layer": "tags" } },
    { "id": "e2", "type": "value", "layer": "val", "tag": "T101.Temp", "x": 760, "y": 436,
      "w": 110, "h": 26, "format": "{value} {unit}", "decimals": 1 },
    { "id": "e3", "type": "line", "layer": "eq", "points": [[60, 560], [200, 560]],
      "stroke": "@product", "sw": 5, "pipe": true, "flowTag": "P101.Draait" }
  ]
}
```

Lagen worden in volgorde getekend (eerste = onderop). `visible` = standaard zichtbaar,
`operator` = operator mag de laag aan/uit zetten, `locked` = vergrendeld in de editor.

| Type      | Velden (naast `id`, `type`, `layer`, `x`, `y`, `w`, `h`, `rot`, `flip`, `visibleWhen`) |
|-----------|-------------------------------------------------------------------------|
| `rect`, `ellipse` | `fill`, `stroke`, `sw`, `rx`, `dash`                            |
| `line`    | `points`, `stroke`, `sw`, `dash`, `closed`, `fill`, `pipe`, `medium`, `flowTag`, `flowValue`, `flowColor` |
| `text`    | `text`, `size`, `color`, `anchor`, `bold`, `object` (voor `{object}`, `{description}`) |
| `image`   | `href` (alleen `data:image/png|jpeg|svg+xml;base64,…`), `opacity`, `keepAspect` |
| `symbol`  | `symbol`, `object`, `faceplate`, `label`, `manualAttr`, `manualValue`, `attrMap`, `menu` |
| `value`   | `tag`, `format`, `text`, `decimals`, `unit`, `onText`, `offText`, `map`, `size`, `align`, `color`, `bg`, `box`, `bold`, `label` |
| `bar`     | `tag`, `min`, `max`, `orient`, `fill`, `bg`                             |
| `alarm_line`, `alarm_list`, `alarm_areas` | `object`, `size` en per soort eigen instellingen; zie [alarms.md](alarms.md#on-your-own-displays) |
| `trend`   | `object`, `tags`, `step`, `span_s`, `live`; zie [trend-in-beelden.md](trend-in-beelden.md) |
| `button`  | `text`, `action` (`{type: display, target}`, `{type: faceplate, object}`, `{type: write, tag, value, confirm}`) |
| `card`    | `object`, `title`, `size`, `rowH`, `faceplate`, `statusAttr`, `statusMap`, `level`, `headValue`, `rows`, `bg` |

Een **objectkaart** (`card`) toont een object als blok, voor tankoverzichten: een statusvierkantje (kleur uit `statusMap`: lijst `{ value, text, color }`
op `statusAttr`; niet genoemde waarden blijven grijs), de titel, optioneel een
niveaubalk (`level`: `attr`, `min`, `max`, `fill`), een waarde in de kop (`headValue`:
`attr`, `unit`, `decimals`) en rijen (`rows`: `label`, `attr`, `unit`, `decimals`, `map`,
`steptext`, `split`, `align`). Klikken opent de faceplate, rechts klikken het menu.

Een waarde of kaartrij met `steptext: true` toont `nummer - staptekst` uit de
staptekstcatalogus (scope: object, dan template, dan `*`).

### Animaties

Elk element kan een lijst `anim` hebben. Een waarde komt uit `tag` (volledige tag) of
`attr` (attribuut van het `object` van het element); voorwaarden (`when`) zijn zoals
hierboven. Animaties werken alleen in het operatorbeeld en in *Voorbeeld*.

| Type       | Velden | Effect |
|------------|--------|--------|
| `color`    | `target` (`fill`, `stroke`, `color`), `rules`: `{ when, color }`, `else` | kleur van de eerste regel die klopt |
| `gradient` | `target`, `tag`/`attr`, `min`, `max`, `from`, `to` | kleur tussen twee kleuren naar waarde |
| `blink`    | `when`, `fast` | knipperen zolang de voorwaarde klopt |
| `fillpct`  | `tag`/`attr`, `min`, `max`, `dir` (`up`, `down`, `left`, `right`), `color` | vorm deels vullen (rechthoek, ellips, gesloten lijn, knop) |
| `move`     | `tag`/`attr`, `min`, `max`, `dx`, `dy` | verschuiven: 0 bij min, (`dx`, `dy`) bij max |
| `rotate`   | `tag`/`attr`, `min`, `max`, `from`, `to` | draaien om het midden, hoek in graden |
| `tooltip`  | `text`, `tag`/`attr`, `decimals` | tekst bij aanwijzen; `{value}`, `{object}`, `{description}` |
| `enable`   | `when` | klikken en menu alleen zolang de voorwaarde klopt |

In de editor staan ze onder *Animaties* in het eigenschappenpaneel; kleurregels typ je
als `Draait == true: @active`, één per regel.

### Tijdkiezer en alarmhistorie

Met de **tijdkiezer** (gereedschap *Tijdkiezer*) kies je op een beeld een periode: knoppen
zoals 1 u, 8 u, 24 u en 7 d, een eigen van–tot, ◀ ▶ voor de vorige of volgende periode en
**Nu** om met de klok mee te lopen. Andere elementen op hetzelfde beeld volgen die periode:

- **Alarmhistorie** (gereedschap *Alarmhistorie*): alle alarmen van die periode met
  prioriteit, object, melding, tijden van komen, accepteren en gaan, en wie accepteerde.
  Met *Object* alleen dat object en alles eronder. Zonder tijdkiezer toont de lijst de
  laatste 24 uur (of de periode bij *Periode zonder tijdkiezer*).
- **Trends** met *Volg de tijdkiezer* aan.
- **Webpagina's** met `{from}` en `{to}` in het adres (ISO-tijd; `{from_ms}`/`{to_ms}` in
  milliseconden), bijvoorbeeld een Grafana-dashboard.

Een pagina met alarmhistorie teken je dus zelf: een tijdkiezer, een alarmhistorie eronder en
eventueel een trend die de tijdkiezer volgt.

### Menu

Het element **Menu** toont het menu van de bedienschermen in hooguit drie niveaus, bedoeld voor
de vaste header. Je vult de knoppen zelf; alarmen en een unit in held zie je op de knoppen.
Zie [menu.md](menu.md) (Engels).

### Webpagina in een beeld

Het element **Webpagina** toont een webpagina in het beeld: een camerabeeld, een handleiding,
een dashboard of een pagina van Skipper zelf (`/trend?tag=…`, `/alarms?view=history`). Het
adres stel je in de editor in, met `{object}` voor het object van het element. *Herladen
elke (s)* ververst pagina's die dat zelf niet doen. Rechtsboven zit een ↗ om de pagina in een
eigen tabblad te openen.

- Alleen engineers zetten het adres in een beeld (opslaan gaat via de audit trail);
  operators kunnen het niet veranderen. De server accepteert alleen `https://`, `http://` en
  paden van Skipper zelf, geen `javascript:` of `data:`.
- Pagina's van een andere server draaien in een sandbox, zonder je Skipper-login.
- Draait Skipper op https, dan blokkeert de browser een `http://`-pagina. Het beeld en de
  editor melden dat; gebruik dan `https://`.
- Sommige sites weigeren zich in een andere pagina te tonen. De browser laat dan een
  foutpagina zien; open de site met ↗ in een eigen tabblad.

### Scrollen en zoomen

Een beeld staat voor operators vast: het past altijd helemaal in het scherm, en het scrollwiel
en slepen doen niets. Met `"scroll": true` op het beeld (in de editor: *Scrollen en zoomen* bij
de eigenschappen van het beeld) kan de operator zoomen met het scrollwiel, schuiven door aan de
achtergrond te slepen, en staan de knoppen **−**, **Passend** en **+** rechtsonder. Handig voor
grote P&ID's. Lijsten in een beeld, zoals de alarmhistorie, scrollen altijd.

### Tagnamen tonen

In het operatorscherm zet de knop **Tags** (rechtsonder, of
**Alt+T**) boven elk element de naam van het object of de tag. Handig om aan de telefoon
te zeggen welke klep je bedoelt. Klik op een naam om hem te kopiëren. De browser onthoudt
of de namen aan staan.

### Formules

Waar een voorwaarde of een waarde staat, mag ook een formule:

- **Voorwaarde** (zichtbaarheid, kleurregels, knipperen, klikbaar-als, toestanden van een
  symbool, `enabledWhen` in een faceplate): `{ "expr": "Draait and not Storing" }`. In de
  editor typ je gewoon `Draait en niet Storing`; alles wat meer is dan `A == 1 && B != 2`
  wordt een formule.
- **Waarde** van een waarde-element of balk, en de bron van een animatie (vullen,
  verschuiven, draaien, kleurverloop, tooltip): `expr`, bv. `Niveau / Max * 100`. Een
  formule gaat voor `tag` en `attr`.

Namen zijn attributen van het object van het element (of van de groep), of volledige tags
met een punt erin; een naam met andere tekens zet je tussen accolades:
`{TA100100.Temp} > 4`. Mogelijk: `+ - * / %`, `== != < <= > >=` (ook `=` en `<>`),
`and/or/not` (ook `en/of/niet` en `&& || !`), teksten tussen aanhalingstekens, `true/false`
en de functies `min`, `max`, `avg`, `abs`, `round(x, decimalen)`, `floor`, `ceil`,
`clamp(x, laag, hoog)`, `if(voorwaarde, a, b)` en `bit(woord, n)` (bit n van een
statuswoord). Ontbreekt een waarde, dan is de uitkomst leeg: een voorwaarde is dan
onwaar en een waarde toont –. De editor controleert de formule tijdens het typen.
Formules rekenen in de browser en schrijven niets.

### Scripts

Een knop of element kan een **script** uitvoeren (klikactie *Script uitvoeren*), en een
beeld kan een script hebben **bij openen** en **bij sluiten** (eigenschappen van het beeld,
niets geselecteerd). Een script is een paar regels:

```
// P101 starten als de tank vol genoeg is
var doel = T101.Niveau + 5
als P101.Storing dan
  bericht('P101 staat in storing')
anders
  P101.Start := true
  {TA100100.Setpoint} := doel
einde
popup('Pomp detail', 'P101')
```

- `Tag := waarde` schrijft, met dezelfde rechten, bevestiging en audit trail als een
  faceplate. *Bevestigen* uit = geen extra vraag als de rechten er geen eisen.
- `var x = …` bewaart een waarde voor de rest van het script.
- `als … dan … anders als … anders … einde` (of `if … then … elseif … else … end`), ook op
  één regel: `als Hand dan bericht('hand') einde`.
- `open('Beeld')`, `popup('Beeld', 'Object')`, `faceplate('Object')`, `terug()`, `start()`,
  `bericht(…)` (onderaan het scherm) en `stop()`.
- `uitvoeren('ERP.melding', batch: BatchId)` voert een procedure in een database uit, zie
  [stored-procedures.md](stored-procedures.md). `var nr = uitvoeren(…)` bewaart het antwoord.
- Waarden zijn formules (zie hierboven). Bij een klik zijn namen attributen van het object
  van het element; bij openen en sluiten gebruik je volledige tags.

Er zijn geen lussen, dus een script stopt altijd. Een fout (een geweigerde schrijfactie,
een tag zonder waarde) stopt het script en geeft een melding met het regelnummer. De editor
controleert het script terwijl je typt. In een voorbeeld (preview) draait het script bij
openen niet. Voor logica die zonder scherm moet lopen zijn er de Python-scripts op
templates.

### Klikacties

Elk element (niet alleen een knop) kan een `action` hebben: `display` (`target`),
`faceplate` (`object`), `write` (`tag`, `value`, `confirm`) of `toggle` (`tag`,
`confirm`: zet een bit om). Een actie gaat voor de faceplate van het object. Schrijven
gaat zoals altijd via `/api/write` en komt in de audit trail.

### Navigatie en popups

- `popup` (`target`, optioneel `title`, `x`, `y`) opent een ander beeld als venster boven
  het huidige, met live waarden; symbolen en knoppen erin werken zoals op een gewoon
  beeld. Het venster is te verslepen en blijft open bij wisselen van beeld. `close` op een
  knop in de popup sluit hem.
- `url` (`target`: `/alarms`, `/trend` of `/`) opent een ander scherm van Skipper en `area`
  (`target`, `area`: `top`, `bottom`, `left` of `right`) toont een menubeeld in een vast
  gebied; zie [screen-layout.md](screen-layout.md) (Engels).
- `back`, `forward` en `home` gaan naar het vorige, volgende of startscherm.
- In de viewer staat boven het beeld een balk met ◀ ▶ ⌂ en tabbladen per gebied. Een beeld
  met `area` (bv. `"Ontvangst"`) komt onder dat tabblad; de beelden van het gekozen gebied
  staan op de tweede rij, op `order` en dan op titel. `home: true` maakt een beeld het
  startscherm (anders het eerste van het eerste gebied). Een tabblad krijgt een stip in de
  kleur van het hoogste actieve alarm van de objecten op die beelden; hij knippert zolang
  er een onbevestigd is. In de editor staan deze velden onder *Navigatie* bij de
  eigenschappen van het beeld.

### Groepen

Elementen met dezelfde `group` horen bij elkaar; `groups` in het beeld geeft per groep
`name` en optioneel `object` en `visibleWhen` (dan is de hele groep verborgen zolang de
voorwaarde niet klopt). In de editor: Ctrl+G groepeert, Ctrl+Shift+G heft op, een klik
selecteert de hele groep en Ctrl+klik één element erin. Kopiëren en plakken neemt
groepen mee.

### Werken in de editor

De editor is ingedeeld zoals een klassieke SCADA-grafische editor:

- **Menubalk**: *Scherm* (nieuw, opslaan, vrijgeven, versies, voorbeeld), *Bewerken*
  (ongedaan maken, knippen/kopiëren/plakken, dupliceren, alles selecteren, zoeken en
  vervangen), *Beeld* (raster tonen, uitlijnen op raster, zoom, tabbladen), *Schikken*
  (groeperen, volgorde, uitlijnen, verdelen, zelfde maat, 90° draaien, spiegelen),
  *Opmaak* (vet, lettergrootte, lijnpatroon), *Extra* (tank/lijn-matrix, elementen
  zonder naam benoemen, verwijzingen controleren) en *Help* (sneltoetsen met F1).
- **Werkbalken**: lettergrootte, vet, tekst-, vul- en lijnkleur, lijndikte en -patroon
  werken op de hele selectie; daaronder uitlijnen, verdelen, volgorde, groeperen, draaien,
  spiegelen, zoom, raster en uitlijnen op raster.
- **Links** het gereedschap als iconen en daaronder de elementenlijst.
- **Rechts** de taalkeuze en de tabbladen *Eigenschappen* (raster met inklapbare
  categorieën), *Toolbox* (symbolen en de matrix), *Objecten* en *Lagen*. Kies je een
  andere taal dan *Basistekst*, dan voer je bij teksten de vertaling in (`text_i18n`);
  de basistekst staat er grijs in.
- **Statusbalk**: wat geselecteerd is, taal, zoom, muispositie en positie/maat/hoek.
- Nieuwe elementen krijgen een naam zoals `Pipe3` of `Rectangle2`; *Extra → Elementen
  zonder naam benoemen* doet dat voor bestaande elementen.

- **Elementen** (tab links): alle elementen per laag met hun naam (`name`, of type en
  object/tag), groepen ingesprongen, met filter. Klik selecteert, Shift+klik voegt toe.
- **Zoeken en vervangen** (Ctrl+H): vervangt objectnamen, tags en teksten in het hele beeld
  of in de selectie, standaard alleen hele namen (`T101` vindt geen `T1010`). Zo kopieer je
  een deel van een beeld voor een andere tank: kopiëren, plakken, `T101` → `T201`.
- **Kopiëren en plakken** (Ctrl+C/Ctrl+V) werkt ook tussen beelden en browsertabbladen.
- Meerdere elementen: uitlijnen, **horizontaal/verticaal verdelen**, zelfde breedte of
  hoogte, groeperen, naar een andere laag.
- `/hmi/edit?d=<naam>` opent direct een beeld; *Beelden bewerken* in het operatorbeeld
  opent het beeld dat je bekijkt.

### Testwaarden

**Testen** (naast *Voorbeeld*) tekent het beeld in de editor zoals de operator het ziet:
animaties, kleuren, zichtbaarheid en formules werken, met een oranje rand en de melding
*Testmodus*. Het tabblad *Testwaarden* rechts toont per object alle tags die het beeld
leest, met de live waarde. Vul een waarde in (of kies aan/uit) om te zien wat het beeld
doet bij een klep op storing of een tank op 80 %; leeg = de live waarde. Zonder *Live
waarden gebruiken* tellen alleen je eigen waarden, zodat je zonder PLC test. Er gaat
niets naar de PLC en de testwaarden worden niet opgeslagen.

### Hulplijnen en concept

Bij het slepen springt de selectie naar de linker-, midden- of rechterkant (en boven,
midden, onder) van andere elementen en van het beeld; een rode stippellijn laat zien waar
hij op uitlijnt. Houd **Ctrl** ingedrukt om vrij te slepen.

Wat je nog niet hebt opgeslagen, bewaart de editor elke paar seconden als concept in de
browser. Sluit je het tabblad of loopt de browser vast, dan zie je bij het openen van het
beeld een gele balk met *Herstellen* of *Weggooien*. Opslaan ruimt het concept op. Het
concept staat alleen in die browser op die pc.

### Xfers en de tank/lijn-matrix

Een xfer is de koppeling tussen een tank en een lijn. De ingebouwde symbolen
*Xfer in* (▽, naar de tank) en *Xfer uit* (△, uit de tank) lezen `Gevraagd`, `Actief`,
`Storing` en `Volgorde` (het nummertje rechtsonder) en openen de faceplate *Xfer*
(aanvragen/vrijgeven op `Gevraagd`). Kleuren: actief groen, gevraagd lichtgroen
knipperend, storing oranje knipperend, anders grijs. Andere attribuutnamen gaan via
`attrMap`. Die vijf namen zijn een voorstel; in het standaardblok
`_STD_PhaseXfer` horen ze vermoedelijk bij `SL_StatChar` = Q (gevraagd), `PL_StatChar` =
R (actief), `RF` (storing), geen `IL` en `AllocationStatus` = 0 (vrij) en `QueIndex`
(volgorde). Voor de echte PLC's maakt `skipper step7 --units` objecten van template
`TP_Xfer` die deze namen gebruiken, met de faceplate *TP Xfer*; zie `docs/plc-units.md`.

In de editor tekent **Tank/lijn-matrix…** (tab *Toevoegen*) zo'n overzicht in één keer:
tanks als kolommen met een kaart, per lijn een horizontale leiding met een xfer op elk
kruispunt, rechts een lijnkaart en de omschrijving. De xfer-namen volgen een patroon,
zoals in de PLC `<van>_<naar>_Xfer`: standaard `{line}_{tank}_Xfer` (naar de tank) en
`{tank}_{line}_Xfer` (uit de tank); met
*alleen waar het xfer-object bestaat* blijft een kruispunt zonder object leeg. Alles is
daarna gewoon los te verschuiven en aan te passen; *Opmaak toepassen op gelijke kaarten*
kopieert de opmaak van één kaart naar alle kaarten van hetzelfde template.

`label`: `show`, `text` (`{object}`, `{description}`), `pos` (`below`, `above`, `left`,
`right`, `custom` met `dx`/`dy`), `size`, `color`, `bold`, `layer`.

Voorwaarden (`visibleWhen`, toestanden, `enabledWhen`, `activeWhen`) zijn lijsten
`{ "attr": "IsOpen", "op": "==", "value": true }` die allemaal moeten kloppen; `attr` is
relatief aan het object, of een volledige tagnaam. Operatoren: `==`, `!=`, `>`, `<`,
`>=`, `<=`. In de editor schrijf je ze als `IsOpen == true && IsDicht == false`.

## Symbool (`kind = symbol`)

`w`, `h`, `shapes` (zoals `rect`/`ellipse`/`line`/`text` hierboven, in het eigen
coördinatenstelsel), `states` (`name`, `when`, `fill`, `blink`; de eerste die klopt wint),
optioneel `level` (`attr`, `min`, `max`, `inset`, `fill`) en `faceplate`. Een vorm met
`fill: "state"` krijgt de kleur van de toestand, `state-inv` de contrastkleur. Een
symbool met dezelfde naam als een ingebouwd symbool vervangt dat.

- `level.shape` is de `id` van de vorm (meestal de tankwand) waarop de niveauvulling wordt
  afgesneden; de vulling volgt dan een kegel of bolle bodem en vormen erna blijven zichtbaar.
- Een tekstvorm kent `{object}`, `{letters}` en `{number}`: bij `PT110311` zijn dat
  `PT110311`, `PT` en `110311`. Gecentreerde tekst blijft rechtop bij draaien en spiegelen.
- `showIn` (lijst met toestandsnamen) op een vorm: alleen in die toestanden tekenen, zoals
  de stroomweg in een open klep.
- `category` bepaalt de groep van een ingebouwd symbool in de editor.

De ingebouwde symbolen staan beschreven in [symbolen.md](symbolen.md).

### Parameters

Een symbool kan `params` hebben: `[{ "name": "Status", "type": "attr", "default": "Draait" }]`
met type `attr`, `tag`, `text`, `number` of `color`. In vormen, toestanden en `level`
staat dan `{Status}`; elk element op een beeld geeft in `params` zijn eigen waarde
(leeg = de standaard). Zo gebruik je één symbool voor objecten met andere
attribuutnamen of kleuren. In de standaardwaarde mag `{object}` staan. Namen beginnen
met een letter; `object`, `description`, `value`, `unit`, `letters`, `number`, `label`,
`tag` en `count` zijn gereserveerd. In de editor typ je ze bij het symbool als
`Status (attr) = Draait`, één per regel.

### Kruisende leidingen

Met `"crossings": "gap"` op het beeld (in de editor: *Kruisende leidingen* bij de
eigenschappen van het beeld) wordt de horizontale leiding onderbroken waar een verticale hem
kruist. Een leiding die op een andere eindigt is een aftakking en blijft verbonden. Het geldt
voor lijnen met `pipe` of `medium`, behalve `signal`.

### Media

`medium` op een leiding kiest de themakleur met dezelfde naam: `product`, `cip`, `water`,
`steam` of `signal` (gestippeld). Een eigen `stroke` gaat voor.

## Faceplate (`kind = faceplate`)

`title`, `appliesTo` (templatenamen), `width`, `tabs` (secties als tabbladen, zoals
Productie / Fasen / Alarmen), `menu` (rechtermuisknop: `text`, `attr`, `value`,
`confirm`, `enabledWhen`) en `sections` met `controls`:

| Type       | Velden                                                                 |
|------------|------------------------------------------------------------------------|
| `value`    | `attr`, `unit`, `decimals`, `onText`, `offText`, `big`                  |
| `state`    | `map`: lijst `{ when, text, color }`                                    |
| `buttons`  | `enabledWhen`, `buttons`: `{ text, attr, value, confirm, activeWhen, enabledWhen }` |
| `setpoint` | `attr`, `min`, `max`, `unit`, `confirm`, `enabledWhen`                  |
| `phase`    | `stateAttr`, `commandAttr`, `states` (`value`, `text`), `commands` (`text`, `value`, `allowedIn`, `confirm`) |
| `phaselist` | `phases` (`label`, `stateAttr`, `commandAttr`, `interlocks`), `states`, `commands`, `enabledWhen` |
| `interlocks` | `items`: `{ text, when }`                                            |
| `routes`   | `pattern`, `items`, `select`, `selectValue`, `deselectValue`, `prio`, `active`, `available`, `confirm` |
| `batchtable` | `rows` (`label`) en `columns` (`label`, `attrs`: een attribuut per rij, `decimals`, `unit`, `id`) |
| `unitboard` | `sources`, `destinations`, `phases`, `phaseTemplate`, `planned`         |
| `parameters` | `object` (standaard `{object}_Par`)                                   |
| `notes`    | `days`: hoe ver terug (standaard 90)                                    |
| `synoptic` | `display`: naam van een beeld; leeg = het beeld van de template         |
| `trend`    | `attrs`, `inline`, `step`, `span_s`, `height`; zie [trend-in-beelden.md](trend-in-beelden.md) |
| `alarms`   | `children`: ook alarmen van alles onder het object en van zijn xfers    |
| `text`     | `text`                                                                  |

`header` is een lijst controls die boven de tabbladen staat en altijd zichtbaar blijft.

- `batchtable`, `unitboard`, `parameters`, `notes` en `synoptic` vormen samen de faceplate
  *TP Unit* en zijn ook in eigen faceplates te gebruiken; zie
  [units-and-phases.md](units-and-phases.md) (Engels).
- `interlocks` toont voorwaarden met ✓ of ⛔ en bovenaan "alle voorwaarden in orde" of
  hoeveel er niet kloppen. Een voorwaarde is in orde als `when` klopt.
- `phaselist` toont meerdere fasen van één unit (bv. Productie en CIP) met hun toestand;
  de operator kiest er een en krijgt de commandoknoppen en de voorwaarden van die fase.
  Een commando met `interlocked: true` (standaard Start) is uitgeschakeld zolang een
  voorwaarde niet klopt. De PLC blijft de echte interlock.
- `routes` is een bron- of bestemmingslijst: alle objecten waarvan de naam past op
  `pattern` (`*` = willekeurige tekst, `{object}` = dit object, bv. `*_{object}_Xfer` =
  alle xfers naar deze lijn, uit tanks, warmtewisselaars of losplaatsen) plus vaste `items`. Aanvinken schrijft
  `selectValue` (standaard `true`) naar `select` (standaard `Gevraagd`) van dat object;
  `prio` toont de volgorde, `active` kleurt de regel groen en `available` (voorwaarden
  op het xfer-object) toont ⛔ als hij niet beschikbaar is.

De ingebouwde faceplate *Lijn* gebruikt dit allemaal: tab Productie (stap met
staptekst, product, debiet, totaal, bron en bestemming), tab Fasen (Productie met
noodstop/klepfout/bron/bestemming als voorwaarden, CIP) en tab Alarmen.

De standaardnummers van de fasebediening (0 Idle, 1 Running, … 11 Aborted; Start = 1,
Stop = 2, …) zijn een voorstel en per faceplate aan te passen aan de fase-interface in
de PLC.
