# Gebruikers en rechten
<!-- screens: /users /rights /directory -->

## Een gebruiker toevoegen

1. Open *Gebruikers* (`/users`) en klik op **+ Nieuwe gebruiker**.
2. Vul de naam in en een wachtwoord van minstens 8 tekens.
3. Kies de rol:

| Rol | Mag |
|---|---|
| Kijker | alleen kijken |
| Operator | de installatie bedienen, trends, recepten en parameters bekijken |
| Onderhoud | apparaten met de hand bedienen, storingen resetten, alarmen onderdrukken en terugmelding simuleren; geen fases, recepten of parameters |
| Teamleider | wat een operator mag, en recepten en parameters wijzigen en berichten schrijven |
| Engineer | alles |

Geef iedereen een eigen account. Anders zie je in de audit trail niet wie iets heeft gedaan.

Is er iemand weg? Zet het account uit of verwijder het. Dat werkt meteen, ook als diegene nog is
ingelogd.

![Gebruikers](../../images/users.png)

## Wie mag wat

*Rechten* (`/rights`) toont per functie, zoals kleppen bedienen of recepten wijzigen, welke rollen dat
mogen. **Uitzondering voor gebruiker toevoegen** maakt verschil voor één persoon. Bij
**Bevestiging minimaal** kies je of een wachtwoord of een tweede persoon nodig is.

Een wijziging werkt binnen tien seconden.

## Windows-accounts

Op *Windows-accounts* (`/directory`) koppel je groepen in Active Directory aan een rol. Mensen loggen dan
in met hun naam en wachtwoord van Windows. Met **Testen** probeer je de instellingen voordat je ze
opslaat.

> Houd altijd één engineer op de pagina *Gebruikers* zelf. Dat account werkt ook als het Windows-domein
> niet bereikbaar is.

Meer, in het Engels: [Commando's en rechten](../../operating.md) ·
[Windows-accounts](../../windows-accounts.md).
