# Redundantie testen met virtuele machines

Twee Skipper-servers die elkaars reserve zijn, met gesimuleerde PLC's en de database op een
eigen VM. Je ziet hoe snel de reserve overneemt en wat er gebeurt als een server, het netwerk
of de database wegvalt. Er komt geen echte PLC aan te pas. Niet voor productie.

Dit is actief/stand-by: één server leest alle PLC's, de andere wacht. PLC's verdelen over
servers kan Skipper nog niet.

## 1. Vier VM's maken

Maak ze in Proxmox met **Create VM**, met Ubuntu Server 24.04. Kies bij *CPU* het type `host`
en bij *Network* de bridge `vmbr0`. Zet skipper-a en skipper-b op verschillende Proxmox-servers.

| VM | Op Proxmox-server | Cores | Memory | Schijf |
|---|---|---|---|---|
| `db-a` | met het meeste geheugen | 2 | 4096 | 100 GB |
| `skipper-a` | dezelfde als `db-a` | 2 | 4096 | 40 GB |
| `skipper-b` | de andere | 2 | 4096 | 40 GB |
| `plc-sim` | de andere | 2 | 2048 | 40 GB |

Samen is dat 8 GB geheugen op de ene en 6 GB op de andere server. De VM's doen na de
installatie weinig, dus iets meer cores uitdelen dan er vrij zijn is geen probleem.

In de installatie van Ubuntu:

- Vul bij *Your server's name* de naam uit de tabel in. Skipper gebruikt die naam.
- Vink **Install OpenSSH server** aan.

Vraag daarna op elke VM het adres op met `hostname -I`. Geef de VM's in je router een vast
adres, anders vinden ze elkaar na een herstart misschien niet meer.

## 2. Skipper ophalen, op elke VM

Log in vanaf PowerShell met `ssh naam@adres` en voer uit:

```bash
sudo apt update && sudo apt install -y git
git clone https://github.com/aukeboskma/Skipper.git
cd Skipper
```

## 3. Inrichten, in deze volgorde

Elk script eindigt met `== Klaar`. Gaat er iets mis, dan mag je het opnieuw starten.

**Op db-a:**

```bash
sudo deploy/setup-redundancy-test.sh db
```

Aan het eind staan het adres en het databasewachtwoord. Die heb je straks nodig.

**Op plc-sim:**

```bash
sudo deploy/setup-redundancy-test.sh plc
```

Dit bouwt eerst de software. Met 2 cores duurt dat een tijd, net als straks op skipper-a en
skipper-b. Aan het eind staat het adres van de PLC's.

**Op skipper-a, en daarna op skipper-b**, met de adressen van db-a en plc-sim:

```bash
sudo deploy/setup-redundancy-test.sh skipper --db 192.168.1.51 --plc 192.168.1.52
```

Plak het databasewachtwoord en kies een wachtwoord voor het scherm. Neem op beide servers
hetzelfde. Je ziet niets tijdens het typen.

## 4. Kijken of het werkt

Open twee tabbladen: `https://<adres van skipper-a>:8443/` en `https://<adres van skipper-b>:8443/`.
De browser waarschuwt voor het zelfgemaakte certificaat; ga door en log in. Boven in het scherm
staat bij de ene `node test (actief)` en bij de andere `node test (stand-by)`. Alleen de actieve
server toont waarden. Welke server je bekijkt, zie je aan het adres in de browser.

Vraag op db-a het rapport op, hier over de laatste 5 minuten:

```bash
sudo deploy/setup-redundancy-test.sh report 5
```

- **langste onderbreking**: hoelang er geen waarden waren. Normaal 0,5 seconde.
- **dubbel**: hoort 0 te zijn. Meer betekent dat twee servers tegelijk lazen.
- **laatste waarde**: hoort een paar seconden of minder te zijn.

De tijden in het rapport zijn die van de db-VM, meestal UTC.

## 5. De tests

Wacht na elke test tot één server weer *actief* is en de andere *stand-by*, en vraag dan het
rapport op. De laatste kolom is gemeten met dezelfde scripts in containers op één machine. Bij
jou kan het iets anders zijn.

| Test | Zo doe je het | Verwacht | Gemeten |
|---|---|---|---|
| Netjes stoppen | Op de actieve server: `sudo systemctl stop skipper-runtime`, later `start` | Reserve neemt vrijwel direct over | 1 s |
| Server valt uit | Proxmox: actieve VM > **Stop** (niet *Shutdown*) | Reserve neemt over na ongeveer 3 s | 3,4 s |
| Netwerk weg | Proxmox: actieve VM > **Hardware > Network Device > Edit > Disconnect** | Server stopt zelf met lezen, reserve neemt over | 4,0 s |
| Database weg | Op db-a: `sudo systemctl stop postgresql`, na 20 s `start` | **Beide servers stoppen met lezen** tot de database terug is | 21 s bij 21 s zonder database |
| Alarmen | Bevestig een alarm en laat de actieve server uitvallen | Alarm en bevestiging staan ook op de reserve | klopt |

De test met de database laat het zwakke punt van de huidige opzet zien: de keuze wie actief is
staat in de database. Zonder database weet geen van beide servers zeker dat de ander niet leest.

Een server die terugkomt wordt stand-by. Hij neemt niet vanzelf weer over.

## Als het niet werkt

| Wat je ziet | Kijk hier |
|---|---|
| `geen database op ...` | Is `db` klaar op db-a? Zitten de VM's in hetzelfde netwerk? Zo niet: `db --allow <netwerk>`, bijvoorbeeld `192.168.0.0/16` |
| `geen gesimuleerde PLC op ...` | Op plc-sim: `systemctl status 'skipper-test-plc@*'` |
| Beide servers *stand-by* | Op db-a: `systemctl status postgresql` |
| Iets anders | Op die server: `journalctl -u skipper-runtime -n 50 --no-pager` |

## Bijwerken

Het script onthoudt de keuzes. Op elke VM:

```bash
cd ~/Skipper && git pull
sudo deploy/setup-redundancy-test.sh
```
