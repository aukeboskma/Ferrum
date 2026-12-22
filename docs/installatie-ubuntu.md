# Ferrum installeren op een kale Ubuntu

Voor een testmachine met Ubuntu Server 24.04 of 26.04, bijvoorbeeld een VM op Proxmox. Aan
het eind draait Ferrum met een gesimuleerde PLC, dus zonder echte PLC. Niet voor productie.

Nodig: 4 cores, 8 GB geheugen en 40 GB schijf (minimaal 2 cores, 4 GB en 25 GB).

## 1. Machine controleren

```bash
lsb_release -d; nproc; free -h; df -h /
```

Te klein? Zet de VM uit (`sudo poweroff`) en pas hem in Proxmox aan bij **Hardware**:
*Memory* op 8192, *Processors* op 4 cores, en bij *Hard Disk* **Disk Action > Resize** met het
aantal GB dat erbij moet. Start de VM en kijk opnieuw met `df -h /`. Is de schijf daar niet
meegegroeid, doe dan (als `df` `/dev/sda1` toont):

```bash
sudo growpart /dev/sda 1
sudo resize2fs /dev/sda1
```

## 2. Ferrum ophalen en installeren

```bash
sudo apt update && sudo apt install -y git
git clone https://github.com/aukeboskma/Ferrum.git
cd Ferrum
sudo deploy/install-test-ubuntu.sh
```

Dit installeert PostgreSQL, maakt de databases (configuratie, historian, audit trail en
datawarehouse, met een willekeurig wachtwoord in `/etc/ferrum/ferrum.env`), bouwt Ferrum en
zet de services klaar. Het laatste blok begint met `== Klaar`. Gaat er iets mis, dan kun je
het script gewoon opnieuw starten.

TimescaleDB komt mee als er een pakket is voor je Ubuntu-versie. Anders meldt het script dat
en gebruikt Ferrum gewone PostgreSQL, zonder compressie. Voor een test maakt dat niet uit.

## 3. Gesimuleerde PLC en eerste gebruiker

Je hebt een importbestand nodig van `ferrum step7 --units` met PLC-adres
`127.0.0.1:10103` (zie [plc-units.md](plc-units.md)). Zet het in je thuismap, vanaf
Windows bijvoorbeeld met `scp plc1-units.json naam@adres:`.

```bash
sudo deploy/setup-demo-screen.sh ~/plc1-units.json
```

Het script vraagt een wachtwoord voor het Ferrum-scherm, zet de objecten in Ferrum en start
twee services: `ferrum-demo-plc` en `ferrum-runtime`. Daarna toont het het webadres.

## 4. Openen

Ga in de browser naar `https://<adres van de VM>:8443/`. De browser waarschuwt voor het
zelfgemaakte certificaat; kies *Geavanceerd* en ga door. Log in met de gebruikersnaam die het
script toont.

Op *Live* staan de waarden van de gesimuleerde PLC, op *Objecten* de tanks, lijnen en xfers.
Een procesbeeld maak je zo:

1. *Procesbeelden* > *Beelden bewerken* > **Nieuw…**, geef een naam en klik *Maken*.
2. Klik links op *Toevoegen* en dan op **Tank/lijn-matrix…** Vul bij *Tanks* in: `TA100100, TA100200, TA100300` (of de tanks uit je eigen importbestand). Laat de rest
   staan en klik op *Tekenen*.
3. **Opslaan…** met *meteen vrijgeven aan operators* aangevinkt.

## Als het niet werkt

| Vraag | Commando |
|---|---|
| Draaien de services? | `systemctl status ferrum-runtime ferrum-demo-plc` |
| Wat meldt Ferrum? | `journalctl -u ferrum-runtime -n 50 --no-pager` |
| Opnieuw starten | `sudo systemctl restart ferrum-runtime` |

## Bijwerken naar een nieuwe versie

```bash
cd ~/Ferrum && git pull
sudo deploy/install-test-ubuntu.sh
sudo systemctl restart ferrum-runtime
```

Je instellingen in `/etc/ferrum` en de databases blijven staan.
