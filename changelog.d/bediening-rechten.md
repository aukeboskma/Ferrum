### Toegevoegd

- **Bediening in de simulatie:** kleppen, motoren, fases en transfers uit `skipper step7 --units`
  hebben hun commando's uit het PLC-programma. De faceplates van klep en motor hebben een tab
  Bediening. De gesimuleerde PLC reageert met terugmelding: een klep loopt open, een fase start,
  een transfer komt in de wachtrij en een tank loopt vol. Zie `docs/operating.md`.
- **Rechten per functie** op `/rights`: per rol, met uitzonderingen per gebruiker, en per functie
  een minimale bevestiging (venster, eigen wachtwoord, of een tweede persoon erbij).
- Per attribuut in Engineering: het recht, de bevestiging, de toegestane waarden en het
  attribuut dat het resultaat toont.

### Gewijzigd

- De audit trail legt bij elke bediening ook de functie, de naam van het commando, de
  bevestiging en de toestand vooraf vast, en ook pogingen die zijn geweigerd.

### Beveiliging

- Nieuwe toegang `simulation` voor attributen: schrijven kan alleen in een simulatie-omgeving.
  De runtime weigert het in elke andere omgeving, ook voor scripts en ongeacht de rechten.
