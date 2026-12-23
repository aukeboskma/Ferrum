### Toegevoegd
- De configuratiedatabase en de historian kunnen een kopie hebben op een tweede VM, die het bij
  uitval vanzelf overneemt (`skipper-fleet`, namen op `a` en `b`). Zie `docs/databases-dubbel.md`.
- `[redundancy] votes`: drie stemmen kiezen welke server van een paar actief is, in plaats van de
  configuratiedatabase. PLC's worden doorgelezen als die database uitvalt.
- Een databaseverbinding mag twee servers noemen (`host=a,b`). Skipper neemt de actieve.

### Opgelost
- Valt de historian tegelijk met de actieve server uit, dan houdt de reserve de alarmlijst met
  bevestigingen, en worden open batches niet opnieuw gestart.
- Een databaseserver die zonder bericht wegvalt, wordt na enkele seconden opgemerkt.
- De systeembewaking op de VM met de configuratiedatabase kan nu ook zijn eigen meldingen opslaan.
