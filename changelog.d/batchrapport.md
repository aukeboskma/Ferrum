### Toegevoegd
- Batchrapport (`/batches`): per batch de stappen met tijden, pauzes, alarmen, bedieningen,
  notities, trends en de andere batches van hetzelfde work-ID, ook als PDF (PDF/A) in de
  taal van de gebruiker. De trends zijn te kiezen en per template op te slaan.
- `skipper step7 --units` koppelt lijnen en productie-units (`TP_Lijn`, `TP_Unit`) aan hun
  WorkID, BatchID en stap, zodat de runtime hun batches vastlegt.

### Gewijzigd
- Bouwen vraagt nu Rust 1.92 of nieuwer (was 1.85).
