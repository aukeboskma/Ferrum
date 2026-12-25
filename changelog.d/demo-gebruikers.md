### Toegevoegd
- Rollen *onderhoud* (apparaten met de hand, storingen en servicestand) en *teamleider* (bedienen,
  recepten en parameters), naast kijker, operator en engineer. Per functie aan te passen op `/rights`.
- De demofabriek heeft voor elke rol een gebruiker, met de naam als wachtwoord.
  `sudo skipper-fleet demo` voegt ze toe aan een bestaande demo, alleen als alle PLC's gesimuleerd zijn.

### Gewijzigd
- Een parameter schrijven is een eigen recht, `parameter.write`. Een operator heeft dat standaard niet
  meer; geef het hem op `/rights` als dat wel moet. Een parameter met een eigen functie houdt die.
- Een wijzigingsset zonder regel vraagt de rol teamleider in plaats van engineer.
