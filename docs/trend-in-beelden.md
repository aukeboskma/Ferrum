# Trend in procesbeelden en faceplates

Dezelfde trend als de trendtool (`/trend`), klein genoeg voor een procesbeeld of een
tabblad van een faceplate. De code staat in `web/trend-embed.js` (`/trend-embed.js`,
rol `viewer`) en gebruikt de API van de trendtool.

Een **trend** (`trend`) tekent historie uit de historian zoals de trendtool: getrapte
lijnen, digitale tags als balk, alarmgrenzen gestippeld en `step` (een stap- of
statustag) als gekleurde achtergrond met de staptekst. Met `object` mogen `tags` en
`step` attribuutnamen zijn (`TT.PV` wordt `FT01.TT.PV`). Live ververst elke 10 s (1 min
bij meer dan een dag) en alleen als de trend zichtbaar is. Knoppen 1 u / 8 u / 1 d / 7 d
kiezen de periode, *Openen in Trend* opent dezelfde pennen in de trendtool.

## Beeldelement `trend`

```json
{ "id": "e2", "type": "trend", "layer": "proces", "x": 30, "y": 70, "w": 660, "h": 330,
  "object": "FT01", "tags": ["TT.PV", "AT.PV", "XV_IN.Open"], "step": "Step", "span_s": 28800 }
```

| Veld     | Betekenis                                                            |
|----------|----------------------------------------------------------------------|
| `object` | optioneel: `tags` en `step` mogen dan attribuutnamen zijn            |
| `tags`   | pennen; feiten krijgen een lijn, digitale en statustags een balk     |
| `step`   | stap- of statustag als achtergrond met staptekst                     |
| `span_s` | periode in seconden (standaard 3600)                                 |
| `live`   | verversen (standaard aan)                                            |

In de editor staat het element als voorbeeld met een stippelkader; tekenen met de knop
*Trend* in de werkbalk, eigenschappen onder het kopje *Pennen*.

## Faceplate-control `trend`

```json
{ "id": "c12", "type": "trend", "inline": true, "attrs": ["Level", "Temp", "Empt_StepNo"],
  "step": "Fill_StepNo", "span_s": 28800, "height": 200 }
```

Met `inline: true` toont het control de grafiek in de faceplate (het tabblad *Grafiek* van
TP Tank en TP Lijn), met dezelfde velden als het beeldelement `trend`; zonder `inline`
blijft het een knop naar de trendtool.

De ingebouwde faceplates TP Tank en TP Lijn hebben een tabblad *Grafiek* (tank: niveau,
temperatuur, stap legen, met stap vullen als achtergrond; lijn: materiaal en batch-id met
de productiestap als achtergrond).
