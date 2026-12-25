# Gebruikers en rechten
<!-- screens: /users /roles /rights /directory -->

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

## Rollen per afdeling

Een operator mag de hele installatie bedienen. Wil je dat per afdeling regelen, maak dan eigen rollen
op *Rollen* (`/roles`).

1. Klik op **+ Nieuwe rol** en geef een naam, bijvoorbeeld *Operator ontvangst*.
2. Kies op welke rol die lijkt. De nieuwe rol krijgt dezelfde functies.
3. Kies wat de rol mag in de rest van de installatie en sla op.
4. Kies in de tabel per area wat de rol mag, en klik op **Opslaan**.
5. Geef op *Gebruikers* iemand deze rol. Hij staat onderaan in de lijst met rollen.

| Keuze | Betekenis |
|---|---|
| Bedienen | commando's geven, alarmen accepteren en shelven, recepten van die units wijzigen; als de rol die functie heeft |
| Alleen kijken | alles zien, maar geen knop werkt |
| Niet zichtbaar | geen objecten, waarden, alarmen, trends, batches en recepten van die area |

De keuze voor een area geldt voor alles eronder. Moet één tank anders? Vul de naam in bij *Object* en klik
op **Plek toevoegen**. Een beeld met alleen objecten die iemand niet mag zien, verdwijnt uit het menu.

Ook de vaste rollen, zoals *Operator*, kun je per area instellen. Een engineer ziet en bedient altijd
alles. Een commando dat om een tweede persoon vraagt, vraagt iemand die daar ook mag bedienen.

![Rollen](../../images/roles.png)

## Wie mag wat

*Rechten* (`/rights`) toont per functie, zoals kleppen bedienen of recepten wijzigen, welke rollen dat
mogen. Eigen rollen staan er ook bij; zonder eigen keuze volgen ze de rol waarop ze lijken.
**Uitzondering voor gebruiker toevoegen** maakt verschil voor één persoon. Bij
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
