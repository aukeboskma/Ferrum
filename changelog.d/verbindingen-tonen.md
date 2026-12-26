### Toegevoegd
- Per databaseserver zie je hoeveel verbindingen in gebruik en nog vrij zijn: op *Systeem* (met een
  grafiek), op het dashboard, op de beheerpagina en in `skipper-fleet list`.
- Knop **Herstarten** op de beheerpagina voor VM's die na een Ubuntu-update opnieuw moeten starten: per VM, allemaal
  (één voor één, reserve eerst) of de beheer-VM zelf. In de terminal: `skipper-fleet restart`.

### Gewijzigd
- De telling bevat alleen verbindingen die een plaats innemen, en niet meer de processen van PostgreSQL
  zelf. De drie plaatsen die PostgreSQL voor de beheerder vrijhoudt, tellen niet mee als beschikbaar.
- De beheerpagina laat een mislukte opdracht niet meer als actueel staan als het daarna, ook in de
  terminal, wel is gelukt. Met **Verslag sluiten** haal je een verslag van de pagina.

### Opgelost
- *Systeem* toont de grafieken nu meteen als je er vanaf het dashboard naartoe gaat, en niet pas na een minuut.
