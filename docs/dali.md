# DALI lighting

Skipper switches and dims lighting on DALI, recalls scenes, and shows failed lamps as alarms.
DALI is a bus of two wires with its own routers. Skipper talks to such a router over the
network, so no extra gateway is needed.

This works with routers that offer the text protocol on **TCP port 50000**, with messages such as
`>V:1,C:13,G:17,L:60#`. For a gateway that speaks Modbus TCP or MQTT, see [modbus.md](modbus.md)
and [mqtt-receive.md](mqtt-receive.md).

## Add a router

In the engineering screen, on the tab **PLCs**, choose **New** and set **Kind of device** to
*DALI lighting (router)*.

| Setting | Meaning |
|---|---|
| Router | Address or host name, `:port` when it is not 50000. Routers in the same workgroup answer for each other, so one device per workgroup is enough |
| Fade | How long the lamps take to change after a command from Skipper |
| Timeout | How long to wait for an answer |

Then **Choose groups and scenes**. Skipper asks the router for its groups and scenes, with the
names they got at commissioning.

![Choosing groups](images/dali-groups.png)

Each group you choose becomes an object of the template `LightGroup`, which is made the first time:

| Attribute | Address | |
|---|---|---|
| `On` | `dali:G{group}.on` | Some lamp is on. Writing true sets 100%, false 0% |
| `Level` | `dali:G{group}.level` | Average of the lamps, in %. Writing sets all of them |
| `Scene` | `dali:G{group}.B{block}.scene` | Last scene, 1 to 16; 0 when something else came after it. Writing recalls a scene |
| `Fault` | `dali:G{group}.fault` | A lamp or device has a fault, with an alarm |
| `Faults`, `FaultList` | `…faults`, `…faultlist` | How many, and which |
| `Power` | `dali:G{group}.power` | In W, as far as the router knows it |

The objects are unsaved changes. Look at them, save and deploy, as with any object. The template is an
ordinary one: change the priority of the alarm or add attributes as you like.

To switch lamps an operator needs the right `light.operate`; operators have it unless you take it
away on `/rights`. A script can write the attributes too, for example to switch a hall off after
the last batch.

## Addresses

| Address | Type | Write | Meaning |
|---|---|---|---|
| `dali:G17.level` | REAL, INT | yes | Level of group 17 |
| `dali:G17.on` | BOOL | yes | On or off |
| `dali:G17.scene` | INT | yes | Scene in block 1 |
| `dali:G17.B2.scene` | INT | yes | Scene in block 2 |
| `dali:G17.fault` | BOOL | | Any fault |
| `dali:G17.lampfault`, `.missing`, `.batteryfault` | BOOL | | One kind of fault: lamp, device that no longer answers, battery of emergency lighting |
| `dali:G17.faults` | INT | | Number of devices with a fault |
| `dali:G17.faultlist` | STRING | | Their addresses; `+3` at the end means three more that do not fit |
| `dali:G17.power` | REAL | | Power in W |
| `dali:1.1.2.15.level` | REAL, INT | yes | One lamp: cluster, router, subnet and device |
| `dali:1.1.2.15.state` | DWORD | | All status bits of one device |

One lamp also has `on`, `fault`, `lampfault`, `missing`, `batteryfault` and `power`. A device that
was switched off on purpose in the router is not a fault.

## How fast

A router tells the level of one lamp per question. A group of 50 lamps takes 50 questions, so
large systems need slower scan groups. The template uses two, which are added to the device: `light`
(5 s) and `light_slow` (60 s, for faults). The diagnostics page shows how long a cycle takes.

A command does not wait for that: it goes in between, and the lamps it touches are read again at once and
after the fade. When somebody uses a wall panel, Skipper sees it in the next cycle, or at once
when **push messages** are on in the routers (a setting in their commissioning software).

## When something is wrong

- **Not connected:** nothing answers at this address, or it is not this protocol. Check the
  address, and whether the server can reach TCP port 50000.
- **A command is refused:** the reason of the router is in the message, for example a group that
  does not exist.
- **Not confirmed:** the router did not answer to a command. Skipper does not send it again by itself;
  the level shows whether it was done.
- **A tag of a group is bad:** the group does not exist or has no lamps.

In a [simulation environment](omgevingen.md) a router is simulated as plain memory, without
lamps: what you write to an attribute is what it shows. The real router is never used.

## Not supported

Colour, relative dimming, storing scenes, starting emergency lighting tests, and the values of light and
presence sensors. The protocol has no password: anyone who can reach the router can switch the
lights, so keep it in a network of its own.

To try it without a router: `cargo run -p skipper-dali --example demo_router`.
