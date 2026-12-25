# Omgevingen

Een omgeving is een volledig losse Skipper op dezelfde server, zoals een Galaxy in AVEVA
System Platform. Bijvoorbeeld *productie*, *test met een PLC* en *simulatie*. Omgevingen
delen niets: geen templates, objecten, procesbeelden, IO, historie, gebruikers of deployments.

## Kiezen en maken

Open `/environments`, of klik op de naam van de omgeving boven in elk scherm. Elke omgeving
heeft een eigen poort (8444, 8445, ...) en je logt er apart in.

Met **Nieuwe omgeving** kies je een naam, een soort en de inhoud: leeg, of een kopie van een
bestaande omgeving. Een kopie bevat alles wat een engineer gemaakt heeft plus de accounts,
maar geen historie. Ook berichten, e-mailinstellingen en de Windows-client gaan niet mee.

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

## Meerdere VM's

Met [skipper-fleet](beheer-vm.md) beheer je extra omgevingen op de [schermserver](schermserver.md). Is er een
[ontwikkelserver](ontwikkelserver.md), dan draaien ze daar; lees dan hieronder *ontwikkelserver* voor
*schermserver*.

- Geef de commando's die het scherm toont op `conf-1` **en** op `hist-1`.
- Een extra omgeving draait als extra proces op de schermserver zelf. Je kunt er daarom alleen een
  **simulatie** maken. Een schermserver heeft geen reserve en hoort geen PLC's te lezen. Voor een test
  met echte PLC's gebruik je een aparte Skipper.
- De configuratie en audit trail van extra omgevingen zitten in de back-up van skipper-fleet. De lijst
  met omgevingen niet: die staat op de schermserver, in `/var/lib/skipper/environments`.
- De schermserver moet bereikbaar zijn op poort 8444 en hoger.

## Techniek

- De runtime die systemd start is de eerste omgeving. Een bestaande installatie wordt dat
  vanzelf, zonder wijziging. Hij start de andere als eigen proces, en herstart ze na een crash.
- Databases heten `<naam>_<omgeving>`, bijvoorbeeld `skipper_config_simulatie`. De databaserol
  heeft daarvoor eenmalig `CREATEDB` nodig op elke databaseserver. Ontbreekt dat, dan toont
  **Nieuwe omgeving** per server het commando. Voor de bestaande omgeving is het niet nodig.
- **Verwijderen** haalt een omgeving uit de lijst. De databases blijven staan.
- Stopt de eerste omgeving, dan stoppen de andere ook. Zet productie daarom op een eigen server.
- Met `[redundancy]` staat het beheer van omgevingen uit.
