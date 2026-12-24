### Opgelost
- Trendtool: een periode waarin geen server gegevens verzamelde, trok een vlakke lijn alsof er
  gemeten was. De runtime legt nu vast wanneer hij verzamelt (`collect_span` in de historian,
  `src/collecting.rs`) en de trend (ook in procesbeelden) toont de tijd daarbuiten als gat.
  Waarden die door deadband-logging lang gelijk blijven, worden geen gat.
