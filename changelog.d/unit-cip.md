### Toegevoegd

- CIP in de faceplate van units: `skipper step7 --units` maakt van elk CIP-circuit van een lijn of
  unit een object `<unit>_CIP` (`TP_CIP`, afgeleid van `TP_Fase`), met programma, wachtrij,
  interlocks en running faults met tekst, en wat het CIP-station doet. Welk circuit bij welke
  unit hoort en alle adressen komen uit het PLC-programma.
- Faceplate *TP Unit* heeft een tabblad CIP (programma en mee te reinigen machines kiezen,
  aanvragen, intrekken, volgen) en toont CIP tussen de fases. Een circuit van een lijn heeft
  de faceplate *TP CIP*.
- Een simulatieomgeving bootst de wachtrij, het CIP-station en het leeglopen na.
