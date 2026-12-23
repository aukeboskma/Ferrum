### Toegevoegd
- AVEVA-import: statusbits (`me.Status.03`) worden het bitadres in het statuswoord.
- AVEVA-import: attributen in de gebieden die de scripts via `IOAdr_Control` en
  `IOAdr_Parameter` schrijven, worden schrijfbaar; het rapport noemt ze.
- AVEVA-import: knop om meerdere DI-objecten van dezelfde PLC (`PLC1_Slow1`, `PLC1_Slow3`)
  aan één Skipper-PLC te koppelen.

### Opgelost
- AVEVA-import: een trendgrens die naar een ander attribuut verwijst
  (`EUValue.TrendHi.InputSource`) werd een los attribuut.
- AVEVA-import: arrays en `EngUnitsMax.EngUnits` stonden onterecht bij "niet overgenomen".
