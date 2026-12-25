# Connections
<!-- screens: /mqtt -->

In `/ide` choose **+ New ▾**, *New PLC*, and then the **Kind of device**. Its values are
then ordinary tags: for displays, trends, alarms and scripts.

| What | Kind | More |
|---|---|---|
| S7-300 and S7-400, S7-1200/1500 with PUT/GET | S7 | [Your first object](first-object.md) |
| S7-1500 and other devices with OPC UA | OPC UA | [OPC UA](../../opc-ua.md) |
| Energy meters, drives, weighing terminals | Modbus TCP | [Modbus](../../modbus.md) |
| Smart sensors, cameras, gateways | MQTT | [Receiving over MQTT](../../mqtt-receive.md) |
| Network switches and UPSes | SNMP | [SNMP](../../snmp.md) |
| DALI lighting | DALI | [Lighting](../../dali.md) |
| Laboratory or ERP system | REST or SQL | [Values from other software](../../rest-sql.md) |

Except for S7 and Modbus you do not have to type the addresses. Skipper asks the device what it has,
and you tick what you need.

## The other way round

| You want | Use |
|---|---|
| Values and alarms to other systems | [Publishing over MQTT](../../mqtt.md) (Dutch) |
| Something started in a database | [Stored procedures](../../stored-procedures.md) |
| Data in your own SQL Server, or running queries yourself | [Fetching data with SQL](sql.md), [connecting](../../data-for-others.md) |
| Reports in Excel or Power BI | [Excel](excel-and-audit.md), [Data warehouse](../../datawarehouse.md) |

## Publishing over MQTT

Other systems, such as a camera or a dashboard, read the values of Skipper from an MQTT broker.

1. On *MQTT* (`/mqtt`), choose the broker: the one of this installation, or another one with its own login.
2. Click **Test connection** and save. At the top you see whether the servers publish.
3. In the template, tick **MQTT** at every attribute that must go out, and deploy.

![The page MQTT](../../images/mqtt.png)

How busy the broker of this installation is, you see on *System* (`/system`). An account for a sensor or
camera is made on the management VM: see [The MQTT broker](../../mqtt-broker.md) (Dutch).

## No connection?

Look on *Diagnostics* (`/diagnostics`). It shows per PLC whether there is a connection and when the
last good reading was. The usual causes are in [When something is wrong](troubleshooting.md).
