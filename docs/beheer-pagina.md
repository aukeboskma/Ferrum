# De beheerpagina

De beheer-VM heeft een eigen webpagina. Je ziet er of er een nieuwe versie van Skipper is en hoe het
met alle VM's gaat, en je werkt ze er bij. Opdrachten typen hoeft daar niet meer voor.

![De beheerpagina met een nieuwe versie en de lijst van VM's](images/beheer-pagina.png)

## Openen

De pagina komt mee met de gewone installatie. Heb je de beheer-VM al, geef dan nog één keer de oude
opdrachten:

```bash
cd ~/Skipper && git pull
sudo deploy/setup-beheer.sh
sudo skipper-fleet update
```

Aan het eind van de tweede opdracht staat het adres, bijvoorbeeld `https://192.168.1.60/`. Typ de
`https://` erbij. De browser waarschuwt de eerste keer voor het certificaat, net als bij de andere
schermen van Skipper.

Log in met de naam en het wachtwoord waarmee je ook op de beheer-VM zelf inlogt.

## Wat je er kunt

| Knop | Zelfde als | Merkt de fabriek er iets van? |
|---|---|---|
| **Nu kijken** | `git fetch` | Nee |
| **Bijwerken** | `git pull`, `setup-beheer.sh` en `skipper-fleet update` | Elk paar schakelt een keer om |
| **Alleen klaarzetten** | `git pull` en `setup-beheer.sh` | Nee. Daarna verschijnt **Op alle VM's zetten** |
| **Ubuntu bijwerken** | `skipper-fleet os-update` | Elk paar schakelt een keer om. Bij een losse database staat er een waarschuwing |
| **Omschakelen** | `skipper-fleet switch` | Ja, even |
| **Back-up**, **Toepassen**, **Demofabriek** | `skipper-fleet backup`, `apply`, `demo` | Zie [beheer-vm.md](beheer-vm.md) |

- Je ziet eerst wat er in de nieuwe versie verandert. Geïnstalleerd wordt precies die versie, ook als
  er intussen weer iets nieuws bij is gekomen.
- Er loopt één opdracht tegelijk. Je kunt de pagina sluiten; het werk gaat door.
- Gaat er iets mis, dan staat de reden onderaan in het verslag.
- Een VM maken of verwijderen en een back-up terugzetten kan alleen op de beheer-VM zelf.

De pagina kijkt elke zes uur, en bij het starten, of er iets nieuws is. Ze installeert nooit iets
vanzelf.

## Zonder internet

De pagina kijkt op het adres waar de map `~/Skipper` vandaan komt. Dat is nu GitHub. Komt er later een
eigen updateserver, dan verander je alleen dat adres:

```bash
cd ~/Skipper && git remote set-url origin <adres op de updateserver>
```

Is er geen verbinding, dan staat dat op de pagina en werkt de rest gewoon. Voor het bouwen van een
nieuwe versie en voor Ubuntu-updates heeft de beheer-VM nog wel een bron nodig voor de pakketten.

## Wie erin mag

- Alleen gebruikers van de beheer-VM die `sudo` mogen gebruiken. Iemand toegang geven:
  `sudo adduser eva` en `sudo adduser eva sudo`. Intrekken: `sudo deluser eva sudo`; dat werkt meteen,
  ook als iemand nog ingelogd is.
- Na een kwartier vraagt een knop die iets verandert opnieuw om je wachtwoord. Na acht uur log je
  opnieuw in.
- Na vijf verkeerde wachtwoorden moet dat adres vijf minuten wachten.
- Zet de pagina niet open naar internet.

Onder **Wat er gedaan is** staat wie wat deed, wanneer en met welk resultaat. Ook wat iemand in de
terminal met `skipper-fleet` doet en de back-up van elke nacht staan erin. Deze lijst staat op de
beheer-VM, in `/var/lib/skipper-fleet/history.jsonl`, en niet in de audit trail van Skipper: ze moet
ook werken als de databases uitstaan.

## Hoe het werkt

Het deel dat op het netwerk luistert (`skipper-manage-web`) heeft geen rechten en geeft vragen alleen
door. Een tweede deel (`skipper-manage`) controleert wie het vraagt en start alleen de opdrachten uit
een vaste lijst. Elke opdracht draait apart, zodat een update ook de pagina zelf kan vernieuwen.

## Als het niet werkt

| Wat je ziet | Kijk hier |
|---|---|
| De pagina opent niet | Staat er `https://` voor het adres? Op de beheer-VM: `systemctl status skipper-manage skipper-manage-web` |
| Naam of wachtwoord klopt niet | Heeft je gebruiker een wachtwoord (`sudo passwd naam`) en mag hij `sudo` gebruiken? |
| `skipper-fleet is al ergens anders bezig` | Iemand geeft een opdracht in een terminal, of de back-up loopt. Probeer het zo opnieuw |
| Bij Ophalen: `Not possible to fast-forward` | In `~/Skipper` is zelf iets gewijzigd. Kijk daar met `git status` |
