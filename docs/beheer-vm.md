# Een VM per functie, beheerd vanaf één beheer-VM

Elke VM heeft één taak. Op allemaal staat hetzelfde Skipper-pakket; de *rol* bepaalt wat een VM
doet. Je logt alleen in op de **beheer-VM**. Vandaar richt je de andere VM's in, zie je of alles
draait en werk je alles bij, met steeds de reserve eerst.

```text
                       manage-1   (inrichten, bijwerken, back-up)
                          │
      ┌─────────┬─────────┼─────────┬─────────┐
   conf-1    hist-1    plc-1a    plc-1b     dwh-1
```

Bijwerken, back-ups en omschakelen kan ook in de browser: zie [De beheerpagina](beheer-pagina.md).

Hebben de VM's geen internet, maak dan eerst een [updateserver](updateserver.md).

Valt de beheer-VM uit, dan draait de rest gewoon door. Je kunt dan alleen even niets bijwerken.

| Rol | Taak | Voorbeeld van een naam |
|---|---|---|
| `conf` | Configuratie, audit trail en de keuze welke server actief is | `conf-1` |
| `hist` | Historian: meetwaarden, alarmjournaal en batches | `hist-1` |
| `mqtt` | Broker voor MQTT: sensoren, camera's en andere systemen, zie [mqtt-broker.md](mqtt-broker.md); niet verplicht | `mqtt-1` |
| `plc` | PLC's lezen, alarmen, scripts en het bedienscherm | `plc-1a` en `plc-1b` |
| `script` | De scripts, los van het lezen van PLC's ([uitleg](scriptserver.md)); niet verplicht | `script-1a` en `script-1b` |
| `hmi` | Schermserver: waarden en alarmen van alle PLC-servers samen op één scherm | `hmi-1` |
| `ide` | Ontwikkelen, los van de operators ([uitleg](ontwikkelserver.md)); niet verplicht | `ide-1` |
| `dwh` | Datawarehouse, met een eigen database | `dwh-1` |
| `plc-sim` | Gesimuleerde PLC's, alleen om te testen | `plc-sim` |
| `witness` | De derde stem bij databases met een kopie, zie [databases-dubbel.md](databases-dubbel.md) | `witness-1` |
| `db` | `conf` en `hist` op één VM, voor een kleine test | `db-1` |

**Oude namen:** `beheer-1`, `scherm-1` en `stem-1` heten nu `manage-1`, `hmi-1` en `witness-1`. VM's die je
al hebt, houden hun naam en blijven gewoon werken. Een volgende schermserver naast `scherm-1` heet `hmi-2`.
Ook `sudo deploy/setup-beheer.sh` werkt nog; dat heet nu `setup-manage.sh`.

