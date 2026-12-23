### Toegevoegd
- Centrale systeembewaking: `skipper-agent` op elke VM meldt CPU per core, geheugen, schijven,
  netwerk en de services van de rol aan een eigen database `skipper_monitor` op de
  configuratieserver. De runtime meldt elke omschakeling, fencing, periode van bufferen,
  verbroken PLC-verbinding en scriptfout met de oorzaak, ook als de database even weg is
  (buffer op schijf). Alles op de nieuwe pagina *Systeem* (`/system`). Uitleg in
  `docs/systeembewaking.md`.
- Scriptfouten met de tekst van de foute regel, wat de run startte en de templateversie; bij
  een time-out de regel waarop het script bleef hangen. Nieuw in scripts: `warn(...)` en
  `error(...)`.
