# OPC UA

Skipper reads and writes PLCs over OPC UA next to the S7 driver. It is meant for the
S7-1500: no PUT/GET, optimised data blocks, encrypted traffic, and addresses by symbol that
survive a change of the data block. Other OPC UA servers work too. Skipper is a client only;
it is not an OPC UA server for other systems.

It is tested against an OPC UA server in software, **not yet against a real S7-1500**.

## In the PLC (TIA Portal)

1. In the properties of the CPU, switch on the OPC UA server and choose the runtime licence
   for the CPU. Without that licence the server is not allowed to be used.
2. Under the security settings of the server, leave on *Basic256Sha256 – Sign & Encrypt* or
   better. Skipper never uses the out-of-date policies (Basic128Rsa15, Basic256).
3. Import the certificate of Skipper and add it to the trusted clients. You download it with
   *Certificate of Skipper* on the PLC form. All servers of one Skipper installation use the
   same certificate, so a failover needs nothing in the PLC.
4. Make a user for Skipper, or allow guests.
5. In the data blocks, tick *Accessible from HMI/OPC UA* and, for what operators change,
   *Writable from HMI/OPC UA*. Load the PLC.

Menu names differ between versions of TIA Portal.

## In Skipper

On `/eng`, tab **PLCs**, choose *OPC UA* as the kind of device.

| Setting | Meaning |
|---|---|
| Address | `192.168.0.10`, `plc1:4840` or `opc.tcp://plc1:4840/path` |
| Security | Signed and encrypted (default), signed, or none |
| User, password | Empty: without a user. Only with a signed or encrypted connection |
| Approved certificate | Thumbprint of the PLC that Skipper talks to |

**Test connection** shows what the server offers and what is wrong. The first time you
compare the thumbprint of the PLC with the one in TIA Portal and approve it. When the PLC
later shows another certificate, Skipper does not connect until an engineer approves that.
The test runs on the server whose page you have open, so that one must be able to reach the
PLC on port 4840.

**Pick tags…** shows the folders of the PLC. What you tick goes to the
[I/O list](io-list.md), where you link it to objects.

![Picking tags from a PLC](images/opcua-pick-tags.png)

## Addresses

| Address | |
|---|---|
| `"DB_Motor"."Speed"` | Symbol in an S7-1500 |
| `"DB_{name}"."Speed"` | In a template: a data block per object |
| `ns=3;s="DB_Motor"."Speed"` | Any node, by namespace number |
| `nsu=urn:vendor:server;i=1001` | The same, by the name of the namespace |

Upper and lower case matter. The data type is that of the attribute; when it does not fit
the value in the PLC, the tag is bad with a configuration error and the other tags go on.

## Good to know

- Skipper reads each scan group at its own interval, like it does with S7. It does not use
  subscriptions, because the number of monitored items differs a lot per CPU.
- The password is stored encrypted and only works for the address and user it was typed for.
  Change either and you type it again. The key of the certificate is stored encrypted too.
  Several servers need the same `[secrets] key_file` for that (`skipper-fleet` arranges it);
  without a key both are stored readable.
- In a [simulation environment](omgevingen.md) Skipper never connects to the PLC: the tags get
  a place in the simulated PLC.
- PLCs over OPC UA are configured on the screen. `[[plc]]` in the configuration file is for
  S7 only.

## Try it without a PLC

`cargo run -p skipper-opcua --example demo_server -- 4840` starts a server that looks like an
S7-1500. It accepts every client, so use it for trying only.
