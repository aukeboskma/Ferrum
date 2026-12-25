# Waarden in een tabel
<!-- screens: /query -->

*Tabel* (`/query`) toont de historie als regels en kolommen: waarden, alarmen, gebeurtenissen en
batches. Je hoeft er niets voor van databases te weten en je kunt niets stukmaken: je kijkt alleen.

Het scherm staat niet in het menu, omdat weinig mensen het gebruiken. Open het vanuit een
[trend](trends.md) met de knop **Tabel**, dan gaan de tags en de periode mee, of typ `/query` achter
het adres van Skipper. Bewaar het daarna als bladwijzer.

![Tabel met gemiddelden](../../images/query.png)

## Een tabel maken

1. Kies de **Gegevens**: waarden van tags, alarmen, gebeurtenissen met een reden of batches.
   Engineers hebben ook de audit trail.
2. Kies de **Periode**, of vul zelf *Van* en *Tot* in.
3. Bij waarden: voeg tags toe. Typ een deel van de naam, of klik op **Object…** voor een hele tank of
   lijn.
4. Klik op **Tabel tonen**.

| Regels | Wat je krijgt |
|---|---|
| Gemiddelde per stap | een regel per minuut, uur of dag; het handigst voor een rapport |
| Waarde per vaste stap | wat de waarde was om 10:00, 11:00 enzovoort |
| Elke wijziging | een regel voor elk moment dat een van de tags veranderde |

Een lege cel betekent dat de waarde toen niet betrouwbaar was, of dat er nog niets was opgeslagen.

## Meer dan er past

Het scherm toont hoogstens 1.000 regels en meldt het als er meer zijn. **Excel** neemt alles mee.

## Opnieuw gebruiken

**Link** kopieert het adres van deze tabel. Met *Afgelopen 24 uur* of *Gisteren* geeft de link steeds
de nieuwste waarden; met een eigen periode altijd dezelfde. **Trend** tekent dezelfde tags.

Meer: [Excel en de audit trail](excel-and-audit.md) · in het Engels:
[Exporteren naar Excel](../../excel.md).