Er kunnen meer paren PLC-servers zijn, zoals `plc-2a` met `plc-2b`. Welk paar welke PLC leest,
kies je in Skipper: zie [plc-verdeling.md](plc-verdeling.md). Met meer dan één paar wil je ook een
[schermserver](schermserver.md). Daar mogen er meer van zijn. De PLC-servers tonen dan zelf
alleen nog hun [status](schermserver.md#alleen-status-op-de-plc-servers).

**Let op:** valt `conf-1` uit, dan stoppen alle PLC-servers met lezen. Voor productie geef je de
databases een kopie: zie [databases-dubbel.md](databases-dubbel.md).

Hoe de gegevens tussen deze machines lopen, staat in twee tekeningen op
[De machines](help/nl/machines.md).

## 1. De beheer-VM maken

Je hebt nodig: een Proxmox-server (versie 8 of nieuwer) met internet, en een rij vrije adressen in
je netwerk die je router niet zelf uitdeelt, bijvoorbeeld 192.168.1.60 tot en met 192.168.1.70.

Klik in Proxmox links op je server, kies **Shell** en plak deze regel:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/aukeboskma/Skipper/main/deploy/proxmox/skipper-vm.sh)"
```

Het script vraagt een adres, een gebruikersnaam en een wachtwoord. Daarna laat het zien wat het
gaat maken, en pas als je `ja` typt begint het. Het maakt één nieuwe VM, `manage-1`, met Ubuntu en
Skipper. Je andere VM's, je opslag en je netwerkinstellingen blijven zoals ze zijn.

Ubuntu hoef je dus niet zelf te installeren. Skipper bouwen duurt de eerste keer wel een tijd; alleen
deze VM hoeft dat te doen. Aan het eind kies je een wachtwoord voor het Skipper-scherm.

Valt de verbinding halverwege weg, log dan in op `manage-1` en ga verder met:

```bash
cd ~/Skipper && sudo deploy/setup-manage.sh
```

## 2. De andere VM's maken

Losse VM's maak je het makkelijkst op de [beheerpagina](beheer-pagina.md#een-vm-maken). Voor een hele
opstelling in één keer is de terminal handiger.

Log in op de beheer-VM en geef:

```bash
sudo skipper-fleet create
```

Je kiest de Proxmox-server en wat je wilt maken. Het wachtwoord van Proxmox (gebruiker `root`) typ je
in de terminal; het wordt nergens bewaard. Ook hier zie je eerst het plan. Alle Proxmox-servers
kunnen zo vanaf één plek, ook als ze niet in een cluster zitten: geef de opdracht voor elke server
één keer.

### Een kleine testopstelling op twee servers

Deze twee groepen staan als keuze 1 en 2 in het menu:

| Proxmox-server | VM's | Samen |
|---|---|---|
| Eerste, met 16 GB geheugen vrij | `manage-1`, `conf-1`, `hist-1`, `plc-1a`, `plc-2a`, `hmi-1` | 14 GB geheugen, 240 GB schijf |
| Tweede, met 8 GB geheugen vrij | `plc-sim`, `plc-1b`, `plc-2b`, `ide-1` | 7 GB geheugen, 75 GB schijf |

Zo heb je twee paren PLC-servers, elk met de reserve op de andere server. Zet de `a` en de `b` van
een paar nooit op dezelfde Proxmox-server, anders vallen ze samen uit. Het script waarschuwt daarvoor.

De schijven nemen pas ruimte in als er iets op staat, als je opslag dat ondersteunt (`local-lvm` en
ZFS doen dat meestal).

### Andere VM's

Kies in het menu **Zelf kiezen**, of geef de namen meteen mee. Het begin van de naam bepaalt de rol:

```bash
sudo skipper-fleet create 192.168.1.10 plc-3a dwh-1 --first 192.168.1.70
```

| Rol | Cores | Geheugen | Schijf |
|---|---|---|---|
| `conf` | 2 | 2048 MB | 20 GB |
| `hist`, `db` | 2 | 3072 MB | 100 GB |
| `plc`, `script`, `hmi` | 2 | 1536 MB | 20 GB |
| `ide` | 2 | 3072 MB | 20 GB |
| `dwh` | 2 | 2048 MB | 40 GB |
| `mqtt`, `plc-sim`, `witness` | 1 | 1024 MB | 15 GB |

Dit is genoeg voor een test. Voor echt gebruik geef je `hist` en `plc` meer: zet de VM uit, pas in
Proxmox bij **Hardware** het geheugen, de cores of de schijf aan en start hem weer. Ubuntu gebruikt een
grotere schijf vanzelf.

## 3. Inrichten

Staan alle VM's er, geef dan:

```bash
sudo skipper-fleet apply
```

Staat er een `plc-sim` in de lijst en is de configuratie nog leeg, dan komt er een
demofabriek in: zes tanks, een pasteur, kleppen en pompen, met een menu, een overzicht en drie
P&ID-beelden. Laat `plc-sim` weg als je met een lege Skipper wilt beginnen.
Wat je in de demo kunt doen, staat in [De demofabriek](help/nl/demo-plant.md).

### De demofabriek op een bestaande installatie

Heb je de VM's al ingericht met een versie zonder deze beelden, werk Skipper dan eerst bij (zie
[Onderhoud](#6-onderhoud)) en geef daarna:

```bash
sudo skipper-fleet demo
```

- Alleen wat er nog niet is, komt erbij. Wat al bestaat, blijft zoals het is, ook als je het hebt
  aangepast. Je kunt de opdracht dus herhalen.
- Is je demo nog van voor de batches, dan krijgen de templates `Demo_Line` en `TP_Tank` er de
  attributen voor de batch bij. De rest van die templates verandert niet.
- Staan er wijzigingen klaar die nog niet gedeployd zijn, dan stopt de opdracht zonder iets te
  doen. Deploy die eerst.
- Heb je zelf al beelden of een schermindeling, dan blijven je eigen indeling en
  startscherm gelden. Je opent de demo met het menu dan op `/hmi?layout=Demo&d=Demo%20overview`. Wil je hem voor iedereen, zet dan in
  **Schermindeling** (`/hmi/layout`) de indeling *Demo* als standaard.
- De opdracht werkt alleen als `PLC1` en `PLC2` de gesimuleerde PLC's op `plc-sim` zijn.

De pasteur maakt elk kwartier een batch en elke tank die gevuld wordt heeft er ook een, met product,
recept en stappen. Je ziet ze op **Batches** (`/batches`), ook in een rapport als pdf. De lijst
begint op het moment dat de demo erin staat.

De twee gesimuleerde PLC's rekenen elk voor zich. Een klep die je in de ontvangst dichtzet, houdt
de pasteur dus niet tegen.

Gaat er iets mis, los het op en geef `sudo skipper-fleet apply` opnieuw. Wat al goed staat, blijft
ongemoeid.

## 4. Als de repository privé is

De regel met `curl` werkt dan niet meer. Dat hoeft geen probleem te zijn:

- Het script staat na de eerste keer op die Proxmox-server als `/root/skipper-vm.sh`. Start het met
  `bash /root/skipper-vm.sh`.
- De andere VM's maak je vanaf de beheer-VM. Die heeft het script al, en GitHub is daar niet voor nodig.
- Een nieuwe beheer-VM merkt zelf dat de repository privé is. Hij laat dan een sleutel zien en de
  pagina op GitHub waar je die toevoegt.

Draait `manage-1` al en maak je de repository daarna privé? Geef hem dan één keer leesrechten. Maak een
sleutel en laat hem zien:

```bash
ssh-keygen -t ed25519 -N '' -f ~/.ssh/skipper_deploy
cat ~/.ssh/skipper_deploy.pub
```

Zet die regel op GitHub bij **Settings > Deploy keys > Add deploy key**, zonder *Allow write access*.
Daarna:

```bash
printf 'Host github.com\n    IdentityFile ~/.ssh/skipper_deploy\n' >> ~/.ssh/config
chmod 600 ~/.ssh/config
cd ~/Skipper && git remote set-url origin git@github.com:aukeboskma/Skipper.git && git pull
```

## 5. Kijken hoe het ervoor staat

```bash
sudo skipper-fleet list
```

```text
NAAM     ROL      ADRES         STAAT     VERSIE
conf-1   conf     192.168.1.61  ok        0.1.0+r412.g1a2b3c4
plc-1a   plc      192.168.1.64  actief    0.1.0+r412.g1a2b3c4
plc-1b   plc      192.168.1.65  stand-by  0.1.0+r412.g1a2b3c4
```

Dit laat de staat zien op het moment dat je het vraagt. Het bewaakt niets en waarschuwt niet.

## 6. Onderhoud

### Skipper bijwerken

Met de knop **Bijwerken** op de [beheerpagina](beheer-pagina.md), of met de opdrachten:

```bash
cd ~/Skipper && git pull
sudo deploy/setup-manage.sh
sudo skipper-fleet update
```

Per paar gaat het zo: eerst de reserve, dan controleren of die gezond is, dan omschakelen, dan
de andere. Werkt de nieuwe versie niet op de reserve, dan gaat die terug naar de vorige versie en
stopt de update. De actieve server blijft dan gewoon lezen.

Terug gaat alleen het programma. Aanpassingen die een nieuwe versie aan de databases doet,
blijven staan.

### Ubuntu bijwerken

```bash
sudo skipper-fleet os-update
```

Dit herstart VM's als dat nodig is, ook met de reserve eerst. De databases slaat hij over, want
een herstart daarvan onderbreekt het lezen. Doe die op een rustig moment:

```bash
sudo skipper-fleet os-update conf-1 hist-1
```

Staat er bij een VM `herstart nodig`, dan start dit alleen die VM's opnieuw, ook met de reserve eerst.
De databases doe je weer apart, met hun naam erachter. `--self` herstart de beheer-VM zelf:

```bash
sudo skipper-fleet restart
sudo skipper-fleet restart --self
```

Beveiligingsupdates installeert Ubuntu ook vanzelf, om 5 uur 's nachts (niet met een [updateserver](updateserver.md)): op dinsdag, en op de
VM's met een `b` op donderdag. Zo krijgen twee servers van een paar ze nooit tegelijk.

### Omschakelen

```bash
sudo skipper-fleet switch plc-1
```

### Een VM vervangen

Verwijder de oude VM in Proxmox, of geef hem daar een andere naam en zet hem uit. Daarna,
bijvoorbeeld voor `plc-1b` op de Proxmox-server met adres 192.168.1.11:

```bash
sudo skipper-fleet remove plc-1b
sudo skipper-fleet create 192.168.1.11 plc-1b
sudo skipper-fleet apply
```

Bij `conf-1` zet je daarna ook de back-up terug, zie hieronder. Bij `hist-1` begin je met een
lege historian, tenzij je de VM uit een Proxmox-back-up terugzet.

### Een andere pc of server laten meelezen

Een SQL Server, DBeaver of Power BI kan metingen, alarmen, gebeurtenissen en batches ophalen met een
eigen leesaccount. Geef een naam en het IP-adres van de pc of server die mag lezen:

```bash
sudo skipper-fleet reader add sqlserver 192.168.1.80
sudo skipper-fleet reader show sqlserver --sqlserver
```

De eerste opdracht toont de server, de gebruiker en het wachtwoord. De tweede geeft de tekst die je op
een Microsoft SQL Server plakt. Er herstart niets. Met `reader list` zie je wie toegang heeft, en
`reader remove sqlserver` neemt die weer weg. Wat er te lezen is, met voorbeelden, staat in
[Gegevens ophalen met SQL](help/nl/sql.md); het aansluiten zelf in
[Data for other software](data-for-others.md) (Engels).

### Extra instellingen

De schermserver is standaard Nederlands. Elke gebruiker kan een andere taal kiezen.

Eigen instellingen voor de PLC-servers zet je op de beheer-VM in
`/etc/skipper-fleet/runtime-extra.toml`. Daarna `sudo skipper-fleet apply`. Verander niets in
`/etc/skipper` op de VM's zelf: dat wordt overschreven.

## 7. Back-up

| Wat | Hoe |
|---|---|
| Configuratie en audit trail, ook van [extra omgevingen](omgevingen.md) | Elke nacht om 02:30 vanzelf, de laatste 30 blijven bewaard op de beheer-VM |
| `manage-1` (sleutels, wachtwoorden en de back-ups) | Proxmox: **Datacenter > Backup**, op een andere schijf of server |
| `mqtt-1` | Niet nodig: de accounts staan op `manage-1` |
| `hist-1` (meetwaarden) | Proxmox: **Datacenter > Backup**, op een andere schijf of server |

Nu meteen een back-up maken, en de lijst bekijken:

```bash
sudo skipper-fleet backup
sudo ls /var/lib/skipper-fleet/backups
```

Terugzetten, met de naam uit die lijst. De PLC-servers lezen dan even niet:

```bash
sudo skipper-fleet restore 2026-12-23_023000.tar
```

Dit zet alleen de configuratie terug. De audit trail blijft zoals hij is, zodat er geen regels
verdwijnen. Is `conf-1` een nieuwe, lege VM, zet er dan `--audit` achter. Wat er stond, blijft op
`conf-1` bewaard als `skipper_config_old`.

Een extra omgeving zet je apart terug, met de naam achter `skipper_config_`. De PLC-servers lezen dan
gewoon door; alleen de schermservers en de ontwikkelserver zijn even weg:

```bash
sudo skipper-fleet restore 2026-12-23_023000.tar --environment simulatie
```

## Zonder Proxmox-script

Draaien je VM's ergens anders, of maak je ze liever zelf? Installeer dan Ubuntu Server 24.04 op een VM,
met **Install OpenSSH server** aan. Voor de beheer-VM:

```bash
sudo apt update && sudo apt install -y git
git clone https://github.com/aukeboskma/Skipper.git && cd Skipper
sudo deploy/setup-manage.sh
```

Voor de andere VM's maak je één sjabloon. Geef op de beheer-VM het adres van een kale VM en je
gebruikersnaam daarop:

```bash
sudo skipper-fleet template 192.168.1.60 --user naam
```

De VM gaat aan het eind vanzelf uit. Maak er kopieën van zonder hem weer aan te zetten, geef elke kopie
een vast adres in je router en voeg ze toe:

```bash
sudo skipper-fleet add conf-1 conf 192.168.1.61
sudo skipper-fleet add plc-1a plc  192.168.1.64
sudo skipper-fleet apply
```

## Als het niet werkt

| Wat je ziet | Kijk hier |
|---|---|
| `kan niet inloggen op ...` | Draait de VM en klopt het adres? Heeft de beheer-VM nog hetzelfde adres als toen je de VM of het sjabloon maakte? |
| `... antwoordt niet op ...` bij het maken | Kijk in Proxmox bij **Console** of Ubuntu gestart is. Ging het alleen te traag, geef dan `sudo skipper-fleet apply`: die gaat verder waar het bleef |
| `... is al in gebruik` | Een ander apparaat of een andere VM heeft dat adres. Kies een vrij adres |
| `niet bereikbaar` in de lijst | Staat de VM aan in Proxmox? |
| `gestopt: skipper-runtime` | Op die VM, via de **Console** in Proxmox: `sudo journalctl -u skipper-runtime -n 50 --no-pager` |
| `configuratiedatabase antwoordt niet` | Draait `conf-1`? |
| `geen vrije verbindingen`, `remaining connection slots` | Geef `sudo skipper-fleet apply`: die staat meer verbindingen toe naarmate er meer VM's zijn. De database herstart dan een keer. Blijft het gebeuren, kijk dan op `conf-1` wie ze vasthoudt: `sudo -u postgres psql -c "SELECT client_addr, datname, count(*) FROM pg_stat_activity GROUP BY 1, 2 ORDER BY 3 DESC"` |
| `certificate`, `UnknownIssuer` of `no encryption` in een logboek | Geef `sudo skipper-fleet apply`. Helpt dat niet: klopt de klok van die VM? |
| `TimescaleDB is not available here` | Geen fout: de historian werkt, maar comprimeert oude waarden niet |

## Veiligheid

De beheer-VM kan op alle andere VM's alles, en de [beheerpagina](beheer-pagina.md) dus ook veel. Geef
weinig mensen een account op deze VM. De sleutel werkt
alleen vanaf het adres van de beheer-VM, en de databases laten alleen de VM's binnen die ze nodig
hebben.

Het verkeer naar de databases en tussen de VM's is versleuteld. Je hoeft daar niets voor te doen:

- De beheer-VM maakt voor elke VM een certificaat, en `apply` vernieuwt het ruim voor het verloopt.
  Een VM controleert dat certificaat voordat hij verbinding maakt, en de databases weigeren verkeer
  dat niet versleuteld is.
- Een opstelling van voor deze versie gaat vanzelf over bij de gewone
  [update](#skipper-bijwerken). Dat duurt een paar minuten langer dan normaal en elk paar
  schakelt een keer extra om. Stopt het halverwege, dan blijft alles werken en gaat dezelfde
  opdracht verder waar het bleef.
- Een VM die uitstaat, houdt de overgang tegen. `sudo skipper-fleet list` zegt het als het verkeer
  nog niet helemaal versleuteld is.
- De klok van de VM's moet ongeveer goed staan. Loopt er een meer dan een week achter, dan weigert hij
  nieuwe certificaten.

Het verkeer met de PLC's zelf (S7) is niet versleuteld, want dat kan het protocol niet. Houd de VM's en
de PLC's daarom in een eigen netwerk.

Wachtwoorden die Skipper zelf nodig heeft, zoals dat van de mailserver, staan versleuteld in de
configuratiedatabase. De sleutel staat op de servers en op de beheer-VM, niet in de database.

De certificaten en de sleutel staan op de beheer-VM in `/etc/skipper-fleet`. Ze zitten dus in de
Proxmox-back-up van `manage-1`, en niet in de back-up van de configuratie.
