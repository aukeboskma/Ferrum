### Opgelost
- `skipper-fleet backup` en de nachtelijke back-up mislukten met `de back-up is niet compleet`,
  sinds de systeembewaking haar database op `conf-1` heeft.
- Systeemalarm "bewaart samples op schijf" kwam op een actieve PLC-server zonder PLC's, waar
  niets te bewaren is.
- Een systeemalarm over de historian of een PLC bleef staan als de server intussen was
  herstart, reserve was geworden of de PLC aan een ander paar was gegeven.
- Het logboek van de servers stond vol meldingen van PostgreSQL over tabellen die al bestaan.
- De pagina *Parameters* op een schermserver zegt in de taal van de gebruiker op welke
  PLC-server de parameters staan.
