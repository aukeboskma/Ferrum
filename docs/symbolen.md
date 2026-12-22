# Symbolenbibliotheek

De editor (`/hmi/edit`, tab *Toevoegen*) heeft ruim honderd ingebouwde symbolen, in groepen
en met een zoekveld. Ze staan in `apps/ferrum-runtime/web/hmi-symbols.js`.

![Alle symbolen, met bij veel symbolen links de rusttoestand en rechts aan/open](images/symbol-library.png)

## Uitgangspunten

- **ISA-101:** grijs en wit in normale toestand, donker gevuld = open of draait. Kleur en
  knipperen alleen bij een storing (en knipperen terwijl een klep loopt).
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

## Een symbool toevoegen

Eén regel met `add(groep, naam, Engelse titel, Nederlandse titel, breedte, hoogte, vormen,
opties)`. Hernoem een bestaand symbool niet: de naam staat in opgeslagen beelden.
