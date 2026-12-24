### Toegevoegd

- AVEVA-import: een DI-object dat zelf in de dump staat (ook een redundant DI-object met
  primaire en reservebron) wordt een PLC met de scantijden van zijn scangroepen, geen
  template. De import toont de primaire en reservebron.
- AVEVA-import: van een SQL-dataobject toont de import de tabel, de kolommen en een
  `INSERT`-opdracht voor een databaseverzoek. De verbindingsinstellingen worden geen
  attributen; de AVEVA-login (gebruiker en versleuteld wachtwoord) wordt nooit overgenomen.

### Opgelost

- AVEVA-import: regeleinden in scripts die de dump als `\n` schrijft, worden weer regeleinden.
- AVEVA-import: `stat` en `Stat` zijn één scangroep (AVEVA let niet op hoofdletters).
