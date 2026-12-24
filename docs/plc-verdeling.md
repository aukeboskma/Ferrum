# PLC's verdelen over meerdere serverparen

Met veel PLC's kun je het lezen verdelen over meerdere servers of paren van servers. Valt een
paar uit, dan lezen de andere gewoon door. Alles komt in dezelfde historian.

Een server of paar heet hier een *node*. Beide servers van een paar hebben dezelfde naam bij
`node` in `[config_db]` en bij `group` in `[redundancy]`, bijvoorbeeld `plc-1`. Met
`skipper-fleet` ([beheer-vm.md](beheer-vm.md)) gaat dat vanzelf.

## Zo doe je het

1. Start het tweede paar op dezelfde databases, met een eigen naam. Het leest nog niets.
2. Open **Beheer > PLC's per serverpaar** (`/nodes`). Het nieuwe paar staat in de lijst.
3. Kies per PLC bij welk paar hij hoort en klik op **Opslaan**.
4. Klik op **Deploy**. Een deploy gaat altijd naar alle nodes tegelijk.
   In de [ontwikkelomgeving](ontwikkelomgeving.md) is dat **Alles deployen**.

De eerste node die ooit gestart is, krijgt elke PLC die je niet toewijst.

## Wat hoort waar

- Een tag volgt zijn PLC. Alleen de node van die PLC leest, logt en bewaakt hem.
- Een object hoort bij de node waar de meeste van zijn tags zijn. Daar draaien zijn scripts en
  zijn batchregistratie.
- Gebruikt een script of batch een tag van een andere node, dan krijgt het daar geen waarde
  van. Het scherm *PLC's per serverpaar* noemt die gevallen. Zet zulke PLC's bij elkaar. Scripts op een
  [scriptserver](scriptserver.md) hebben dit niet: die ziet de waarden van alle nodes.

## Een PLC verhuizen

Een node leest een PLC pas als de vorige is gestopt, dus er wordt nooit dubbel gelogd. Alarmen
die in de lijst staan verhuizen mee, met hun bevestiging. Is de vorige node onverwacht weg, dan
neemt de nieuwe het na ongeveer 40 seconden over.

Een deploy die voor een node niets verandert, onderbreekt het lezen daar niet.

## Wat nog niet kan

- Het scherm van een PLC-server toont alleen de waarden en alarmen van zijn eigen node. Gebruik
  voor het geheel een [schermserver](schermserver.md).
- Met MQTT schrijven alle nodes hun alarmoverzicht naar hetzelfde topic
  (`_alarms/summary`). Geef elke node een eigen `prefix` als je dat overzicht gebruikt.
