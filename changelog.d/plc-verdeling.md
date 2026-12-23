### Toegevoegd
- PLC's verdelen over meerdere servers of paren op één historian. Op het scherm *Servers*
  (`/nodes`) kies je welk paar welke PLC leest; een deploy gaat naar alle paren tegelijk. Een PLC
  wordt nooit door twee paren gelezen, en alarmen met hun bevestiging verhuizen mee. Zie
  `docs/plc-verdeling.md`.

### Opgelost
- Een server die start met andere objecten meldt de alarmen van een andere server niet meer af.
