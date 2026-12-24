### Toegevoegd
- Demofabriek met beelden: een menu, een overzicht, drie P&ID-beelden (ontvangst, pasteur en opslag)
  met trends, en kleppen, pompen en regelaars in de gesimuleerde PLC. `skipper-fleet apply` zet hem
  in een lege Skipper met een `plc-sim`; `skipper-fleet demo` voegt hem toe aan een bestaande
  installatie, zonder iets te overschrijven. Zie `docs/beheer-vm.md`.
- `skipper-runtime --load-displays <bestand>`: beelden, faceplates en schermindelingen uit een
  bestand laden zonder login, voor installatiescripts. Wat al bestaat, blijft staan.

### Opgelost
- Vaste teksten en teksten bij een waarde (`map`) in een procesbeeld verschijnen in de taal van de
  gebruiker als er een vertaling is.
- Procesbeelden opent met het startscherm (`home`) in plaats van het eerste beeld op alfabet.
