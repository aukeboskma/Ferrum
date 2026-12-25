### Toegevoegd
- MQTT-broker (Mosquitto) op een eigen VM: rol `mqtt` in `skipper-fleet`, versleuteld en met een
  account per sensor, camera of ander systeem (`skipper-fleet mqtt add`). Zie `docs/mqtt-broker.md`.
- Pagina **MQTT** (`/mqtt`) om in te stellen op welke broker Skipper waarden en alarmen publiceert,
  met een verbindingstest en de toestand per server. `[mqtt]` in het configuratiebestand geldt zolang er op
  de pagina niets is opgeslagen.
- Pagina Systeem: belasting van de broker (clients, berichten per seconde, weggegooide berichten, CPU en
  geheugen), en een systeemalarm als hij niet antwoordt.

### Gewijzigd
- Met meer paren PLC-servers publiceert elk paar een eigen `_alarms/summary/<paar>` en
  `_skipper/active/<paar>`. Eerst schreven ze over elkaar heen.
