# Van Ferrum naar Skipper

Skipper heette tot december 2026 Ferrum. Een bestaande installatie zet je één keer om. Objecten,
schermen, gebruikers, wachtwoorden, historie, audit trail en omgevingen blijven bewaard.

## Testmachine met `install-test-ubuntu.sh`

```bash
cd ~/Ferrum && git pull
sudo deploy/ferrum-naar-skipper.sh
```

Eerst wordt Skipper gebouwd; dat duurt een paar minuten en Ferrum draait dan nog. Daarna staat
het systeem kort stil. Aan het eind staat er `== Klaar`. Open hetzelfde adres in de browser en
log opnieuw in. Talen, trends en andere keuzes in de browser gaan vanzelf mee.

Gaat er iets mis, start het script dan opnieuw: het gaat verder waar het was. In
`/var/backups/ferrum-naar-skipper` staat een kopie van de oude instellingen, de oude programma's
en de databases met configuratie en audit trail.

Bijwerken gaat daarna zoals altijd, zie [installatie-ubuntu.md](installatie-ubuntu.md). De map
mag `~/Ferrum` blijven heten.

| Was | Is nu |
|---|---|
| `ferrum`, `ferrum-runtime`, `ferrum-s7`, … | `skipper`, `skipper-runtime`, `skipper-s7`, … |
| services `ferrum-runtime`, `ferrum-dwh`, `ferrum-demo-plc` | `skipper-…` |
| `/etc/ferrum/ferrum.env`, `FERRUM_…` | `/etc/skipper/skipper.env`, `SKIPPER_…` |
| `/var/lib/ferrum` | `/var/lib/skipper` |
| databases `ferrum_history`, `ferrum_config`, … | `skipper_history`, `skipper_config`, … |
| Linux- en databasegebruiker `ferrum` | `skipper` |

De audit trail wordt niet veranderd: oude regels noemen nog `ferrum-runtime`.

## Andere machines

- **VM's van de beheer-VM of van de redundantietest:** het script weigert daar. Richt ze opnieuw
  in met een nieuwe kopie van het sjabloon, zie [beheer-vm.md](beheer-vm.md).
- **Windows-client:** zie [workstations.md](workstations.md#from-the-ferrum-client).
- **MQTT:** een omgezette installatie houdt haar prefix. De status van de servers staat nu onder
  `<prefix>/_skipper/` in plaats van `<prefix>/_ferrum/`.
- **Eigen programma's** die de databases of de commando's gebruiken, hebben de nieuwe namen nodig.
