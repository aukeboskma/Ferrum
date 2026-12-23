### Toegevoegd
- Zware belasting in een simulatieomgeving (`/simulation`): elke waarde van elke gesimuleerde PLC
  verandert bij elke scan, desgewenst met een alarmstorm. De pagina toont wijzigingen en opslag per
  seconde, de wachtrij en het gebruik per core. Stopt vanzelf en zet de simulatie terug. Zie
  `docs/performance.md`.
- `deploy/tune-postgres.sh` stelt PostgreSQL in op veel schrijven. De installatiescripts doen dit
  vanzelf.

### Gewijzigd
- De historie wordt met maximaal vier verbindingen tegelijk weggeschreven, zodat de database meer
  cores gebruikt.
- Processchermen tekenen alleen wat echt verandert, verdeeld over beelden. Een vol scherm blijft
  daardoor bedienbaar. Verborgen lagen en vensters op de achtergrond kosten geen rekentijd.

### Opgelost
- Veel tags in één PLC kostten onnodig veel rekentijd bij elke scan.
- Bij een afgebroken databaseverbinding kon een blok historie verloren gaan dat al als opgeslagen
  was geteld.
- De schermeditor opende niet bij meer dan ongeveer 100.000 tags.
