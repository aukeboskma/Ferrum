### Toegevoegd
- Python-scripts hebben kleuren, regelnummers en inspringen in de editor. Een `me.X` die niet
  bestaat wordt onderstreept, en een lijst met functies staat erboven.
- Eigen tags: een tag zonder PLC die Skipper zelf bijhoudt. Vul als adres `:= 5` in. De waarde
  blijft bewaard na een herstart of omschakeling.
- Scripts starten ook op een tijdstip (met dagen van de week) of als een tag van een ander object
  verandert.
- `quality()` en `is_good()` vertellen of een waarde goed is.
- `history()` en `history_stats()` halen gelogde waarden, gemiddelden en draaitijden op.
- Gedeelde functies: een script met functies die alle andere scripts kunnen gebruiken
  (`from shared.Naam import functie`). Zie `docs/scripts.md`.

### Opgelost
- Hele getallen komen in een script binnen als heel getal (`5` in plaats van `5.0`), en
  `me.Teller += 1` werkt nu ook op een tag van het type INT.
