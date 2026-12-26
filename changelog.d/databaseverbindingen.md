### Opgelost
- `skipper-fleet apply` stopte bij een opstelling met negen VM's, omdat PostgreSQL op `conf-1` geen vrije
  verbindingen meer had. De databases staan er nu 300 toe, en meer als er meer VM's zijn. Daarvoor herstart
  PostgreSQL een keer tijdens `apply`. Een hogere waarde die iemand zelf heeft gezet, blijft staan.
- Verbindingen van een VM die zonder stroom kwam, blijven niet meer twee uur bezet.
- De melding zegt nu dat er geen vrije verbindingen zijn, en niet meer dat versleutelen niet lukt.
- Bij het maken van een VM staan er geen honderd regels `transferred` meer in het verslag.

### Toegevoegd
- Systeemalarm als de verbindingen van een database opraken, vanaf 80 %.
