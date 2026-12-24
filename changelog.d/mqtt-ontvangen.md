### Toegevoegd
- Waarden ontvangen via MQTT, bijvoorbeeld van slimme sensoren en camera's. Kies bij een
  nieuw apparaat de *Soort apparaat* *MQTT (ontvangen)*. Met *Meeluisteren en tags kiezen…*
  zie je wat er op de broker langskomt en zet je het in de I/O-lijst. Adressen zoals
  `mqtt:hal1/sensor3#temperatuur` gaan in dezelfde velden als een STEP 7-adres. Een sensor die
  te lang niets zendt, krijgt een slechte kwaliteit. Zie `docs/mqtt-receive.md`.
