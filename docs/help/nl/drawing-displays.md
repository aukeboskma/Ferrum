# Beelden tekenen
<!-- screens: /hmi/edit /hmi/layout /packages -->

Beelden, symbolen en faceplates teken je in de editor. Open een beeld vanuit *Objecten en beelden*
(`/ide`), of ga naar `/hmi/edit`.

## Een beeld in vijf stappen

1. Klik op **Nieuw…** en geef het beeld een naam.
2. Sleep er een object op. Het krijgt het symbool en de faceplate van zijn template. Sleep een attribuut
   voor een waarde.
3. Teken leidingen, teksten en knoppen met de gereedschappen links. De eigenschappen van wat je
   selecteert, staan rechts.
4. Klik op **Testen**. Je ziet het beeld met live waarden, of met waarden die je zelf kiest, zoals een
   klep in storing. Er wordt niets naar de PLC geschreven.
5. **Opslaan…** bewaart een versie. **Vrijgeven…** geeft hem aan de operators.

Operators zien alleen vrijgegeven beelden. Je kunt dus doorwerken aan een volgende versie zonder dat zij
er iets van merken. Een oudere versie vind je bij **Versies**.

In de editor toont F1 de sneltoetsen. Deze hulp zit daar onder de knop **?** en in het menu *Help*.

![Symbolenbibliotheek](../../images/symbol-library.png)

## Eén kleur per situatie

Klik op een kleur bij de eigenschappen of in de werkbalk. Je kiest een *betekenis*, zoals *Actief /
draait / open*, *Storing* of *Product*. Dezelfde situatie heeft dan overal dezelfde kleur.

- **Opmaak › Themakleuren…** wijzigt de kleuren voor de hele fabriek. Elk open beeld verandert meteen mee.
  Je kunt er ook eigen kleuren toevoegen, bijvoorbeeld voor een product.
- **Opmaak › Vaste kleuren vervangen…** helpt bij een ouder beeld. Je ziet welke vaste kleuren erin
  staan, met een voorstel voor de themakleur. Kijk de lijst na, vervang, sla op en geef vrij.

Meer: [Themakleuren](../../theme-colours.md) (Engels).

## Een vast menu

*Schermindeling* (`/hmi/layout`) houdt een header en footer op hun plek terwijl de operator naar andere
beelden gaat.

1. Voeg een indeling toe en kies **Nieuw…** bij de header.
2. Teken daar het element *Menu* in en voeg de knoppen toe.
3. Geef het menu vrij, en daarna de indeling met **Opslaan en vrijgeven**.

![Een menu met drie niveaus](../../images/menu.png)

## Meer wijzigingen tegelijk: pakketten

In een *pakket* (`/packages`) verzamel je wijzigingen aan meer beelden, om ze op hetzelfde moment aan de
operators te geven.

1. Sla een beeld op met **In pakket zetten**.
2. **Testen**. Operators houden de oude versie.
3. **Ter goedkeuring aanbieden**. Een collega keurt het goed.
4. **Publiceren naar operators**. Ze krijgen een bericht over wat er is veranderd.

**Terugzetten** geeft de operators de vorige versies weer.

> Test je een pakket buiten een simulatie, dan kijk je naar de echte fabriek. Commando's zijn
> geblokkeerd tot je ze zelf toestaat.

Meer: [Schermindeling](../../screen-layout.md) (Engels) · [Menu](../../menu.md) (Engels) ·
[Pakketten](../../packages.md) (Engels) · [Symbolen](../../symbolen.md) ·
[Formaat van beelden](../../procesbeelden.md).
