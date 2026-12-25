# Trends
<!-- screens: /trend -->

*Trend* (`/trend`) tekent de historie van waarden. Je kunt hier niets stukmaken: je kijkt alleen.

![Trend met stappen en fasen](../../images/trend-phase.png)

## Een trend maken

1. Voeg een tag toe: typ een deel van de naam. Of klik op **Object…** en kies een tank, lijn of motor
   met alles wat eronder zit.
2. Kies de periode: van 15 minuten tot 30 dagen, of sleep in de grafiek om in te zoomen.
3. **Opslaan** bewaart de trend onder een naam. Met **Trends…** open je hem weer, op elke werkplek. Een
   operator of engineer kan hem delen met iedereen.

| In de grafiek | Wat het doet |
|---|---|
| slepen | inzoomen |
| Shift + slepen | verschuiven in de tijd |
| pijltjestoetsen ← en → | terug en vooruit in de tijd |
| pijltjestoetsen ↑ en ↓ | uitzoomen en inzoomen, rond de cursor |
| klikken | een referentiecursor zetten om vanaf te meten |
| dubbelklikken | terug naar de vorige zoom |
| rechtermuisknop | een notitie schrijven op dat moment |

Met **● Live** loopt de grafiek mee met de klok. **Link** kopieert een link naar precies deze trend,
voor een collega.

## Wat je ziet

- **Kleuren op de achtergrond** zijn de stappen van de unit.
- **Balken boven de grafiek** zijn de batches, fasen, alarmen en gebeurtenissen. Klik erop om in te
  zoomen.
- **Stippellijnen** zijn de alarmgrenzen.
- **Acties**: wie welke waarde wijzigde, en notities.
- **Een grijs gearceerd vlak** betekent dat Skipper op dat moment geen gegevens verzamelde.

Een lijn blijft vlak tot er een nieuwe waarde is opgeslagen. Kleine wijzigingen worden met opzet
weggelaten. Een rechte lijn is dus niet meteen een storing.

## Vergelijken

| Je wilt vergelijken met | Gebruik |
|---|---|
| gisteren of vorige week | **Vergelijk…** bij de pen |
| andere batches | **Batches vergelijken** |
| een andere meting, zoals druk tegen flow | **X tegen Y** |
| een berekening | **Formule…**, zie [Berekeningen en scripts](calculations-and-scripts.md) |

**Tabel** toont dezelfde tags als [regels en kolommen](tables.md). **Excel** bewaart de waarden van de periode, zie [Excel en de audit trail](excel-and-audit.md).

Meer, in het Engels: [X tegen Y](../../trend-xy.md) · [Berekende waarden](../../calculations.md).
