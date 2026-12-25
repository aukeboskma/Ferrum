# Handmatige invoer
<!-- screens: /entry -->

Sommige waarden vul je met de hand in, zoals een resultaat van het laboratorium dat niet vanzelf
binnenkwam. Een engineer bepaalt welke waarden dat zijn.

![De pagina Handmatige invoer](../../images/manual-entry.png)

## Een waarde invullen

1. Open *Handmatige invoer* (`/entry`). Je ziet elke waarde die je mag invullen, met de grenzen en wie
   hem het laatst heeft ingevuld. Op een procesbeeld kun je ook op de waarde zelf klikken.
2. Klik op **Invullen** en typ de waarde. Een komma en een punt zijn allebei een decimaalteken.
3. Zet er een opmerking bij, zoals het monsternummer.
4. Klik op **Opslaan**.

Skipper kijkt daarna vijf seconden of de waarde blijft staan. Overschrijft het PLC-programma hem, dan
krijg je dat te zien.

> De waarde geldt vanaf het moment dat je hem opslaat, niet vanaf het moment dat het monster is
> genomen.

Je naam, de oude en nieuwe waarde en de opmerking staan in de audit trail en in het
[batchrapport](batches.md).

## Voor engineers

Kies bij het attribuut in de template de toegang *lezen/schrijven*, open **Beveiliging** en vink aan
dat operators de waarde invullen, met een minimum en een maximum. Opslaan en deployen.

Meer: [Handmatige invoer in detail](../../manual-entry.md) (Engels).
