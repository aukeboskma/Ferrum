### Toegevoegd
- Scherm `/query`: waarden van tags, alarmen, gebeurtenissen, batches en de audit trail als tabel,
  zonder SQL. Kies gegevens, periode en tags; het adres is als bladwijzer of link te bewaren.
  Niet in het menu, wel te openen met de knop *Tabel* in de trendtool.

### Gewijzigd
- Excel-export van een trend met een stap van 24 uur: een dag loopt nu van middernacht tot
  middernacht op de klok van de gebruiker, in plaats van in UTC.

### Opgelost
- Excel-export van een trend: had een tag meer dan 500.000 waarden, dan bleef de laatste gelezen
  waarde tot het einde van de periode staan. De regels stoppen nu bij die laatste waarde.
