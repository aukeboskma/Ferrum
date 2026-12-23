### Gewijzigd
- Het product heet voortaan Skipper in plaats van Ferrum: schermen, documentatie, commando's
  (`skipper`, `skipper-runtime`, …), services, mappen, databases, variabelen (`SKIPPER_…`) en de
  Windows-client. `deploy/ferrum-naar-skipper.sh` zet een bestaande installatie om met behoud van
  alle gegevens, zie [docs/ferrum-naar-skipper.md](docs/ferrum-naar-skipper.md). In regels van
  vóór deze versie is de naam ook aangepast.
- MQTT: het standaardprefix is `skipper` en de status van de servers staat onder
  `<prefix>/_skipper/…`. Een omgezette installatie houdt het prefix dat zij had.

### Toegevoegd
- Logo in de kop van de schermen, op de inlogpagina, in het tabblad van de browser en in de
  Windows-client. De bestanden staan in `assets/`.

### Opgelost
- `skipper-dwh` startte niet op een machine met `SKIPPER_CONFIG_DB` maar zonder
  `SKIPPER_DWH_NODE`, zoals na `install-test-ubuntu.sh`. Zonder node telt nu elke node mee die
  een deployment heeft.
