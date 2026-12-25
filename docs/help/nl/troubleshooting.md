# Als er iets niet klopt

Kijk eerst rechtsboven naar de **naam van de omgeving**. In een simulatie zijn de waarden niet echt.

## Op het scherm

| Wat je ziet | Wat het betekent | Wat je doet |
|---|---|---|
| De alarmregel is paars | Dit scherm heeft geen verbinding met de server; de lijst is oud | Controleer het netwerk van deze pc. Het herstelt vanzelf |
| Een rode balk *Geen verbinding met …* | Een serverpaar antwoordt niet. De waarden van die PLC's zijn oud en je kunt ze niet bedienen | Waarschuw een engineer |
| Waarden zijn gemarkeerd als niet goed | Skipper kan de PLC of het adres niet lezen | Engineer: open `/diagnostics` |
| *Status van deze server* of *Deze server toont geen schermen* | Je hebt het adres geopend van een server die alleen PLC's leest | Open het adres van de schermserver; de statuspagina verwijst ernaar |
| Er ontbreekt een beeld | Het is nog niet vrijgegeven | Vraag een engineer |
| Een commando wordt geweigerd | De melding zegt waarom | Zie [Een knop is grijs of weigert](displays.md#een-knop-is-grijs-of-weigert) |
| *Te vaak een verkeerd wachtwoord* | Vijf verkeerde wachtwoorden | Wacht vijf minuten |

**Weet je niet zeker of een commando is aangekomen?** Kijk dan eerst naar de installatie. Skipper herhaalt
een commando nooit vanzelf.

## Voor engineers

### Een PLC geeft geen waarden

1. `/diagnostics`: is er verbinding? Zijn alleen sommige tags slecht, dan klopt het adres van die tags
   niet of staat het datablok niet in de PLC.
2. Staat de PLC in Skipper aan (*Actief*), en heb je gedeployd na de laatste wijziging?
3. Controleer het adres, rack en slot. Een S7-300 heeft meestal slot 2, een S7-400 slot 3.
4. Kan de server de PLC bereiken? Voor S7 is dat TCP-poort 102. Vanuit een ander VLAN moet de firewall dat
   toestaan.
5. Zijn alle verbindingen van de PLC bezet? Sluit andere programma's die verbonden zijn.

### Ik heb iets gewijzigd en zie er niets van

| Je wijzigde | Nog nodig |
|---|---|
| een object, template of PLC | opslaan **en** deployen |
| een beeld, symbool of faceplate | opslaan **en** vrijgeven |
| een beeld in een pakket | het pakket publiceren |
| een formule | opslaan en deployen |

### Een script doet niets

Open `/system` en zoek op de naam van het script. Daar staat de regel die fout ging. Een script dat te lang
duurde, staat uit tot de volgende deploy.

### Er zit een gat in de trend

Een grijs gearceerd vlak: op dat moment verzamelde geen enkele server gegevens. Op `/system` staat waarom.
Een rechte lijn is geen gat: de waarde veranderde niet meer dan de deadband.

## Om hulp vragen

Maak een [screenshot](messages-and-screenshots.md) met **F8**. Daar staan het beeld, de tijd en de omgeving
op. Vertel erbij wat je vlak daarvoor deed.
