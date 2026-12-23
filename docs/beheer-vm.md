# Een VM per functie, beheerd vanaf één beheer-VM

Elke VM heeft één taak. Op allemaal staat hetzelfde Ferrum-pakket; de *rol* bepaalt wat een VM
doet. Je logt alleen in op de **beheer-VM**. Vandaar richt je de andere VM's in, zie je of alles
draait en werk je alles bij, met steeds de reserve eerst.

```text
                       beheer-1   (inrichten, bijwerken, back-up)
                          │
      ┌─────────┬─────────┼─────────┬─────────┐
   conf-1    hist-1    plc-1a    plc-1b     dwh-1
```

Valt de beheer-VM uit, dan draait de rest gewoon door. Je kunt dan alleen even niets bijwerken.

| Rol | Taak | Voorbeeld van een naam |
|---|---|---|
| `conf` | Configuratie, audit trail en de keuze welke server actief is | `conf-1` |
| `hist` | Historian: meetwaarden, alarmjournaal en batches | `hist-1` |
| `plc` | PLC's lezen, alarmen, scripts en het bedienscherm | `plc-1a` en `plc-1b` |
| `scherm` | Waarden en alarmen van alle PLC-servers samen op één scherm | `scherm-1` |
| `dwh` | Datawarehouse, met een eigen database | `dwh-1` |
| `plc-sim` | Gesimuleerde PLC's, alleen om te testen | `plc-sim` |
| `stem` | Derde stem bij databases met een kopie, zie [databases-dubbel.md](databases-dubbel.md) | `stem-1` |
| `db` | `conf` en `hist` op één VM, voor een kleine test | `db-1` |

Er kunnen meer paren PLC-servers zijn, zoals `plc-2a` met `plc-2b`. Welk paar welke PLC leest,
kies je in Ferrum: zie [plc-verdeling.md](plc-verdeling.md). Met meer dan één paar wil je ook een
[schermserver](schermserver.md). Daar mogen er meer van zijn.

**Let op:** valt `conf-1` uit, dan stoppen alle PLC-servers met lezen. Voor productie geef je de
databases een kopie: zie [databases-dubbel.md](databases-dubbel.md).

## 1. De beheer-VM maken

Maak in Proxmox een VM met Ubuntu Server 24.04: 4 cores, 8192 MB geheugen en 60 GB schijf.
Noem hem `beheer-1` en vink **Install OpenSSH server** aan. Geef hem in je router een vast
adres en herstart hem. De andere VM's laten straks alleen dít adres binnen.

Log in met `ssh naam@adres` en voer uit:

```bash
sudo apt update && sudo apt install -y git
git clone https://github.com/aukeboskma/Ferrum.git
cd Ferrum
sudo deploy/setup-beheer.sh
```

Dit bouwt Ferrum en duurt de eerste keer een tijd. Alleen deze VM hoeft te bouwen. Aan het eind
kies je een wachtwoord voor het Ferrum-scherm. Het databasewachtwoord maakt het script zelf.

## 2. Eén sjabloon maken

Alle andere VM's worden kopieën van één sjabloon, zodat je Ubuntu maar één keer installeert.

1. Maak een VM met Ubuntu Server 24.04: 2 cores, 4096 MB geheugen, 40 GB schijf, naam
   `sjabloon`. Vink **Install OpenSSH server** aan.
2. Zet in Proxmox bij de VM onder **Options** de **QEMU Guest Agent** aan. Dan zie je straks het
   adres van elke kopie in Proxmox.
3. Vraag op de VM het adres op met `hostname -I`.
4. Voer op de **beheer-VM** uit, met dat adres en je eigen gebruikersnaam op die VM:

```bash
sudo ferrum-fleet template 192.168.1.60 --user naam
```

De VM gaat aan het eind vanzelf uit. Klik er in Proxmox met rechts op en kies
**Convert to template**. Zet hem daarvoor niet meer aan.

Heb je losse Proxmox-servers, dus niet in één cluster? Maak dan op elke server een sjabloon.

## 3. VM's maken

Doe dit voor elke VM: klik met rechts op het sjabloon, kies **Clone** met *Mode* **Full Clone**,
en start hem. Zoek het adres op bij **Summary**, maak het in je router vast en herstart de VM.

| VM | Op Proxmox-server | Memory | Schijf |
|---|---|---|---|
| `conf-1` | 1 | 4096 | 40 GB |
| `hist-1` | 1 | 4096 of meer | vergroot naar 200 GB of meer |
| `plc-1a` | 1 | 4096 | 40 GB |
| `plc-1b` | **2** | 4096 | 40 GB |
| `scherm-1` | 1 of 2 | 4096 | 40 GB |
| `dwh-1` | 2 | 4096 | 40 GB |
| `plc-sim` | 2 | 2048 | 40 GB |

Zet `plc-1a` en `plc-1b` altijd op verschillende Proxmox-servers, anders vallen ze samen uit.

## 4. VM's toevoegen en inrichten

Op de beheer-VM, met je eigen adressen:

```bash
sudo ferrum-fleet add conf-1  conf    192.168.1.61
sudo ferrum-fleet add hist-1  hist    192.168.1.62
sudo ferrum-fleet add plc-sim plc-sim 192.168.1.63
sudo ferrum-fleet add plc-1a  plc     192.168.1.64
sudo ferrum-fleet add plc-1b  plc     192.168.1.65
sudo ferrum-fleet add scherm-1 scherm 192.168.1.67
sudo ferrum-fleet add dwh-1   dwh     192.168.1.66
sudo ferrum-fleet apply
```

