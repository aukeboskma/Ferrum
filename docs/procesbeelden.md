# Procesbeelden: documentformaat

Procesbeelden, symbolen en faceplates zijn JSON-documenten in de configuratiedatabase
(tabel `hmi_doc`, één rij per versie; `hmi_release` bevat de versie die operators zien).
Normaal bewerk je ze in `/hmi/edit`; dit document beschrijft het formaat voor wie ze met
een script wil maken (bijvoorbeeld uit DEXPI) via `POST /api/hmi/save`.

De server controleert alleen wat de schermen nodig hebben (unieke `id`'s, elk element op
een bestaande laag, bekende typen, afmetingen, ingesloten afbeeldingen, max. 8 MB). Extra
velden blijven bewaard, zodat het formaat kan groeien zonder migratie.

## Versies

Opslaan maakt een nieuwe versie. De stap volgt uit de `id`'s in het document:

| Wijziging                                   | Stap  |
|---------------------------------------------|-------|
| Laag, element, vorm of bediening verwijderd | MAJOR |
| Iets toegevoegd                             | MINOR |
| Alleen verplaatst of anders ingesteld       | PATCH |

## Procesbeeld (`kind = display`)

```json
{
  "title": "Ontvangst rauwe melk", "width": 1920, "height": 1080, "background": "#d6d9dc",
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
      "stroke": "#4a5058", "sw": 5, "pipe": true, "flowTag": "P101.Draait" }
  ]
}
```

Lagen worden in volgorde getekend (eerste = onderop). `visible` = standaard zichtbaar,
`operator` = operator mag de laag aan/uit zetten, `locked` = vergrendeld in de editor.

| Type      | Velden (naast `id`, `type`, `layer`, `x`, `y`, `w`, `h`, `rot`, `flip`, `visibleWhen`) |
|-----------|-------------------------------------------------------------------------|
| `rect`, `ellipse` | `fill`, `stroke`, `sw`, `rx`, `dash`                            |
| `line`    | `points`, `stroke`, `sw`, `dash`, `closed`, `fill`, `pipe`, `flowTag`, `flowValue`, `flowColor` |
| `text`    | `text`, `size`, `color`, `anchor`, `bold`, `object` (voor `{object}`, `{description}`) |
| `image`   | `href` (alleen `data:image/png|jpeg|svg+xml;base64,…`), `opacity`, `keepAspect` |
| `symbol`  | `symbol`, `object`, `faceplate`, `label`, `manualAttr`, `manualValue`, `attrMap`, `menu` |
| `value`   | `tag`, `format`, `text`, `decimals`, `unit`, `onText`, `offText`, `map`, `size`, `align`, `color`, `bg`, `box`, `bold`, `label` |
| `bar`     | `tag`, `min`, `max`, `orient`, `fill`, `bg`                             |
| `trend`   | `object`, `tags`, `step`, `span_s`, `live`; zie [trend-in-beelden.md](trend-in-beelden.md) |
| `button`  | `text`, `action` (`{type: display, target}`, `{type: faceplate, object}`, `{type: write, tag, value, confirm}`) |
| `card`    | `object`, `title`, `size`, `rowH`, `faceplate`, `statusAttr`, `statusMap`, `level`, `headValue`, `rows`, `bg` |

Een **objectkaart** (`card`) toont een object als blok, zoals de tankoverzichten in
PlantMaster: een statusvierkantje (kleur uit `statusMap`: lijst `{ value, text, color }`
op `statusAttr`; niet genoemde waarden blijven grijs), de titel, optioneel een
niveaubalk (`level`: `attr`, `min`, `max`, `fill`), een waarde in de kop (`headValue`:
`attr`, `unit`, `decimals`) en rijen (`rows`: `label`, `attr`, `unit`, `decimals`, `map`,
`steptext`, `split`, `align`). Klikken opent de faceplate, rechts klikken het menu.

Een waarde of kaartrij met `steptext: true` toont `nummer - staptekst` uit de
staptekstcatalogus (scope: object, dan template, dan `*`).

### Xfers en de tank/lijn-matrix

Een xfer is de koppeling tussen een tank en een lijn. De ingebouwde symbolen
*Xfer in* (▽, naar de tank) en *Xfer uit* (△, uit de tank) lezen `Gevraagd`, `Actief`,
`Storing` en `Volgorde` (het nummertje rechtsonder) en openen de faceplate *Xfer*
(aanvragen/vrijgeven op `Gevraagd`). Kleuren: actief groen, gevraagd lichtgroen
knipperend, storing oranje knipperend, anders grijs. Andere attribuutnamen gaan via
`attrMap`. Die vijf namen zijn een voorstel; in het Tetra Pak-standaardblok
`_STD_PhaseXfer` horen ze vermoedelijk bij `SL_StatChar` = Q (gevraagd), `PL_StatChar` =
R (actief), `RF` (storing), geen `IL` en `AllocationStatus` = 0 (vrij) en `QueIndex`
(volgorde). Voor de echte PLC's maakt `ferrum step7 --plantmaster` objecten van template
`TP_Xfer` die deze namen gebruiken, met de faceplate *TP Xfer*; zie `docs/plantmaster.md`.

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
- `category` bepaalt de groep van een ingebouwd symbool in de editor.

De ingebouwde symbolen staan beschreven in [symbolen.md](symbolen.md).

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
| `trend`    | `attrs`, `inline`, `step`, `span_s`, `height`; zie [trend-in-beelden.md](trend-in-beelden.md) |
| `alarms`, `text` |                                                                  |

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
