# Changelog

Alle noemenswaardige wijzigingen in Ferrum staan in dit bestand.
Het formaat volgt [Keep a Changelog](https://keepachangelog.com/nl/1.1.0/) en Ferrum
gebruikt [Semantic Versioning](https://semver.org/lang/nl/).

## [Unreleased]

### Toegevoegd
- Rust-workspace met `ferrum-core` (waarden, kwaliteit, samples, SemVer-hulpfuncties).
- `ferrum-s7`: S7Comm-driver voor S7-300/400 met STEP 7-adressen (Engels en Duits),
  leesoptimalisatie, echte bit-writes, per-item foutafhandeling, scan groups,
  automatisch herverbinden en statusinformatie.
- `ferrum-s7` CLI om de driver tegen een echte PLC te testen (`info`, `read`, `write`, `poll`, `bench`).
- Gesimuleerde PLC (`cargo run -p ferrum-s7 --example simulator`).
- `ferrum-historian`: procesdata naar PostgreSQL, TimescaleDB-hypertable met compressie
  als die extensie er is; bulk-writes met `COPY BINARY`, buffer bij databasestoring,
  ruwe en geaggregeerde queries.
- `ferrum-audit`: audit trail in een aparte database, append-only (trigger) met
  SHA-256-hashketen en verificatie.
- `ferrum-logger`: datalogger-service (PLC's naar historian, systeemgebeurtenissen naar
  audit), TOML-configuratie met CSV-import van tags, systemd-unit.
- CI met rustfmt, clippy en tests (inclusief PostgreSQL/TimescaleDB).
