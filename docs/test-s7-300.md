# Skipper testen met een echte S7-300

Voor een aparte VM met een lege Skipper: geen objecten, geen gesimuleerde PLC. Deel A kan
zonder PLC. Pas in deel B maakt Skipper verbinding, en alles hieronder leest alleen.

Gebruik een losse PLC waar geen installatie aan hangt.

## Deel A: de lege VM

### 1. VM maken in Proxmox

Klik rechtsboven op **Create VM** en neem deze waarden over; laat de rest staan.

| Tabblad | Instelling |
|---|---|
| General | *Name*: `skipper-s7300` |
| OS | *ISO image*: Ubuntu Server 24.04 |
| Disks | *Disk size*: 40 |
| CPU | *Cores*: 4, *Type*: `host` |
| Memory | *Memory*: 8192 |
| Network | *Bridge*: `vmbr0` |

Start de VM en open **Console**. Neem in de Ubuntu-installatie de standaardkeuzes over en
vink **Install OpenSSH server** aan.

### 2. Inloggen vanaf Windows

Log in de console in en vraag het adres op:

```bash
hostname -I
```

Open op je laptop PowerShell en log in, met je eigen gebruikersnaam en dat adres:

```
ssh naam@adres
```

Bij de eerste keer typ je `yes`. Tijdens het typen van je wachtwoord zie je niets.

### 3. Skipper installeren

```bash
sudo apt update && sudo apt install -y git
git clone https://github.com/aukeboskma/Skipper.git
cd Skipper
sudo deploy/install-test-ubuntu.sh
```

Dit is klaar als er `== Klaar` staat. Gaat er iets mis, dan mag je het opnieuw starten.

### 4. Lege Skipper starten

```bash
sudo deploy/setup-demo-screen.sh --empty
```

Kies een wachtwoord voor het Skipper-scherm. Aan het eind staat het webadres, zoals
`https://192.168.1.50:8443/`. Open het in je browser, ga door na de waarschuwing over het
certificaat en log in. Er staan nog geen tags: dat klopt.

## Deel B: de PLC

### 5. Controleren in STEP 7

Kijk in HW Config:

- **Ethernet**: een CPU met PN-poort (zoals 315-2 PN/DP) of een CP 343-1. Met alleen MPI of
  PROFIBUS kan Skipper de PLC niet bereiken.
- **IP-adres en subnetmasker** van die poort of CP.
- **Slot van de CPU**: bij een S7-300 altijd 2, ook als de kabel in een CP zit.
- **Beveiliging** (eigenschappen van de CPU, tabblad *Protection*): bij niveau 3
  (lees- en schrijfbeveiliging) kan Skipper niet lezen. Niveau 1 en 2 zijn goed.

### 6. De VM in het netwerk van de PLC zetten

Zit de PLC in hetzelfde netwerk als de VM, met een adres dat met dezelfde drie getallen
begint? Sla deze stap dan over.

Heeft de PLC een ander soort adres, bijvoorbeeld `192.168.0.10`, geef de VM dan een tweede
netwerkkaart:

1. Proxmox: kies de VM, **Hardware > Add > Network Device**, *Bridge* `vmbr0`. De PLC moet op
   dezelfde switch zitten als de Proxmox-server.
2. Zoek in de VM de naam van de nieuwe kaart. Dat is de kaart zonder IPv4-adres:
   ```bash
   ip -br address
   ```
3. Geef die kaart een vrij adres in het netwerk van de PLC. Vul je eigen kaartnaam en adres in:
   ```bash
   cd ~/Skipper
   sudo deploy/install-test-ubuntu.sh --skip-build --plc-nic ens19 --plc-ip 192.168.0.100/24
   ```

### 7. Verbinding testen

Vervang het adres door dat van je PLC. Het eerste commando kijkt alleen of poort 102 open is:

```bash
nc -zv -w 3 192.168.0.10 102
skipper-s7 --host 192.168.0.10 --slot 2 info
```

`info` toont het bestelnummer van de CPU, RUN of STOP en de *PDU size*. Bij een S7-300 is die
PDU meestal 240 bytes.

### 8. Lezen

Deze adressen bestaan in elke S7-300, ook zonder programma:

```bash
skipper-s7 --host 192.168.0.10 read MW100 IB0 QB0
```

Daarna live volgen, stoppen met Ctrl+C:

```bash
skipper-s7 --host 192.168.0.10 poll --interval 500 MW100 IB0
```

Verander MW100 in een variabelentabel (VAT) in STEP 7, of schakel een ingang. De nieuwe waarde
hoort binnen een seconde te verschijnen. Een DB lezen kan ook, bijvoorbeeld `DB10.DBD0:REAL`.

Gebruik `skipper-s7 ... write` hier niet: dat schrijft echt in de PLC.

### 9. De PLC in Skipper zetten

Kies in de browser linksboven **Ontwikkelen**.

1. **PLC's > + Nieuw**: naam `PLC_TEST`, het IP-adres, rack / slot `0 / 2`. Klik *Toevoegen*.
2. **Templates > + Nieuw**: naam `TestSignalen`. Klik twee keer op **+ Attribuut** en vul in:

   | Naam | Type | PLC-adres | Toegang | Log |
   |---|---|---|---|---|
   | `Merker` | WORD | `MW100` | lezen | aan |
   | `Ingang` | BYTE | `IB0` | lezen | aan |

   Klik *Toevoegen*.
3. **Objecten > + Nieuw**: naam `Test1`, template `TestSignalen`, PLC `PLC_TEST`. Klik
   *Toevoegen*.
4. Klik onderin op **Opslaan**.
5. **Deploy > Deployen**. Vanaf nu leest Skipper de PLC.

Na ongeveer tien seconden staan `Test1.Merker` en `Test1.Ingang` op het bedienscherm met
kwaliteit *good*.

### 10. Kabel eruit

Trek de netwerkkabel van de PLC los. De kwaliteit hoort binnen enkele seconden slecht te worden.
Steek hem terug: Skipper maakt vanzelf weer verbinding.

Verbinding stoppen zonder iets weg te gooien: zet bij **PLC's** het vinkje *Actief* uit, klik
*Wijziging toepassen*, *Opslaan* en deploy opnieuw. Of stop Skipper helemaal met
`sudo systemctl stop skipper-runtime`.

## Als het niet werkt

| Wat je ziet | Kijk hier |
|---|---|
| `nc` meldt *timed out* | Adres, kabel, netwerk van stap 6 |
| `nc` meldt *refused* | Het adres is niet van de CPU of CP |
| `nc` lukt, `info` niet | Slot; of alle verbindingen van de CPU of CP zijn bezet |
| `info` lukt, `read` geeft een fout | Beveiliging uit stap 5, of het adres bestaat niet |
| Alleen Skipper leest niet | `journalctl -u skipper-runtime -n 50 --no-pager` |
