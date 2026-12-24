### Toegevoegd
- Een updateserver voor een omgeving zonder internet: één VM in de DMZ waar de andere VM's Ubuntu,
  TimescaleDB, Rust en Skipper vandaan halen. Koppelen met `skipper-fleet update-server`; zie
  `docs/updateserver.md`.
- De beheerpagina zegt het als de updateserver GitHub niet kan bereiken.
