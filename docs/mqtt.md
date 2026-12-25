# MQTT: waarden en alarmen voor andere systemen

Skipper kan proceswaarden en alarmen publiceren naar een MQTT-broker. Elk systeem dat
MQTT spreekt, zoals het camerasysteem, een dashboard of een MES, leest daar wat het
nodig heeft, zonder eigen koppeling met de PLC's. Dit heet een *unified namespace*.

Hier gaat het om publiceren (lezen voor afnemers). Schrijven naar de
PLC via MQTT komt er niet zonder audit en rechten per tag.

Waarden van andere apparaten ontvangen kan ook, los hiervan: zie [mqtt-receive.md](mqtt-receive.md).

## De broker kiezen

Een engineer stelt dit in op de pagina **MQTT** (`/mqtt`, werkruimte *Beheer*):

![De pagina MQTT](images/mqtt.png)

- **De broker van deze installatie** is de VM met de rol `mqtt`, zie [mqtt-broker.md](mqtt-broker.md).
  Is die er, dan staat versturen vanzelf aan en hoef je niets in te vullen.
- **Een andere broker:** adres, versleuteling, gebruiker en wachtwoord. Het wachtwoord wordt
  versleuteld bewaard, alleen voor die broker en die gebruiker.
- **Verbinding testen** stuurt een testbericht en kijkt of het terugkomt. Zo zie je ook of het account
  wel mag schrijven; een broker gooit een verboden bericht namelijk weg zonder dat te zeggen.
- Bovenaan staat per server of hij verstuurt, en zo niet waarom.

De servers gebruiken een wijziging binnen vijf seconden, zonder deploy. Wat al op een broker staat, blijft
daar staan als je versturen uitzet of een andere broker kiest.

## Welke waarden


Dat kies je in het engineeringscherm. Per attribuut van een template staan twee kolommen:

| Kolom       | Betekenis |
|-------------|-----------|
| **MQTT**    | Waarde (en alarmen) van dit attribuut publiceren |
| **MQTT-db** | Deadband: alleen publiceren bij een verandering van minstens deze grootte (in de eenheid van de tag). Leeg = elke verandering |

Op een instantie kun je beide overschrijven (*template / ja / nee*; deadband `0` zet de
deadband van de template uit). Het tagoverzicht van een instantie toont het topic dat
elke gepubliceerde tag krijgt. De deadband staat los van de historian-deadband: voor een
camera-overlay is 0,5 °C vaak genoeg, terwijl de historian 0,1 °C bewaart.

In JSON (import of `skipper export`):

```json
{ "name": "Temp", "data_type": "REAL", "unit": "°C", "publish": true, "publish_deadband": 0.5 }
"overrides": { "Temp": { "publish": false } }
```

Een wijziging van deze instellingen is een patch-versie van het object; na een deploy
publiceert de runtime de nieuwe set en maakt hij topics leeg die niet meer gepubliceerd
worden.

## Zelf een broker inrichten

