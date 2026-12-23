### Toegevoegd
- Eén pakket (`.deb`) voor alle servers en `skipper-fleet` op een eigen beheer-VM: VM's vanaf een
  sjabloon inrichten met een rol per VM (configuratie, historian, PLC-server, datawarehouse),
  de staat van alles bekijken en alles bijwerken met de reserve eerst. Is een server met de
  nieuwe versie niet gezond, dan gaat hij terug en blijft de actieve server ongemoeid.
  Dagelijkse back-up van configuratie en audit trail. Stappen in `docs/beheer-vm.md`.
