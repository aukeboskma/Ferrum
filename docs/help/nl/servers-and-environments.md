# Servers en omgevingen
<!-- screens: /dashboard /system /logs /diagnostics /nodes /environments /simulation -->

## Draait alles?

| Pagina | Vraag waar hij antwoord op geeft |
|---|---|
| *Dashboard* (`/dashboard`) | Is alles gezond? In één oogopslag |
| *Systeem* (`/system`) | Wat gebeurde er, en waarom? |
| *Diagnose* (`/diagnostics`) | Antwoordt deze PLC, en hoe snel? |
| *Logs* (`/logs`) | Wat schreef een server precies op? |

Begin bij *Systeem*. Daar staat elke omschakeling, verbroken verbinding en mislukt script met de oorzaak
in gewone taal. De logs heb je alleen nodig voor wat daarachter zit.

![Dashboard](../../images/dashboard.png)

Met **Grenswaarden en alarmen…** op *Systeem* stel je in wanneer Skipper alarm geeft over zichzelf,
bijvoorbeeld bij een schijf die vol raakt.

## Als er een server uitvalt

Een paar heeft een actieve server en een reserve. Valt de actieve uit, dan neemt de reserve het binnen
een paar seconden vanzelf over. Je ziet dat op het *Dashboard* en als alarm.

Voor onderhoud schakelt een engineer zelf om met de knop **Omschakelen naar …** op het *Dashboard*, met
een tweede klik om te bevestigen. Het lezen van de PLC's pauzeert dan een paar seconden.

Is de historiedatabase weg, dan bewaren de servers de waarden op hun eigen schijf en sturen ze die later
na.

## Welke server leest welke PLC

Op *PLC's per serverpaar* (`/nodes`) verdeel je de PLC's over de servers. Een wijziging werkt na de
volgende deploy.

## Omgevingen

Een omgeving is een eigen Skipper, met eigen objecten, beelden, gebruikers en historie. De naam staat
rechtsboven op elk scherm.

| Soort | PLC's |
|---|---|
| Productie | de echte |
| Test | echte, bijvoorbeeld een test-PLC |
| Simulatie | geen: Skipper bootst ze na. Niets wat je doet komt in de fabriek |

Op *Omgevingen* (`/environments`) maak je met **Nieuwe omgeving** een kopie van een bestaande. Een
simulatie als kopie van productie is de plek om te oefenen en dingen uit te proberen.

In een simulatie laat *Belasting simulatie* (`/simulation`) alle waarden tegelijk veranderen, om te zien
wat de servers aankunnen.

Meer: [Systeembewaking](../../systeembewaking.md) · [Dashboard](../../dashboard.md) ·
[Omgevingen](../../omgevingen.md) · [Servers en updates](../../beheer-vm.md). In het Engels:
[Logs](../../logs.md) · [Diagnose](../../diagnostics.md).
