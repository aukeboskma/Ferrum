# De MQTT-broker

Sensoren, camera's, dashboards en andere systemen praten via MQTT nooit rechtstreeks met elkaar,
maar met een *broker*. Skipper kan er zelf een neerzetten: [Mosquitto](https://mosquitto.org/), op
een eigen VM met de rol `mqtt`. Die wordt ingericht, versleuteld, bijgewerkt en bewaakt zoals de andere
VM's. Heb je al een broker, dan kan Skipper die ook gebruiken en heb je deze pagina niet nodig.

```text
  sensoren, camera's ──► mqtt-1 (Mosquitto) ──► PLC-servers      ontvangen, zie mqtt-receive.md
  PLC-servers ─────────► mqtt-1 ──────────────► dashboard, MES   versturen, zie mqtt.md
```

## Toevoegen

Op de beheer-VM, zoals elke andere VM (zie [beheer-vm.md](beheer-vm.md)):

```bash
sudo skipper-fleet create          # of zelf een kopie van het sjabloon, en dan:
sudo skipper-fleet add mqtt-1 mqtt 192.168.1.60
sudo skipper-fleet apply
```

Er kan er één zijn. Eén core, 1 GB geheugen en 15 GB schijf is ruim genoeg. Zonder internet komt
Mosquitto van de [updateserver](updateserver.md), net als de rest van Ubuntu.

Daarna versturen de PLC-servers hun waarden naar deze broker. Welke waarden dat zijn, kies je per
attribuut in het template. Uitzetten, of een andere broker kiezen, doe je op de pagina
**MQTT** (`/mqtt`, werkruimte *Beheer*).

## Accounts

Niemand komt zonder account op de broker, en elk account mag alleen wat jij aangeeft. Geef elk
apparaat of systeem een eigen account.

```bash
# Een sensor of camera die waarden stuurt
sudo skipper-fleet mqtt add sensor-hal1 --write hal1/#
# Een dashboard dat de waarden van Skipper leest
sudo skipper-fleet mqtt add dashboard --read skipper/#
```

Je krijgt het adres, de poort, het wachtwoord en het certificaat van de CA te zien, om in het
apparaat in te vullen. Andere apparaten blijven gewoon verbonden.

| Opdracht | Wat |
|---|---|
| `mqtt list` | Alle accounts en wat ze mogen |
| `mqtt show <naam>` | Adres, wachtwoord en certificaat nog eens tonen |
| `mqtt password <naam>` | Een nieuw wachtwoord |
| `mqtt remove <naam>` | Account weghalen |
| `mqtt unencrypted on` of `off` | Ook onversleuteld toelaten, op poort 1883 |

Van Skipper zelf zijn `skipper` (versturen), `skipper-in` (ontvangen) en `skipper-monitor`
(bewaking).

**Waarden ontvangen:** maak in `/ide` een PLC van de soort *MQTT (ontvangen)* en vul daar de broker,
de gebruiker `skipper-in`, het wachtwoord en het certificaat in. Die toont
`sudo skipper-fleet mqtt show skipper-in`.

> **Onversleuteld** is alleen voor apparaten die geen TLS kunnen. Hun wachtwoord en waarden zijn dan te
> lezen voor iedereen op dat netwerk. Zet zulke apparaten in een eigen VLAN.

## Belasting

Op de pagina **Systeem** (`/system`) staat een blok *MQTT-broker* met het aantal clients, de berichten
en kB per seconde in en uit, abonnementen, bewaarde waarden, en hoeveel berichten zijn weggegooid
omdat een client het niet bijhield. Eronder staan grafieken daarvan en van de CPU en het
geheugen van Mosquitto, over een uur, een dag of een week.

Antwoordt de broker niet, dan komt er een [systeemalarm](systeembewaking.md).

## Bijwerken en back-up

- `sudo skipper-fleet update` neemt deze VM mee. De broker blijft daarbij draaien. Beveiligingsupdates van
  Ubuntu installeren zichzelf, net als op de andere VM's; dan start Mosquitto kort opnieuw.
- De accounts staan in de lijst op `manage-1` en gaan mee in de back-up daarvan. De broker zelf heeft
  geen back-up nodig: haal een kapotte VM uit de lijst, voeg een nieuwe met dezelfde naam toe en geef
  `apply`. Skipper stuurt daarna alles opnieuw.

Valt de broker uit, dan lezen de PLC-servers gewoon door. Alleen waarden die via MQTT binnenkomen,
worden dan slecht.
