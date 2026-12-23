### Toegevoegd
- AVEVA-import: meerdere dumpbestanden tegelijk (unit en contained objecten apart
  geëxporteerd), in `/eng` en `skipper aveva a.csv b.csv`.
- AVEVA-import: voorstel om templates met precies dezelfde attributen samen te voegen
  (bijvoorbeeld één template per transfer), met één klik.
- AVEVA-import: stap-teksten uit tekstarrays (`StepNum_Steps`) naar de stap-tekstcatalogus.
- AVEVA-import: adrespatronen met een tweede en derde DB (`db2`/`base2`, `db3`/`base3`).

### Opgelost
- AVEVA-import van echte Galaxy-dumps: kolomnamen met type (`Level(MxFloat)`) en lege
  UDA-definities gaven geen attributen; contained templates (`$Unit.Fase`), discrete alarmen
  zonder `.Alarmed`, bitnummers met twee cijfers (`X14.03`), `IODevice`, scripts zonder code
  en scriptinstellingen worden nu herkend.
- Gebieden tellen niet meer mee bij de controle op de tagnaamconventie.
