### Toegevoegd
- Pagina *Logs* (`/logs`, werkruimte Beheer, alleen engineers): de technische logs van alle VM's
  bij elkaar, met zoeken en filters op machine, service, tijd en ernst, meelopen met nieuwe regels,
  alle machines rond één moment en opslaan als bestand. `skipper-agent` leest het journaal van
  elke VM en gaat na een storing verder waar hij was. Bewaard: 14 dagen, hoogstens een miljoen
  regels per VM. Uitleg in `docs/logs.md`.

### Gewijzigd
- `skipper-agent` mag het journaal van de VM lezen (groep `systemd-journal`). PostgreSQL schrijft
  zijn log nu ook naar het journaal.
