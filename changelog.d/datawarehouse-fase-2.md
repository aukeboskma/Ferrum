### Toegevoegd
- Datawarehouse fase 2 (`docs/datawarehouse.md`): soort en unit van elke tag uit het
  gedeployde model (`skipper-dwh --config --node`, een handmatige soort blijft staan,
  `kind <patroon> auto` geeft hem terug aan het model); stapstatistiek telt de tags van
  kleppen en motoren onder een unit mee.
- ISA-95-apparatuurdimensie `dim_equipment` met historie per versie (`rpt.equipment`).
- Alarmvoorvallen in `fact_alarm` uit `alarm_occurrence`, met unit, batch, gedeelde
  acceptatie, shelving en chattering; alarmcijfers per uur en unit volgens ISA-18.2
  (`rpt.alarm`, `rpt.alarm_kpi_hour`).
- Tijddimensie `dim_time` in de tijdzone van de fabriek en ploegen
  (`skipper-dwh shift set/list/remove`, `rpt.batch_shift`). Rapportviews versie 1.1.0.
