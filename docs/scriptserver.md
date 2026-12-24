# Scriptserver: scripts los van het lezen van PLC's

Standaard draait elke PLC-server de scripts van zijn eigen objecten. Met een scriptserver draaien
alle scripts op een eigen VM of op een paar. Een zwaar of fout script kan het lezen dan niet
ophouden, en een script kan de waarden van **alle** PLC's gebruiken, ook van andere paren.

```text
   PLC's ── plc-1a / plc-1b ──┐
                              ├── script-1a (actief) / script-1b (reserve)
   PLC's ── plc-2a / plc-2b ──┘
```

Het geheugen van een script (`state`) blijft bewaard, met of zonder scriptserver.

## Installeren

Met [skipper-fleet](beheer-vm.md):

```bash
sudo skipper-fleet add script-1a script 192.168.1.68
sudo skipper-fleet add script-1b script 192.168.1.69
sudo skipper-fleet apply
```

Zonder skipper-fleet: gebruik de `runtime.toml` van een PLC-server en maak ervan:

```toml
[config_db]
conn = "..."
node = "script-1"        # gelijk op beide servers van het paar
scripts = true

[redundancy]             # weglaten bij één scriptserver
group = "script-1"
node_id = "script-1a"    # op de andere script-1b
# votes = [...]          # dezelfde als bij de PLC-servers, als die er zijn
```

De scriptserver zoekt de PLC-servers zelf op, net als een [schermserver](schermserver.md), en moet
bij hun poort 8443 kunnen.

## In gebruik nemen

Een nieuwe scriptserver doet nog niets.

1. Open **Beheer > PLC's per serverpaar** (`/nodes`).
2. Kies bij **Scripts draaien op** de scriptserver.
3. Klik op **Deploy**.

De scripts staan dan ongeveer tien seconden stil en gaan met hun geheugen verder. Terug gaat net zo:
kies **de PLC-servers zelf** en deploy. Een deploy onderbreekt ook het lezen even, omdat de
PLC-servers hun taak opnieuw starten.

## Wat een script onthoudt

- Alles in `state`: getallen, teksten, lijsten, dicts, tuples, sets, deques, datums en tijden.
- Bij een script dat start op een wijziging ook de laatst verwerkte waarde. Verandert de tag tijdens
  de omschakeling, dan start het script daarna alsnog één keer.

Kan iets niet bewaard worden, zoals een open bestand of meer dan 256 kB, dan staat dat in de log
met de naam van het script. Het script zelf loopt door.

Let op bij het schrijven van een script:

- Gebruik `state`. Gewone variabelen zijn na een omschakeling weg.
- Bewaar tijden met `time.time()`. `time.monotonic()` en `time.perf_counter()` betekenen op een
  andere machine iets anders.
- Een omschakeling is geen [first scan](handleiding.md#first-scan): het script gaat verder.
- Een deploy wist `state` niet meer. Leegmaken doe je bij het object, onder **Scripts**, met de knop
  **Geheugen**. Daar zie je ook wat het script nu onthoudt.
- Valt een server abrupt uit, dan kan de laatste halve seconde geheugen weg zijn. Eén run kan zo twee
  keer gebeuren. Zet echte tellers en beveiligingen in de PLC.
- Verandert een tag twee keer binnen 50 milliseconden, dan ziet een scriptserver alleen de laatste
  waarde.

## Als er iets uitvalt

Gemeten met twee paren PLC-servers en één paar scriptservers op één machine, met gesimuleerde PLC's:

| Wat | Scripts staan stil | Geheugen |
|---|---|---|
| Actieve scriptserver netjes gestopt | 0,7 s | Volledig |
| Actieve scriptserver abrupt uit | Ongeveer 3,6 s | Hoogstens één run dubbel |
| Actieve scriptserver loopt vast en komt terug | 3,2 tot 4,1 s | Hoogstens één run dubbel; de oude schrijft niets meer |
| Actieve PLC-server van een paar | 2,8 s, alleen de scripts die op zijn tags wachten | Volledig, geen valse starts |
| Configuratiedatabase weg, met [drie stemmen](databases-dubbel.md) | Niet | Volledig |
| Configuratiedatabase 8 s weg, zonder stemmen | 7 tot 8 s, net als het lezen van PLC's | Volledig |
| Historian weg | Niet | Wordt opgeslagen zodra hij terug is |
| Historian weg én daarna de scriptserver | Ongeveer 4 s | Terug naar het moment dat de historian uitviel |

Draaien de scripts niet, dan staat dat in een rode balk op elk scherm van een schermserver. Er staat
ook bij wanneer ze wachten op een PLC-server die ze zelf nog draait.

Op de pagina *Systeem* staat bij elke omschakeling de oorzaak: netjes gestopt, uitgevallen, geen
configuratiedatabase of geen waarden van de PLC-servers. Scriptfouten staan daar ook, net als
wanneer de PLC-servers de scripts draaien. Zie [systeembewaking.md](systeembewaking.md).

## Nooit dubbel

- Binnen het paar beslist hetzelfde als bij de PLC-servers: de configuratiedatabase, of de
  [drie stemmen](databases-dubbel.md) als die er zijn. Een scriptserver die zijn slot
  kwijt is, kan meteen niets meer schrijven.
- Een PLC-server die zijn scripts zelf nog draait, weigert opdrachten van scripts van een
  scriptserver.
- Het geheugen heeft een volgnummer per overname. Een late opslag van de vorige server telt niet.

## Wat nog niet kan

- Meer dan één paar scriptservers.
