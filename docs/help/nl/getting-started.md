# Aan de slag

## Inloggen

Open het adres van Skipper in de browser, bijvoorbeeld `https://scada.example.com:8443`, en log in met
je gebruikersnaam en wachtwoord. Werkt jullie fabriek met Windows-accounts, dan zijn dat je naam en
wachtwoord van Windows.

- Na vijf verkeerde wachtwoorden is de naam vijf minuten geblokkeerd.
- **Uitloggen** staat rechtsboven naast je naam. Log op een gedeelde pc uit als je weggaat: alles wat
  er gebeurt, wordt vastgelegd op de naam die is ingelogd.

## Wat je mag

| Rol | Mag |
|---|---|
| Kijker | beelden, alarmen, trends en rapporten bekijken, maar niets wijzigen |
| Operator | ook bedienen: commando's geven, alarmen accepteren, waarden invullen |
| Engineer | ook bouwen en beheren: objecten, beelden, gebruikers, servers |

Een engineer kan per persoon een uitzondering maken, zie [Gebruikers en rechten](users-and-rights.md).

## De weg vinden

De knop linksboven laat zien in welke werkruimte je bent. Klik erop om naar een andere te gaan.

![Met de knop linksboven open je de lijst met werkruimtes](../../images/workspaces.png)

| Werkruimte | Waarvoor |
|---|---|
| Bediening | de fabriek zien en bedienen |
| Analyse | terugkijken: trends, batches, gebeurtenissen |
| Recepten | recepten en parameters van de PLC |
| Ontwikkelen | objecten, beelden en scripts maken |
| Beheer | servers, gebruikers en instellingen |

Naast de knop staan de schermen van die werkruimte. Je ziet alleen wat je mag openen.

## De rondleiding

Klik linksonder op **Rondleiding**. Kies *Dit scherm* of *Skipper in het algemeen*. Het scherm wordt
grijs, behalve het deel waar de uitleg over gaat.

![De rondleiding wijst het menu van de demofabriek aan](../../images/tour.png)

- Met **Volgende** en **Vorige**, of met de pijltjestoetsen, ga je door de stappen. **Overslaan** of
  Esc stopt.
- Je ziet alleen stappen over wat je zelf mag gebruiken.
- De rondleiding bedient nooit iets. De alarmregel blijft in beeld en een nieuw alarm stopt de
  rondleiding.

## Wat er op elk scherm staat

- **Alarmregel** onder de balk: het nieuwste alarm. Zie [Alarmen](alarms.md).
- **Naam van de omgeving** rechtsboven, zoals *Productie* of *Simulatie*. Kijk daar altijd naar voordat
  je gaat bedienen.
- **?** of **F1**: hulp bij dit scherm, in een eigen tabblad.
- **Camera** of **F8**: een [screenshot](messages-and-screenshots.md).
- **Taal**: je keuze wordt in deze browser onthouden.

## Je wachtwoord wijzigen

Open `/users`, kies **Mijn wachtwoord wijzigen** en typ het huidige en het nieuwe wachtwoord, van
minstens 8 tekens. Een Windows-wachtwoord wijzig je in Windows.
