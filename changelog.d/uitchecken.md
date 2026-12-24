### Toegevoegd
- Uitchecken van objecten, templates en PLC's in de ontwikkelomgeving, zodat er maar één persoon
  tegelijk een object wijzigt. Met inchecken, ongedaan maken en overnemen, zie
  `docs/ontwikkelomgeving.md`.

### Gewijzigd
- Een object, template of PLC opent alleen-lezen tot je het uitcheckt. `POST /api/eng/save`
  weigert een wijziging van een object dat je niet hebt uitgecheckt; met `"take": true` (voor
  imports) alleen als een ander het heeft.
