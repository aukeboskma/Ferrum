# Verbindingen

Kies in `/ide` **+ Nieuw ▾**, *Nieuwe PLC*, en daarna de **Soort apparaat**. De waarden zijn dan gewone
tags: voor beelden, trends, alarmen en scripts.

| Wat | Soort | Meer |
|---|---|---|
| S7-300 en S7-400, S7-1200/1500 met PUT/GET | S7 | [Je eerste object](first-object.md) |
| S7-1500 en andere apparaten met OPC UA | OPC UA | [OPC UA](../../opc-ua.md) (Engels) |
| Energiemeters, frequentieregelaars, weegterminals | Modbus TCP | [Modbus](../../modbus.md) (Engels) |
| Slimme sensoren, camera's, gateways | MQTT | [Ontvangen via MQTT](../../mqtt-receive.md) (Engels) |
| Netwerkswitches en UPS'en | SNMP | [SNMP](../../snmp.md) (Engels) |
| DALI-verlichting | DALI | [Verlichting](../../dali.md) (Engels) |
| Laboratorium- of ERP-systeem | REST of SQL | [Waarden uit andere software](../../rest-sql.md) (Engels) |

Behalve bij S7 en Modbus hoef je de adressen niet te typen. Skipper vraagt aan het apparaat wat het
heeft, en jij vinkt aan wat je nodig hebt.

## De andere kant op

| Je wilt | Gebruik |
|---|---|
| Waarden en alarmen naar andere systemen | [Publiceren via MQTT](../../mqtt.md) |
| Iets starten in een database | [Stored procedures](../../stored-procedures.md) (Engels) |
| Gegevens naar jullie eigen SQL Server, of zelf query's draaien | [Gegevens ophalen met SQL](sql.md), [aansluiten](../../data-for-others.md) (Engels) |
| Rapporten in Excel of Power BI | [Excel](excel-and-audit.md), [Datawarehouse](../../datawarehouse.md) (Engels) |

## Geen verbinding?

Kijk op *Diagnose* (`/diagnostics`). Daar staat per PLC of er verbinding is en wanneer er voor het laatst
goed is gelezen. De gebruikelijke oorzaken staan in [Als er iets niet klopt](troubleshooting.md).
