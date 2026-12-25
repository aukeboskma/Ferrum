### Toegevoegd
- De Windows-client blijft ingelogd als hij naar een andere schermserver overstapt.
- De Windows-client vraagt meteen bij het instellen om het certificaat van elke server, niet pas
  als de andere is uitgevallen. Is er later een niet goedgekeurd, dan staat dat bij die pc op
  Werkplekken.

### Opgelost
- De Windows-client gaat ook naar de andere server als de huidige vastloopt: die neemt dan nog wel
  verbindingen aan, maar geeft geen antwoord.
- Uitloggen op de ene server geldt binnen vijf minuten ook op een andere server met dezelfde
  configuratiedatabase.
