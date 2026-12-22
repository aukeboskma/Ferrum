### Toegevoegd
- Inloggen via een sessie: inlogscherm `/login`, sessiecookie (`HttpOnly`,
  `SameSite=Strict`, met HTTPS `Secure`) en een knop *Uitloggen* op elk scherm. Sessies
  staan ook in de configuratiedatabase (tabel `app_session`), zodat bedienaars bij failover
  of herstart ingelogd blijven. Instelbaar met `[api] session_idle_minutes` en
  `session_max_hours`.

### Beveiliging
- Na 5 verkeerde wachtwoorden binnen 10 minuten is inloggen met die gebruikersnaam 5
  minuten geblokkeerd. Elke inlogpoging en elk uitloggen komt in de audit trail.
- Een nieuw wachtwoord of een uitgeschakeld of verwijderd account beëindigt de sessies
  van die gebruiker.
- De browser toont geen eigen wachtwoordvenster (Basic auth) meer; scripts kunnen Basic
  auth blijven gebruiken.
