### Toegevoegd
- Modbus TCP: energiemeters, frequentieregelaars, weegschalen en andere apparaten uitlezen en
  beschrijven naast de S7-PLC's, ook seriële apparaten achter een gateway. Kies bij een
  nieuw apparaat de *Soort apparaat*; adressen zoals `HR100`, `40101` of `3/HR100(INT*0.1)`
  gaan in dezelfde velden als een STEP 7-adres. Zie `docs/modbus.md`.
- `{name}` werkt ook in een rechtstreeks adres, niet alleen in een koppeling met de I/O-lijst.

### Gewijzigd
- Een adres dat niet bij de soort van zijn apparaat past, wordt geweigerd bij het opslaan.
- Een simulatieomgeving simuleert elke soort apparaat, niet alleen S7.
