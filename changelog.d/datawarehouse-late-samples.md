### Opgelost
- Datawarehouse: samples die 2 tot 5 minuten te laat bij de historian binnenkwamen, konden in
  de uurwaarden ontbreken. `skipper-dwh` laadt een uur nu 6 minuten na afloop (`--lag-s`
  standaard 360, was 120), langer dan de 5 minuten waarna de historian een sample als laat
  noteert; bij een kortere `--lag-s` volgt een waarschuwing.
