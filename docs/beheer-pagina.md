# De beheerpagina

De beheer-VM heeft een eigen webpagina. Je ziet er of er een nieuwe versie van Skipper is en hoe het
met alle VM's gaat, en je werkt ze er bij. Opdrachten typen hoeft daar niet meer voor.

![De beheerpagina met een nieuwe versie en de lijst van VM's](images/beheer-pagina.png)

## Openen

De pagina komt mee met de gewone installatie. Heb je de beheer-VM al, geef dan nog één keer de oude
opdrachten:

```bash
cd ~/Skipper && git pull
sudo deploy/setup-manage.sh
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
| **Bijwerken** | `git pull`, `setup-manage.sh` en `skipper-fleet update` | Elk paar schakelt een keer om |
| **Alleen klaarzetten** | `git pull` en `setup-manage.sh` | Nee. Daarna verschijnt **Op alle VM's zetten** |
| **Ubuntu bijwerken** | `skipper-fleet os-update` | Elk paar schakelt een keer om. Bij een losse database staat er een waarschuwing |
| **Herstarten** | `skipper-fleet restart` | Alleen te zien als Ubuntu erom vraagt. Per VM, of alle tegelijk gevraagd en één voor één gedaan. Elk paar schakelt een keer om. Bij een losse database staat er een waarschuwing |
| **Herstarten** van de beheer-VM zelf | `skipper-fleet restart --self` | Nee. De pagina is even weg |
| **Omschakelen** | `skipper-fleet switch` | Ja, even |
| **Back-up**, **Toepassen**, **Demofabriek** | `skipper-fleet backup`, `apply`, `demo` | Zie [beheer-vm.md](beheer-vm.md) |

- Je ziet eerst wat er in de nieuwe versie verandert. Geïnstalleerd wordt precies die versie, ook als
  er intussen weer iets nieuws bij is gekomen.
- Bij een VM met een database staat hoeveel verbindingen in gebruik en nog vrij zijn. `skipper-fleet list`
  toont ze ook.
- Er loopt één opdracht tegelijk. Je kunt de pagina sluiten; het werk gaat door.
- Gaat er iets mis, dan staat de reden onderaan in het verslag. Lukt het daarna alsnog, ook in de
  terminal, dan staat dat erbij. **Verslag sluiten** haalt het van de pagina; onder *Wat er gedaan is*
  blijft de regel staan.
- Een VM verwijderen en een back-up terugzetten kan alleen op de beheer-VM zelf.

De pagina kijkt elke zes uur, en bij het starten, of er iets nieuws is. Ze installeert nooit iets
vanzelf.

## Proxmox-servers

![Twee Proxmox-servers met hun belasting en een paar waarschuwingen](images/beheer-proxmox.png)

### Koppelen

Kies **Proxmox-server koppelen** en geef het adres en het wachtwoord van `root` op die server. Is het een
cluster, dan komen de andere servers mee als ze hetzelfde wachtwoord hebben. Lukt er een niet, koppel die
dan apart.

Het wachtwoord wordt niet bewaard. Op de Proxmox-server komt een sleutel die alleen vanaf de beheer-VM
werkt en daar maar twee dingen kan: kijken hoe het gaat, en een nieuwe VM maken (met Ubuntu van internet
of van de updateserver). Een VM wijzigen, stoppen
of verwijderen kan er niet mee. Met **Ontkoppelen** gaat de sleutel weer weg.

### Belasting en fouten

Per server zie je processor en geheugen van de laatste 24 uur, hoe vol de opslag is en welke VM's het druk
hebben. Wijs een punt in de grafiek aan voor de waarde op dat moment. Bovenaan staat wat er mis is:

- een schijf die niet gezond is of bijna versleten, of een ZFS-pool met een fout;
- opslag die weg is of voor 85% vol, geheugen voor 90% vol, een processor die een uur lang erg druk is;
- een cluster zonder meerderheid, of een clusterserver die niet bereikbaar is;
- gestopte diensten, mislukte taken zoals een back-up, en meldingen van de kernel over de hardware, uit
  de laatste 24 uur.

De andere fouten uit het systeemlog staan eronder, in een lijst die je openklapt. De pagina vraagt dit
alleen op als ze open is. Ze stuurt geen bericht als er iets misgaat.

### Een VM maken

1. Kies bij een server **Nieuwe VM** en daarna de functie, bijvoorbeeld `hmi`. Naam, adres en grootte zijn
   dan al ingevuld.
2. **Controleren** kijkt of de naam en het adres vrij zijn en of het past. Het waarschuwt ook als de `a` en de
   `b` van een paar op dezelfde server komen.
3. **VM maken** maakt de VM met Ubuntu. Staat **Daarna meteen inrichten** aan, dan volgt vanzelf wat
   `skipper-fleet apply` doet.

Krijgt een database een kopie, dan horen daar meer VM's bij. Maak die eerst allemaal zonder ze in te richten,
en kies daarna **Toepassen**.

## Updateserver en zonder internet

Bij **Updateserver** maak je de VM die als enige nog internet nodig heeft, laat je alle VM's hun updates daar
halen en test je of dat werkt. Je ziet er ook wanneer hij voor het laatst iets van GitHub kreeg. Hoe het
zit met de firewall en de DMZ staat in [updateserver.md](updateserver.md).

De pagina kijkt op het adres waar de map `~/Skipper` vandaan komt: GitHub, of je eigen
[updateserver](updateserver.md). Daar komen dan ook de Ubuntu-updates vandaan en alles om een nieuwe
versie te bouwen.

Is er geen verbinding, dan staat dat op de pagina en werkt de rest gewoon.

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
| Proxmox weigert het wachtwoord | Het gaat om `root` van de Proxmox-server zelf. Mag `root` daar met een wachtwoord inloggen over SSH? |
| *Deze server heeft nog het vorige script* | Kies **Opnieuw koppelen**. Tot dan werkt alles nog zoals eerst |
| `skipper-fleet is al ergens anders bezig` | Iemand geeft een opdracht in een terminal, of de back-up loopt. Probeer het zo opnieuw |
| Bij Ophalen: `Not possible to fast-forward` | In `~/Skipper` is zelf iets gewijzigd. Kijk daar met `git status` |
