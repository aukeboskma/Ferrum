# Omgevingen

Een omgeving is een volledig losse Skipper op dezelfde server, zoals een Galaxy in AVEVA
System Platform. Bijvoorbeeld *productie*, *test met een PLC* en *simulatie*. Omgevingen
delen niets: geen templates, objecten, procesbeelden, IO, historie, gebruikers of deployments.

## Kiezen en maken

Open `/environments`, of klik op de naam van de omgeving boven in elk scherm. Elke omgeving
heeft een eigen poort (8444, 8445, ...) en je logt er apart in.

Met **Nieuwe omgeving** kies je een naam, een soort en de inhoud: leeg, of een kopie van een
bestaande omgeving. Een kopie bevat alles wat een engineer gemaakt heeft plus de accounts,
maar geen historie.

| Soort | PLC's |
|---|---|
| Simulatie | Geen. Skipper bootst elke PLC na. Een kopie draait direct. |
| Test | Echte PLC's. In een kopie staan ze uit tot je ze zelf aanzet. |
| Productie | Echte PLC's. In een kopie staan ze uit tot je ze zelf aanzet. |

## Simulatie

Een simulatie bereikt nooit een echte PLC. Voordat een driver start, vervangt de runtime het
PLC-adres door een nagebootste PLC in het eigen proces. Lukt dat niet, dan start de driver
niet. De soort ligt vast vanaf het maken en is in geen scherm te wijzigen. MQTT gaat niet mee
naar andere omgevingen. Let op: Python-scripts in templates draaien ook in een simulatie. Wat
ze via Skipper schrijven blijft in de simulatie, maar een script dat zelf een netwerkverbinding
opent wordt niet tegengehouden.

Wat je schrijft, lees je terug. Metingen (rol `analog` of `flow`, of een `REAL` die je niet
kunt schrijven) bewegen langzaam, tellers lopen op, de rest blijft staan. Kleppen, motoren,
fases en transfers reageren op hun commando's, zie [operating.md](operating.md). Na een herstart
begint het geheugen weer op nul.

### Zware belasting

Op `/simulation` (*Beheer > Belasting simulatie*, alleen in een simulatie) laat een engineer alle
waarden van alle gesimuleerde PLC's bij elke scan veranderen, desgewenst met een alarmstorm.
Zo zie je wat de server, de database en de schermen aankunnen. De belasting stopt vanzelf en zet
de simulatie daarna terug zoals ze was. Zie [performance.md](performance.md).

## Techniek

- De runtime die systemd start is de eerste omgeving. Een bestaande installatie wordt dat
  vanzelf, zonder wijziging. Hij start de andere als eigen proces, en herstart ze na een crash.
- Databases heten `<naam>_<omgeving>`, bijvoorbeeld `skipper_config_simulatie`. De databaserol
  heeft daarvoor eenmalig `CREATEDB` nodig; het scherm toont het commando als dat ontbreekt.
- **Verwijderen** haalt een omgeving uit de lijst. De databases blijven staan.
- Stopt de eerste omgeving, dan stoppen de andere ook. Zet productie daarom op een eigen server.
- Met `[redundancy]` staat het beheer van omgevingen uit.
