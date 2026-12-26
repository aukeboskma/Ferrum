# Databases met een kopie

Zonder kopie stoppen alle PLC-servers met lezen als de configuratiedatabase uitvalt. Met een
kopie, zoals hier beschreven, lezen ze gewoon door en neemt de andere database het vanzelf over.

```text
        SERVER 1                  SERVER 2                 SERVER 3
   ┌────────────────┐        ┌────────────────┐        ┌──────────────┐
   │ conf-1a  actief│◄──────►│ conf-1b  kopie │        │              │
   │ hist-1a  actief│◄──────►│ hist-1b  kopie │        │              │
   │ plc-1a   actief│        │ plc-1b  reserve│        │              │
   │                │        │                │        │              │
   │ stem (conf-1a) │        │ stem (conf-1b) │        │ witness-1    │
   └────────────────┘        └────────────────┘        └──────────────┘
```

- **Elke wijziging staat op beide databases** voordat hij telt. Bij een omschakeling gaat dus niets
  verloren dat was opgeslagen.
- **Drie stemmen** kiezen wie actief is, voor de databases én voor de PLC-servers. Wie er twee
  van de drie bereikt, mag actief zijn. Er is dus nooit twijfel of de ander nog draait.
- `conf-1a` en `conf-1b` stemmen zelf mee. De derde stem is een kleine VM met de rol `witness`.

## Waar komt de derde stem?

**Op een derde fysieke server.** Dan mag elke server uitvallen.

Heb je er maar twee, dan staan er altijd twee stemmen op dezelfde server. Valt juist die uit, dan
stoppen alle PLC-servers met lezen en schakelt de database niet om. Voor een test kan dat: zet
`witness-1` op de server die je níet uitzet. Een kleine pc met Ubuntu mag ook.

## Inrichten

Dit gaat vanaf de beheer-VM, zie [beheer-vm.md](beheer-vm.md). Laat `sudo skipper-fleet create` de
VM's maken: één keer per Proxmox-server, met **Zelf kiezen**. Ze staan daarna vanzelf in de lijst. Of
maak ze zelf en voeg ze toe. De namen eindigen op `a` en `b`:

| VM | Op fysieke server | Geheugen | Schijf |
|---|---|---|---|
| `conf-1a`, `conf-1b` | 1 en 2 | 2048 MB | 40 GB |
| `hist-1a`, `hist-1b` | 1 en 2 | 4096 MB of meer | allebei even groot, 200 GB of meer |
| `witness-1` | 3 | 1024 MB | 15 GB |

Voor een test zijn de kleinere schijven die `create` maakt genoeg. Zelf toevoegen, met je eigen adressen:

```bash
sudo skipper-fleet add conf-1a conf 192.168.1.61
sudo skipper-fleet add conf-1b conf 192.168.1.62
sudo skipper-fleet add witness-1 witness 192.168.1.63
sudo skipper-fleet add hist-1a hist 192.168.1.64
sudo skipper-fleet add hist-1b hist 192.168.1.65
sudo skipper-fleet add plc-1a  plc  192.168.1.66
sudo skipper-fleet add plc-1b  plc  192.168.1.67
sudo skipper-fleet apply
```

- Alleen de configuratie dubbel mag ook: gebruik dan één `hist-1`.
- Voor een kleine test kan alles op één paar: `db-1a` en `db-1b` met de rol `db`, plus `witness-1`.
- Een database die al draait zonder kopie, kan niet worden omgebouwd. Maak nieuwe VM's en zet de
  back-up van de configuratie terug. Meetwaarden gaan daarbij niet mee.

`sudo skipper-fleet list` laat zien wie wat doet:

```text
NAAM       ROL      ADRES         STAAT     VERSIE
witness-1  witness  192.168.1.63  ok        0.1.0+r412.g1a2b3c4
conf-1a    conf     192.168.1.61  actief    0.1.0+r412.g1a2b3c4
conf-1b    conf     192.168.1.62  kopie     0.1.0+r412.g1a2b3c4
```

## Wat gebeurt er als iets uitvalt?

