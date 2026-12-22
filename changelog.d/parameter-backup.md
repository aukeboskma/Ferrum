### Toegevoegd
- Dagelijkse back-up van parameters uit de PLC (scherm *Parameters*, `/parameters`). Wat
  afwijkt van de vorige back-up komt in een aparte tabel met oude en nieuwe waarde, en of
  het via Ferrum of daarbuiten is gewijzigd. Attributen markeer je in de template met
  *Param.*; tijdstip en tijdzone stel je op het scherm in.
- `ferrum step7 --parameters parameters.json` maakt van alle PlantMaster-parameters
  objecten die meteen in de dagelijkse back-up meedoen.
- Scangroep `parameters`: eens per minuut als de PLC er geen eigen interval voor heeft.
