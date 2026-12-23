### Toegevoegd

- **Scriptserver**: scripts op een eigen server of een paar, los van het lezen van PLC's en met de
  waarden van alle paren. Aan te zetten met `[config_db] scripts = true` of met de rol `script` van
  `skipper-fleet`, en te kiezen op het scherm *Servers*. Zie `docs/scriptserver.md`.
- Het geheugen van een script (`state`) blijft bewaard bij een omschakeling, een herstart en een
  deploy, met of zonder scriptserver. Bij het object is het te zien en leeg te maken.

### Gewijzigd

- Een script met de trigger *wijziging* start alleen nog bij een andere, goede waarde. Een tag die
  slecht wordt en met dezelfde waarde terugkomt, start het niet meer. Een wijziging tijdens een
  omschakeling start het daarna alsnog.
- Een deploy maakt `state` niet meer leeg.
