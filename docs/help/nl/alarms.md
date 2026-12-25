# Alarmen
<!-- screens: /alarms -->

## De alarmregel

Boven in de schermen staat het nieuwste alarm dat nog niemand heeft geaccepteerd, in de kleur van zijn
prioriteit. De getallen ernaast tellen de alarmen per klasse; klasse 1 is het meest urgent.

- **Accepteren** betekent: ik heb het gezien. Met ▲ en ▼ ga je naar de andere alarmen.
- Klik op het object om de faceplate te openen.
- **Alarmlijst** opent een venster met alle actieve alarmen over je scherm.

Is de regel **paars**, dan is de verbinding weg. De lijst is dan niet actueel.

![Venster met actieve alarmen over een procesbeeld](../../images/alarm-popup.png)

## Accepteren

Accepteren lost in de fabriek niets op. Het laat alleen zien dat iemand ervan weet.

| Toestand | Wat het betekent |
|---|---|
| actief, niet geaccepteerd | Het is nu bezig en niemand heeft nog gereageerd |
| actief, geaccepteerd | Het is nu bezig en iemand weet ervan |
| hersteld, niet geaccepteerd | Het is voorbij, maar niemand heeft het gezien. Het blijft in de lijst tot iemand het accepteert |

*12×* betekent dat het alarm twaalf keer is gekomen. Eén keer accepteren geldt voor alle twaalf.

## De alarmpagina

*Alarmen* (`/alarms`) heeft de lijsten **Actueel** en **Historie**, en **Onderdrukt** als een engineer
[onderdrukken](#een-alarm-onderdrukken) heeft aangezet. Kies links een gebied en filter op prioriteit, toestand of tekst. Het filter staat in het adres, dus je kunt er een
bladwijzer van maken.

![Alarmpagina](../../images/alarm-page.png)

In **Historie** staat één regel per alarm: wanneer het kwam, wie het accepteerde en hoe lang het
duurde. Klik op een regel voor de details. **Excel** bewaart de lijst.

## Een alarm onderdrukken

Tijdens onderhoud kan een alarm in de weg zitten. Met **Onderdrukken…** verberg je het een tijd.
Dit staat uit tot een engineer het aanzet, dus misschien heb je de knop niet.

1. Kies het alarm, of vink er meer aan.
2. Vul de reden in en hoe lang: 15 minuten tot 24 uur, of tot een moment dat hoogstens 7 dagen
   vooruit ligt.
3. Het komt vanzelf terug, of eerder met **Terugzetten**.

Het alarm wordt intussen gewoon vastgelegd. Alarmen van Skipper zelf (gebied *System*) kun je niet
onderdrukken: los de oorzaak op, of laat een engineer de grens aanpassen.

## Voor engineers

- Een alarm maak je op een attribuut van een template: een grens of een bit, met een prioriteit van 1
  (meest urgent) tot en met 999. Zie [Je eerste object](first-object.md).
- **Onderdrukken instellen…** op de alarmpagina zet onderdrukken aan of uit voor de hele fabriek. Zet je
  het uit, dan komen alle onderdrukte alarmen terug in de lijst. Een alarmlijst op je eigen beeld heeft
  een eigen optie *Knop om te onderdrukken*, die bij een nieuwe lijst uit staat.
- **Prioriteiten…** op de alarmpagina stelt de klassen en hun kleuren in.
- Je kunt ook een alarmregel of alarmlijst op je eigen beelden zetten.

Meer: [Alarmen in detail](../../alarms.md) (Engels).
