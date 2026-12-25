# Receiving values over MQTT

Smart sensors, cameras, IO-Link masters and gateways often publish their values to an MQTT
broker. Skipper can subscribe to them. What arrives becomes an ordinary tag: logging, alarms,
trends, displays and scripts work the same as for a tag in a PLC.

This page is about receiving. For publishing the values and alarms of Skipper itself, and for
setting up a broker, see [mqtt.md](mqtt.md) and [mqtt-broker.md](mqtt-broker.md) (both Dutch). The two are independent: receiving needs no
`[mqtt]` section in `runtime.toml`, and may use another broker.

## Add a broker

In the engineering screen, on the tab **PLCs**, choose **New** and set **Kind of device** to
*MQTT (receive)*. One device is one connection to a broker, whatever the number of sensors
behind it.

| Setting | Meaning |
|---|---|
| Broker | IP address or host name, `:port` when it is not 8883 (with TLS) or 1883 (without) |
| Encrypted (TLS) | On unless the broker cannot do it. The address must then be a name in the certificate of the broker |
| Certificate of the CA | PEM text of the authority that signed that certificate. Empty: one that the operating system trusts |
| User, password | An account that may read the topics. The password is stored encrypted, for this broker and user only |
| Bad after | Seconds without a message after which a value is bad. 0 = never |

With the [broker of the installation](mqtt-broker.md) (Dutch) there is such an account:
`sudo skipper-fleet mqtt show skipper-in` shows all you have to fill in.

On another broker, give Skipper an account of its own that can only read. With Mosquitto, for example:

```
user skipper-in
topic read hall1/#
topic read cameras/#
```

## Pick tags

**Listen and pick tags…** listens to the broker for some seconds and shows every topic that
came along, with the fields in it and the last value. Tick what you need, change the name or
the type, and add the tags to the [I/O list](io-list.md). Then link them to objects there.

![Topics on a broker, and the chosen tags](images/mqtt-receive.png)

Listen longer for sensors that send rarely; what was heard before stays in the list. The
button also tests the connection: when it fails, the reason is shown.

Skipper proposes REAL for every number, because a sensor that sends 21 now may send 21.5
next. Choose DINT for a counter that must be exact.

## Addresses

An address goes in the same field as a STEP 7 address: on an attribute of a template, on an
object, or in the I/O list.

| Address | Meaning |
|---|---|
| `mqtt:hall1/door` | The whole message is the value: `21.5`, `ON`, `open` |
| `mqtt:hall1/sensor3#temperature` | The field `temperature` in a JSON message |
| `mqtt:hall1/sensor3#sensors.0.value` | A field in a group or list; a list counts from 0 |
| `mqtt:hall1/{name}#temperature` | In a template: the name of the object is part of the topic |

Upper and lower case matter. The wildcards `+` and `#` of MQTT cannot be used: a tag has one
topic.

**With many sensors of one kind,** make a template with `{name}` or a parameter in the
address. Every sensor is then an object of that template, and needs nothing but its name.

**Types.** For BOOL, `true`, `on`, `yes`, `online` and every number but 0 are true; `false`,
`off`, `no`, `offline` and 0 are false. Numbers may be text (`"21.5"`). A type without decimals
rounds. Text that is longer than the STRING is cut off. For other words, such as `open` and
`closed`, use a STRING.

## When something does not arrive

| What you see | Meaning |
|---|---|
| Not connected | The broker cannot be reached or refuses the login. The reason is on the diagnostics page and in the log |
| Initial, no value | Connected, but no message with this field came yet. Check the topic and the field with **Listen and pick tags…** |
| Uncertain | The connection was gone for a while, and the broker did not keep the last value. The next message makes it good |
| Bad (CommFailure) with a connected broker | The sensor was silent for longer than **Bad after** |
| Bad (DeviceFailure) | The message came, but the value cannot be used (`null`, text instead of a number, too large), or the broker refuses the topic. The log says why |

- **Set *Bad after*.** A connected broker says nothing about the sensors behind it. Without this
  setting the last value of a sensor with an empty battery stays good for ever. Take a few
  times the interval of the slowest sensor. For sensors with very different intervals, make
  two devices for the same broker.
- Many devices publish `online` and `offline` on a topic of their own. As a BOOL that makes a
  good alarm.
- For a topic that is only sent on an event, such as a camera that sees a person, leave *Bad
  after* at 0 and use the online topic of the camera to know whether it works.
- Let sensors publish with *retain*, so that Skipper has the last value right after a restart.
  A retained value gets the time at which Skipper received it, not the time of the measurement.

## How it works

- A value changes as soon as its message arrives; scan groups have no meaning here. Messages
  in quick succession are all handled, in order. An unchanged value is not logged again, as
  for a PLC.
- A message without the field of a tag leaves that tag as it is, because many devices send
  only what changed.
- Skipper subscribes with QoS 1. Messages that are sent while Skipper is not connected are not
  received afterwards.
- With redundancy only the active server connects.
- In a [simulation environment](omgevingen.md) the values are simulated; the broker is never
  used.

## Not supported

Sending commands to devices over MQTT, wildcards in an address, Sparkplug B, messages that are
not text or JSON, MQTT over WebSockets, and logging in with a client certificate.
