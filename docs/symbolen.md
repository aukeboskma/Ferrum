# Symbolenbibliotheek

De editor (`/hmi/edit`, tab *Toevoegen*) heeft ruim honderd ingebouwde symbolen, in groepen
en met een zoekveld. Ze staan in
`apps/skipper-runtime/web/hmi-symbols.js` en, voor de blokstijl, `hmi-symbols-pm.js`.

![Alle symbolen, met bij veel symbolen links de rusttoestand en rechts aan/open](images/symbol-library.png)

## Uitgangspunten

- **Symboolstijl** (eigenschap van een beeld, `symbolStyle`). Standaard is *blokstijl*:
  open of draait is groen, rust lichtgrijs, een klep- of pompfout geel. *ISA-101*
  (`isa101`): open of draait is donker, rust wit, kleur alleen bij een storing. Een
  object op het beeld slepen kiest in de eerste stijl ook de bloksymbolen.
- **ISA-5.1** is de basis voor de instrumentbollen en kleppen; waar een andere tekening op
  het scherm duidelijker is, wijkt de bibliotheek af. Instrumenten tonen de letters en het
  nummer van hun tag.
- Elk symbool is een gewoon symbooldocument. Kies het onder *Symbolen*, pas het aan en sla
  het op: het vervangt dan het ingebouwde symbool op alle beelden.

## Attributen

| Symbolen | Attributen | Faceplate |
|---|---|---|
| Kleppen | `IsOpen`, `IsDicht`, `Open`, `Storing` | Klep |
| Pompen, motoren, roerwerken, machines | `Draait`, `Storing` | Motor |
| Tanks en vaten | `Niveau` (0 tot 100) | Tank |
| Meetinstrumenten | `Storing` (de faceplate toont `PV`) | Meting |
| Schakelaars, meldingen, noodstop, mangat | `Signaal`, `Storing` | – |

Een attribuut dat het object niet heeft, telt niet mee. Heet het anders, vul dan bij het
element *Attributen koppelen* in (`attrMap`). Heeft een object wel `Level` maar geen
`Niveau`, dan vult de editor dat zelf in; net zo voor `Value` of `Waarde` in plaats van `PV`.

## Symbool op basis van de tagletters

Sleep je een object op het beeld, dan kiezen de tagletters een passend symbool, zolang dat
bij dezelfde faceplate hoort als het template. Een eigen symbool met de naam van het
template gaat altijd voor.

| Letters | Symbool | Letters | Symbool |
|---|---|---|---|
| `PV` | Klep, pneumatisch | `TA` | Tank, bolle bodem |
| `HV` | Handklep | `WB` | Wrongelbereider |
| `CV` | Regelklep | `WW`, `HE` | Platenwarmtewisselaar |
| `YV` | Magneetventiel | `EH` | Elektrische verwarmer |
| `RX` | Terugslagklep | `CF` | Separator |
| `CO` | Condenspot | `LP` | Tankwagen |
| `CS` | Slang | `PD` | Pulsatiedemper |
| `PU` | Centrifugaalpomp | `FT`, `MFT` | Flowmeter, massaflowmeter |
| `RW` | Propellerroerwerk | `LS..`, `PS..`, `FS..`, `TS..`, `BS`, `BZ` | Schakelaar |

Overige meetletters (`TE`, `PT`, `LT`, `PI`, …) worden een instrument in het veld. De
indeling volgt de tags op de P&ID's; hij staat in `BY_LETTERS` in `hmi-symbols.js`.

In de blokstijl geldt: `PV` een instelbaar klepblokje, `HV` handklep, `CV` regelklep
(NC), `YV` ventiel, `PU` pomp, `TA` tank, `WW` en `HE` platensectie, schakelaars een
vierkantje met cirkel, en een meting met `PV`, `Value` of `Waarde` een waarde in een kader.

## Parameters van de bloksymbolen

- *Tank, geïsoleerd* en *Platenwisselaar, sectie* worden groen als `Actief` waar is. Met de
  parameters `Actief` (attribuut) en `ActiefBij` (waarde) volgt een sectie iets anders,
  bijvoorbeeld de fase van een unit: `Prod_State` en `1152`.
- `Boven` en `Onder` zijn de kleuren van de twee stromen door een platensectie.
- `NiveauMax` is de waarde waarbij de tank vol getekend wordt (standaard 100).
- `Rand` is de lijnkleur van een verwijzing naar een ander beeld; grijs voor een leiding
  zonder eigen beeld.

## Klep per object instellen

Bij het symbool *Klep, per object instelbaar* bepaalt een engineer welke lijntjes in het
blokje staan, apart voor geactiveerd en gedeactiveerd, en waar de tagnaam staat. Dat kan op
de tab *Config* van de faceplate en in de editor bij de eigenschappen van het symbool. Klik
op een lijntje, of typ de waarde. De instelling hoort bij het object: ze geldt op elk beeld,
staat in tabel `hmi_object` en elke wijziging komt in de audit trail.

De getallen zijn die van de tab Config in het bestaande bedieningssysteem:

| Waarde | Poort (staand) | Utility type |
|---|---|---|
| 1 | boven | driehoek boven |
| 2, 4, 8 | rechts: boven, midden, onder | driehoek rechts, onder, links |
| 16 | onder | bediening boven |
| 32, 64, 128 | links: onder, midden, boven | bediening rechts, onder, links |
| 256 | middenlijn | |
| 512 | cirkel (vlinderklep) | |

Een liggende klep is dezelfde klep, 90 graden gedraaid. Veel kleppen tegelijk instellen kan
met `POST /api/hmi/objects` (rol `engineer`, hoogstens 5000 per keer):

```json
{ "objects": { "PV300621": { "open": 426, "closed": 170, "utility": 0, "h": 5, "v": 33 } } }
```

Merktekens bij kleppen en pompen: blauwe driehoek = faceplate open, gele driehoek =
onbevestigd alarm. Stippen op de hoeken: oranje `Onderdrukt`, blauw `Hand`, wit `Simulatie`,
geel `Fout`. Een object zonder die attributen toont ze niet.

## Een symbool toevoegen

Eén regel met `add(groep, naam, Engelse titel, Nederlandse titel, breedte, hoogte, vormen,
opties)`. Hernoem een bestaand symbool niet: de naam staat in opgeslagen beelden.
