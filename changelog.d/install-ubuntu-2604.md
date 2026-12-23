### Toegevoegd
- `deploy/setup-demo-screen.sh`: Skipper met een gesimuleerde PLC en een eerste gebruiker in
  één stap, zonder echte PLC. Stappenplan in `docs/installatie-ubuntu.md`.

### Gewijzigd
- `deploy/install-test-ubuntu.sh` werkt ook op Ubuntu 26.04: het gebruikt de PostgreSQL- en
  Rust-versie van Ubuntu zelf, gaat verder zonder TimescaleDB als daar geen pakket voor is, en
  voegt swap toe op een machine met weinig geheugen.

### Opgelost
- Livescherm: de lijst met tags en de objectweergave stopten bij de eerste aan/uit-waarde.
