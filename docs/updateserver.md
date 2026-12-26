# Updateserver: bijwerken zonder internet

Hebben de VM's van Skipper geen internet, dan halen ze hun updates bij één VM die dat wel heeft: de
**updateserver**, `update-1`. Die staat tussen de fabriek en internet in, bijvoorbeeld in een DMZ.

```text
  internet  ◄───  update-1  ◄───  manage-1, conf-1, plc-1a, ...  en de Proxmox-servers
                  (DMZ)           (fabriek, geen internet)
```

| Wat | Waar het vandaan komt | Wie het gebruikt |
|---|---|---|
| Ubuntu-updates, PostgreSQL en de MQTT-broker | `archive.ubuntu.com`, `security.ubuntu.com` | Alle VM's |
| TimescaleDB | `packagecloud.io` | `hist`, `dwh` |
| Skipper | GitHub, alleen `main` | `manage-1` |
| Rust en de bibliotheken om Skipper te bouwen | `static.rust-lang.org`, `crates.io` | `manage-1` |
| Ubuntu voor een nieuwe VM | `cloud-images.ubuntu.com` | Proxmox-servers |

De updateserver haalt iets op als een VM erom vraagt en bewaart het. Wat hij al heeft, geeft hij ook
als internet even weg is. Skipper zelf haalt hij elk kwartier op.

**Er wordt niets vanzelf geïnstalleerd.** VM's die een updateserver gebruiken, zetten ook de
automatische beveiligingsupdates van Ubuntu uit. Bijwerken doe je met de knoppen op de
[beheerpagina](beheer-pagina.md), of met `sudo skipper-fleet update` en `sudo skipper-fleet os-update`.
Alleen de updateserver zelf werkt zijn eigen Ubuntu elke nacht bij en herstart zo nodig om 4 uur.

## 1. De firewall

| Van | Naar | Poort |
|---|---|---|
| Alle VM's en de Proxmox-servers | `update-1` | TCP 443 |
| `update-1` | internet | TCP 443 en 80, en DNS |

Vanaf de updateserver hoeft er niets naar de fabriek open. Poort 80 is voor Ubuntu: die pakketten zijn
ondertekend, en elke VM controleert dat. De TimescaleDB-pakketten zelf staan op een ander adres dan
`packagecloud.io` (nu `*.cloudfront.net`); laat de firewall dat ook toe als hij op naam filtert.

De updateserver moet rechtstreeks naar internet kunnen. Via een proxy van het bedrijf werkt niet.

## 2. De updateserver maken

Op een Proxmox-server die internet heeft, in de **Shell**. Kies het netwerk van de DMZ:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/aukeboskma/Skipper/main/deploy/proxmox/skipper-vm.sh)" skipper-vm update-server
```

De VM krijgt 2 GB geheugen en een schijf van 120 GB. Tweederde van de ruimte die vrij is, wordt
gebruikt om te bewaren; is dat vol, dan gaat weg wat het langst niet is gevraagd.

Heb je zelf al een kale Ubuntu 24.04 met internet:

```bash
sudo apt update && sudo apt install -y git
git clone https://github.com/aukeboskma/Skipper.git && cd Skipper
sudo deploy/setup-update-server.sh
```

Heeft die VM meer adressen, zet dan achter de laatste opdracht het adres waarop de fabriek hem ziet.

Aan het eind staan er regels om de andere VM's te koppelen, met een code erin die bij deze server hoort.
Je ziet ze opnieuw door `sudo deploy/setup-update-server.sh` nog eens te geven.

## 3. Koppelen

### Een beheer-VM die er al is

Werk eerst Skipper op alle VM's bij, zolang ze nog internet hebben. Neem daarna de regels van de
updateserver over:

```bash
sudo skipper-fleet update-server 192.168.10.5 --code <code>
sudo skipper-fleet apply
```

De tweede opdracht zet het op alle VM's. De PLC-servers lezen gewoon door en schakelen er niet voor om.
Daarna kan het internet van de VM's dicht.

### Een nieuwe installatie zonder internet

Plak de regel met `skipper-vm.sh` die de updateserver liet zien in de **Shell** van een Proxmox-server. Het
is dezelfde installatie als in [beheer-vm.md](beheer-vm.md), alleen komt alles van de updateserver. Ook VM's
die je later maakt met `sudo skipper-fleet create` weten hem vanzelf te vinden.

### Terug naar internet

```bash
sudo skipper-fleet update-server internet
sudo skipper-fleet apply
```

## 4. Onderhoud

Bijwerken van de updateserver zelf is zelden nodig:

```bash
cd ~/Skipper && git pull && sudo deploy/setup-update-server.sh
```

Een back-up is niet nodig: een nieuwe updateserver maak je opnieuw. Hij heeft dan een andere code,
dus geef de twee regels bij [Koppelen](#3-koppelen) opnieuw. Dat geldt ook als hij een ander adres krijgt.

## Als het niet werkt

| Wat je ziet | Kijk hier |
|---|---|
| `kan updateserver ... niet bereiken op poort 443` | Staat de VM aan? Laat de firewall poort 443 toe vanaf déze VM? Er is nog niets veranderd |
| Beheerpagina: *De updateserver kon GitHub niet bereiken* | Op `update-1`: `journalctl -u skipper-mirror -n 20` |
| `502 Bad Gateway` bij het bijwerken | De updateserver krijgt geen antwoord van internet. Op `update-1`: `sudo tail /var/log/nginx/error.log` |
| `de code klopt niet` | Is de hele code overgenomen? Zo ja, dan is dit een andere server dan je denkt |
| `deze pakketbronnen staan niet op de updateserver` | Op die VM staat een eigen bron in `/etc/apt/sources.list.d`. Zonder internet werkt die niet; haal hem weg |

## Klok

Zonder internet kunnen de VM's ook de tijdservers van Ubuntu niet bereiken. Gebruik dan de tijdserver van
de fabriek. Zet op elke VM in `/etc/systemd/timesyncd.conf` onder `[Time]` de regel `NTP=<adres>` en geef
`sudo systemctl restart systemd-timesyncd`. De tijden van metingen en alarmen hangen hiervan af.

## Veiligheid

- De updateserver geeft alleen door wat in een vaste lijst staat. Een VM kan er geen andere adressen op
  internet mee bereiken.
- Al het verkeer ernaartoe is versleuteld. Met de code controleer je één keer dat je de goede
  server hebt; daarna vertrouwen de VM's alleen die. Het certificaat geldt alleen voor dat ene adres.
- Ubuntu en TimescaleDB zijn ondertekend door de makers, en de bibliotheken worden vergeleken met
  `Cargo.lock`. Skipper zelf en Rust neemt `manage-1` van de updateserver aan zonder zo'n tweede controle.
  Geef daarom weinig mensen toegang tot deze VM.
- Wie poort 443 van de updateserver kan bereiken, kan de broncode van Skipper lezen, ook als de
  repository op GitHub privé is. Laat in de firewall dus alleen de VM's en de Proxmox-servers toe.