Staat er een `plc-sim` in de lijst en is de configuratie nog leeg, dan komen er
voorbeeldtanks in. Laat `plc-sim` weg als je met een lege Ferrum wilt beginnen.

Gaat er iets mis, los het op en geef `sudo ferrum-fleet apply` opnieuw. Wat al goed staat, blijft
ongemoeid.

## 5. Kijken hoe het ervoor staat

```bash
sudo ferrum-fleet list
```

```text
NAAM     ROL      ADRES         STAAT     VERSIE
conf-1   conf     192.168.1.61  ok        0.1.0+r412.g1a2b3c4
plc-1a   plc      192.168.1.64  actief    0.1.0+r412.g1a2b3c4
plc-1b   plc      192.168.1.65  stand-by  0.1.0+r412.g1a2b3c4
```

Dit laat de staat zien op het moment dat je het vraagt. Het bewaakt niets en waarschuwt niet.

## 6. Onderhoud

### Ferrum bijwerken

```bash
cd ~/Ferrum && git pull
sudo deploy/setup-beheer.sh
sudo ferrum-fleet update
```

Per paar gaat het zo: eerst de reserve, dan controleren of die gezond is, dan omschakelen, dan
de andere. Werkt de nieuwe versie niet op de reserve, dan gaat die terug naar de vorige versie en
stopt de update. De actieve server blijft dan gewoon lezen.

Terug gaat alleen het programma. Aanpassingen die een nieuwe versie aan de databases doet,
blijven staan.

### Ubuntu bijwerken

```bash
sudo ferrum-fleet os-update
```

Dit herstart VM's als dat nodig is, ook met de reserve eerst. De databases slaat hij over, want
een herstart daarvan onderbreekt het lezen. Doe die op een rustig moment:

```bash
sudo ferrum-fleet os-update conf-1 hist-1
```

Beveiligingsupdates installeert Ubuntu ook vanzelf, om 5 uur 's nachts: op dinsdag, en op de
VM's met een `b` op donderdag. Zo krijgen twee servers van een paar ze nooit tegelijk.

### Omschakelen

```bash
sudo ferrum-fleet switch plc-1
```

### Een VM vervangen

Maak een nieuwe kopie van het sjabloon en zet de oude VM uit. Daarna, bijvoorbeeld voor `plc-1b`:

```bash
sudo ferrum-fleet remove plc-1b
sudo ferrum-fleet add plc-1b plc 192.168.1.65
sudo ferrum-fleet apply
```

Bij `conf-1` zet je daarna ook de back-up terug, zie hieronder. Bij `hist-1` begin je met een
lege historian, tenzij je de VM uit een Proxmox-back-up terugzet.

### Extra instellingen

Eigen instellingen voor de PLC-servers, zoals MQTT, zet je op de beheer-VM in
`/etc/ferrum-fleet/runtime-extra.toml`. Daarna `sudo ferrum-fleet apply`. Verander niets in
`/etc/ferrum` op de VM's zelf: dat wordt overschreven.

## 7. Back-up

| Wat | Hoe |
|---|---|
| Configuratie en audit trail | Elke nacht om 02:30 vanzelf, de laatste 30 blijven bewaard op de beheer-VM |
| `beheer-1` (sleutels, wachtwoorden en de back-ups) | Proxmox: **Datacenter > Backup**, op een andere schijf of server |
| `hist-1` (meetwaarden) | Proxmox: **Datacenter > Backup**, op een andere schijf of server |

Nu meteen een back-up maken, en de lijst bekijken:

```bash
sudo ferrum-fleet backup
sudo ls /var/lib/ferrum-fleet/backups
```

Terugzetten, met de naam uit die lijst. De PLC-servers lezen dan even niet:

```bash
sudo ferrum-fleet restore 2026-12-23_023000.tar
```

Dit zet alleen de configuratie terug. De audit trail blijft zoals hij is, zodat er geen regels
verdwijnen. Is `conf-1` een nieuwe, lege VM, zet er dan `--audit` achter. Wat er stond, blijft op
`conf-1` bewaard als `ferrum_config_old`.

## Als het niet werkt

| Wat je ziet | Kijk hier |
|---|---|
| `kan niet inloggen op ...` | Draait de VM en klopt het adres? Is hij gekopieerd van het sjabloon? Heeft de beheer-VM nog hetzelfde adres als toen je het sjabloon maakte? |
| `niet bereikbaar` in de lijst | Staat de VM aan in Proxmox? |
| `gestopt: ferrum-runtime` | Op die VM, via de **Console** in Proxmox: `sudo journalctl -u ferrum-runtime -n 50 --no-pager` |
| `configuratiedatabase antwoordt niet` | Draait `conf-1`? |
| `TimescaleDB is not available here` | Geen fout: de historian werkt, maar comprimeert oude waarden niet |

## Veiligheid

De beheer-VM kan op alle andere VM's alles. Geef dus weinig mensen toegang. De sleutel werkt
alleen vanaf het adres van de beheer-VM, en de databases laten alleen de VM's binnen die ze nodig
hebben. Het verkeer naar de databases is nog niet versleuteld: houd deze VM's in een eigen netwerk.
