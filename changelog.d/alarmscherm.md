### Toegevoegd
- Alarmregel bovenin elk bedienscherm: aantallen per prioriteit, het urgentste alarm,
  doorbladeren, bevestigen en een uitklapbare alarmlijst.
- Alarmpagina `/alarms` met de actuele alarmen, de onderdrukte alarmen en de historie, met
  filters en aantallen per gebied, unit of sectie. Zie `docs/alarms.md`.
- Alarmen tijdelijk onderdrukken met een reden en een eindtijd (hoogstens 7 dagen), in de
  historie en de audit trail. Blijft bestaan na een herstart of overname.
- Meer alarmen tegelijk bevestigen.
- `skipper step7 --units` geeft elke klep, motor, in- en uitgang en teller een storingsalarm.

### Gewijzigd
- Schermen krijgen alleen de gewijzigde alarmen in plaats van steeds de hele lijst.
- `/api/ws` stuurt de alarmlijst hoogstens eens per seconde.
- MQTT: een onderdrukt alarm krijgt `shelved_until`; het overzicht telt het onder `shelved`.

### Opgelost
- Na een herstart stonden lopende alarmen alleen in de basistaal in de lijst.
