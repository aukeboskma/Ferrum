### Toegevoegd
- Alarmregel, alarmlijst en areaboom als elementen in de schermeditor (`alarm_line`,
  `alarm_list`, `alarm_areas`), te plaatsen op elk beeld en in de vaste vlakken van een
  schermindeling.
- Venster *Actieve alarmen* achter de knop *Alarmlijst*, met een knop naar de volledige lijst.
- Elk alarm krijgt een nummer dat binnenkomst, acceptatie, onderdrukken en herstel koppelt. De
  tabel `alarm_occurrence` heeft één rij per alarm met tijden, operator en duur; de historie
  toont die rijen. De lijst telt hoe vaak een alarm terugkwam voordat iemand het accepteerde.
- Klassen voor alarmprioriteiten: grenzen, kleuren en namen stel je in op de alarmpagina.
- Een area kan onder een andere area hangen.

### Gewijzigd
- Alarmprioriteit loopt van 1 tot en met 999 in plaats van 1 tot en met 4. Bestaande alarmen,
  historie en oude importbestanden worden eenmalig omgezet (1, 2, 3, 4 wordt 100, 300, 600,
  900). De import uit AVEVA neemt de prioriteit ongewijzigd over. Werk bij meer servers
  alle servers bij vóór de volgende deploy.
- De alarmregel toont het laatst binnengekomen alarm dat nog niet geaccepteerd is, in plaats
  van het meest urgente. De hele regel heeft de kleur van de prioriteit.
- De boom op de alarmpagina toont de area's uit het objectmodel, met het gekozen gebied als titel.
- In het Nederlands heet het *accepteren* in plaats van *bevestigen* van alarmen.

### Opgelost
- Een nieuwe server zonder deployment maakt de alarmlijst van de andere servers niet meer leeg
  bij de eerste start na het bijwerken.