Met `skipper-fleet` hoeft dit niet, zie [mqtt-broker.md](mqtt-broker.md). Zonder: [Mosquitto](https://mosquitto.org/)
is klein en stabiel en staat in Ubuntu (`apt install mosquitto mosquitto-clients`). Voorbeeldbestanden staan in
[`deploy/examples/mosquitto/`](../deploy/examples/mosquitto/).

In plaats van op de pagina MQTT kan de broker ook in de runtime-configuratie staan. Dat geldt zolang
er op de pagina niets is opgeslagen:

```toml
[mqtt]
host = "mqtt.fabriek.local"
username = "skipper"
password = "${SKIPPER_MQTT_PASSWORD}"
ca_file = "/etc/skipper/mqtt-ca.crt"
prefix = "zuivelfabriek"
```

| Sleutel       | Standaard | Betekenis |
|---------------|-----------|-----------|
| `host`        | —         | Broker |
| `port`        | 8883 / 1883 | Met / zonder TLS |
| `tls`         | `true`    | Versleuteld verbinden |
| `ca_file`     | systeem-CA's | CA die het brokercertificaat ondertekent (PEM) |
| `client_cert`, `client_key` | — | Inloggen met een certificaat in plaats van (of naast) een wachtwoord |
| `username`, `password` | — | Account van Skipper op de broker; `${VAR}` komt uit de omgeving |
| `client_id`   | `skipper-<node>` | Moet per node verschillen; standaard de node-id |
| `prefix`      | `skipper`  | Eerste topicniveau(s), meestal de site |
| `qos`         | `0`       | Voor waarden. Alarmen gaan altijd met QoS 1 |
| `alarms`      | `all`     | `all`, `published` (alleen van gepubliceerde attributen) of `none` |
| `flush_ms`    | `200`     | Wijzigingen worden zo lang verzameld; per tag gaat alleen de laatste waarde |
| `queue`       | `10000`   | Berichten die op de broker mogen wachten |
| `publish_all_tags` | `false` | Alleen voor tags uit `[[plc]]` (snelle start zonder objecten) |

Bij actief/stand-by publiceert alleen de actieve node. Neemt de stand-by het over, dan
start hij zijn publisher, stuurt hij alle waarden opnieuw en zet hij `_skipper/active` op
zijn naam.

### Certificaten en accounts (Mosquitto)

```bash
# Eigen CA en servercertificaat (eenmalig; of gebruik de CA van de IT-afdeling)
cd /etc/mosquitto/certs
openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -subj "/CN=Skipper MQTT CA" -keyout ca.key -out ca.crt
openssl req -newkey rsa:3072 -nodes -subj "/CN=mqtt.fabriek.local" -keyout server.key -out server.csr
printf "subjectAltName=DNS:mqtt.fabriek.local" > san.ext
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 825 -extfile san.ext -out server.crt
chown mosquitto: server.key && chmod 600 server.key ca.key

# Eén account per afnemer
mosquitto_passwd -c /etc/mosquitto/passwd skipper
mosquitto_passwd /etc/mosquitto/passwd camera
mosquitto_passwd /etc/mosquitto/passwd dashboard

cp skipper.conf /etc/mosquitto/conf.d/ && cp skipper.acl /etc/mosquitto/
systemctl restart mosquitto
```

De ACL geeft alleen het account `skipper` schrijfrechten; afnemers kunnen alleen lezen.
Wat een afnemer toch probeert te publiceren, gooit de broker weg (dit wordt getest in
`crates/skipper-mqtt/tests/broker.rs`). Kopieer `ca.crt` naar de runtime-servers en naar
elk systeem dat moet lezen.

Meekijken:

```bash
mosquitto_sub -h mqtt.fabriek.local -p 8883 --cafile ca.crt -u dashboard -P '…' -t 'zuivelfabriek/#' -v
```

## Topics

De topics volgen de objecthiërarchie (ISA-95: gebied, proceslijn, unit, en daaronder de
ISA-88-modules), met de attribuutnaam als laatste niveau:

```text
zuivelfabriek/Ontvangst/Tank1/Temp                     waarde (retained)
zuivelfabriek/Ontvangst/Tank1/P101/Draait              waarde (retained)
zuivelfabriek/Ontvangst/Tank1/Temp/alarm/HI            toestand van één alarm (retained)
zuivelfabriek/_alarms/summary                          aantallen en de 20 urgentste alarmen (retained)
zuivelfabriek/_alarms/events                           elke alarmovergang (niet retained)
zuivelfabriek/_skipper/node/scada-a                     node active/offline (retained, last will)
zuivelfabriek/_skipper/active                           welke node publiceert (retained)
```

Met meer [paren PLC-servers](plc-verdeling.md) heeft elk paar een eigen overzicht:
`_alarms/summary/plc-1` en `_skipper/active/plc-1`.

*Retained* betekent dat de broker de laatste waarde bewaart: een camera die later
verbindt, krijgt meteen de actuele waarde. Skipper hoeft onveranderde waarden dus niet
steeds opnieuw te sturen.

Een afnemer kan met wildcards kiezen: `zuivelfabriek/Ontvangst/#` (alles van de
ontvangst), `zuivelfabriek/+/+/Temp` (alle temperaturen twee niveaus diep),
`zuivelfabriek/+/+/+/alarm/#` (alle alarmen van units).

## Payloads

Klein en plat, zodat een eenvoudige afnemer één veld kan pakken.

Waarde:

```json
{"v":72.1,"q":"good","t":"2026-12-18T11:40:00.123Z","u":"°C"}
```

| Veld | Inhoud |
|------|--------|
| `v`  | Waarde: getal, `true`/`false` of tekst. Bij slechte kwaliteit de laatst bekende waarde (of `null`) |
| `q`  | `good`, `uncertain`, `initial` of `bad` |
| `r`  | Alleen bij `bad`: `not_connected`, `comm_failure`, `device_failure`, `config_error`, `out_of_service` |
| `t`  | Tijdstip van de meting (UTC) |
| `u`  | Eenheid, als die is ingesteld |

Valt een PLC weg, dan gaat er voor elke tag een bericht met `"q":"bad"` uit, zodat een
camera-overlay niet stilletjes een oude waarde blijft tonen.

Alarmtoestand (ISA-18.2):

```json
{"tag":"Tank1.Temp","alarm":"HI","state":"active_unacked","active":true,"acked":false,
 "prio":300,"msg":"Temperatuur hoog: 82.3 °C","value":"82.3","raised":"…","t":"…","by":null}
```

`state` is `active_unacked`, `active_acked`, `returned_unacked` of `normal`. Een
alarm dat weer normaal is, blijft als `normal` staan (zo kan een camera groen tonen).

Een tijdelijk onderdrukt alarm houdt zijn echte toestand en krijgt er `shelved_until` bij.
In `_alarms/events` zie je dan `shelved` (met `reason` en `until`) en later `unshelved`.

Overzicht (`_alarms/summary`):

```json
{"count":3,"active":2,"unacked":1,"shelved":0,"prio":{"1":0,"2":2,"3":1,"4":0},"top":[…],"t":"…"}
```

`prio` telt per [prioriteitsklasse](alarms.md#priorities-and-colours): `"1"` is de meest
urgente klasse. In `top` en bij een alarm staat de prioriteit zelf, 1 tot en met 999.

## Belasting

De publisher draait in de runtime als één taak naast de drivers:

* alleen attributen met **MQTT** aan, alleen bij een echte verandering, met deadband;
* wijzigingen worden per `flush_ms` gebundeld (per tag alleen de laatste waarde);
* waarden zijn retained, er is dus geen periodiek herhalen nodig;
* is de broker traag of weg, dan wacht per tag alleen de nieuwste waarde (begrensd
  geheugen), en de drivers en de historian merken er niets van;
* na een reconnect gaat alles één keer opnieuw, zodat de broker weer klopt.

Gemeten met `cargo run --release -p skipper-mqtt --example bench` op de testmachine
(4 cores): de gesimuleerde zuivelfabriek plus 25.000 analoge tags die elk één keer per
seconde veranderen (24.350 wijzigingen/s, zoals de afgesproken omvang), Mosquitto op
dezelfde machine met één lezer.

| Scenario | Berichten/s | Runtime (publisher) | Mosquitto |
|----------|------------:|--------------------:|----------:|
| 10 % van de tags gepubliceerd, elke wijziging | 2.400 | 1,2 % van één core | 2 % |
| 100 % gepubliceerd, deadband 0,5 | 2.300 | 1,8 % | 2 % |
| 100 % gepubliceerd, elke wijziging | 24.300 | 9 % | 21 % |
| 100 %, elke wijziging, QoS 1 | 24.300 | 30 % | 12 % |

Conclusie: zelfs alles publiceren past ruim op één server; met een zinnige selectie of
deadband is de belasting verwaarloosbaar. QoS 0 is voor waarden de beste keuze: ze zijn
retained en de volgende wijziging corrigeert een gemist bericht. Elke extra lezer kost
vooral de broker iets, niet Skipper. Wordt de broker ooit de bottleneck, dan kan hij op
een [eigen VM](mqtt-broker.md).

## Status

`GET /api/info` heeft een veld `mqtt` (verbonden, aantal topics, verstuurd, door
deadband tegengehouden, samengevoegd, laatste fout). Het bedienscherm toont de status
bovenin, en de runtime logt hem bij elke statusregel.

## Later

* Batchcontext per unit (workid, batchid, staptekst, fase) als eigen topic, voor een
  camera-overlay "Batch 1234, Verwarmen, 72,1 °C".
* Sparkplug B voor afnemers die dat verwachten.
* Schrijven via MQTT, alleen met rechten per tag en audit.