Gemeten met twee gesimuleerde PLC's in containers op één machine. Op echte servers kan het
langer duren.

| Wat valt uit | PLC's lezen | Database |
|---|---|---|
| Actieve configuratiedatabase | gaat door | terug na ongeveer 25 s |
| Actieve historian | gaat door, waarden wachten op schijf en komen later aan | terug na ongeveer 30 s |
| Een kopie, of de derde stem | gaat door | gaat door |
| Actieve PLC-server | 3 tot 4,5 s onderbroken | gaat door |
| Hele server met PLC-server én beide databases actief | 4 tot 6 s onderbroken | terug na ongeveer 25 s |
| Twee van de drie stemmen | **stopt**, tot er weer twee zijn | alleen nog lezen |
| Stroom van alles | tot de VM's weer gestart zijn | komt vanzelf terug |

In geen van deze tests lazen twee servers tegelijk dezelfde PLC.

Zolang de configuratiedatabase weg is, kun je niet inloggen met een gewone gebruiker en niets
wijzigen of deployen. Schermen die al open staan, blijven waarden tonen.

Komt de uitgevallen VM terug, dan wordt hij vanzelf de kopie. Hij neemt niet weer over; dat hoeft ook
niet, want ze zijn gelijk.

## Onderhoud

| Wat | Hoe |
|---|---|
| Omschakelen, bijvoorbeeld om server 1 uit te zetten | `sudo skipper-fleet switch conf-1`, en zo ook `hist-1` en `plc-1` |
| Ubuntu bijwerken | `sudo skipper-fleet os-update`: steeds de kopie eerst, dan omschakelen, dan de andere |
| Een VM vervangen | Zet de oude uit, maak een nieuwe en geef `remove`, `add` en `apply`, zie [beheer-vm.md](beheer-vm.md) |
| Back-up | Blijft nodig. Een fout, zoals iets per ongeluk verwijderen, staat ook meteen in de kopie |

Zet nooit twee stemmen tegelijk uit. `os-update` let daar zelf op.

## Als het niet werkt

| Wat `list` zegt | Wat je doet |
|---|---|
| `de kopie van de database loopt niet mee` | Even wachten. Blijft het zo: `sudo skipper-fleet apply`, dat maakt de kopie zo nodig opnieuw |
| `geen van beide databases is actief` | Draaien er twee stemmen? Zo ja, op die VM: `sudo journalctl -u patroni -n 50 --no-pager` |
| `geen vrije verbindingen` | Een paar van vóór deze versie staat er 200 toe. Verhogen: zie [performance.md](performance.md#connections) |
| `de stemmen vinden elkaar niet` | Staan de andere twee aan? Op die VM: `sudo journalctl -u skipper-votes -n 50 --no-pager` |

## Voor wie het wil weten

- De stemmen zijn [etcd](https://etcd.io), de databases worden bewaakt door
  [Patroni](https://patroni.readthedocs.io). Beide komen uit Ubuntu zelf.
- Zonder `skipper-fleet` zet je de stemmen in `runtime.toml`: `[redundancy] votes = [...]`. Beide
  databases staan in één regel: `conn = "host=192.0.2.1,192.0.2.2 ..."`.
- Een PLC-server die zijn plek kwijtraakt, stopt na 2,4 s met lezen. Lukt dat door een fout niet, dan
  sluit het programma zichzelf af voordat de ander kan overnemen.
- Is de kopie weg, dan gaat de actieve database na enkele seconden alleen verder. Valt die daarna ook
  uit, dan neemt een kopie die achterloopt niet vanzelf over: anders zouden er gegevens verdwijnen.
- Al het verkeer is versleuteld, ook het kopiëren van de databases en dat tussen de stemmen. De
  stemmen vragen van iedereen een certificaat. Een firewall laat bovendien alleen de VM's toe die ze
  nodig hebben. Zie [beheer-vm.md](beheer-vm.md#veiligheid).
- Zonder `skipper-fleet` zet je de certificaten bij `votes_tls` in `[redundancy]`, en achter de
  databaseverbinding `sslmode=verify-full sslrootcert=<bestand>`.
