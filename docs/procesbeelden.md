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
| `button`  | `text`, `action` (`{type: display, target}`, `{type: faceplate, object}`, `{type: write, tag, value, confirm}`) |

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

## Faceplate (`kind = faceplate`)

`title`, `appliesTo` (templatenamen), `width`, `menu` (rechtermuisknop: `text`, `attr`,
`value`, `confirm`, `enabledWhen`) en `sections` met `controls`:

| Type       | Velden                                                                 |
|------------|------------------------------------------------------------------------|
| `value`    | `attr`, `unit`, `decimals`, `onText`, `offText`, `big`                  |
| `state`    | `map`: lijst `{ when, text, color }`                                    |
| `buttons`  | `enabledWhen`, `buttons`: `{ text, attr, value, confirm, activeWhen, enabledWhen }` |
| `setpoint` | `attr`, `min`, `max`, `unit`, `confirm`, `enabledWhen`                  |
| `phase`    | `stateAttr`, `commandAttr`, `states` (`value`, `text`), `commands` (`text`, `value`, `allowedIn`, `confirm`) |
| `alarms`, `trend` (`attrs`), `text` |                                              |

De standaardnummers van de fasebediening (0 Idle, 1 Running, … 11 Aborted; Start = 1,
Stop = 2, …) zijn een voorstel en per faceplate aan te passen aan de fase-interface in
de PLC.
