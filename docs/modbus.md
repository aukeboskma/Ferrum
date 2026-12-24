# Devices over Modbus TCP

Skipper reads and writes energy meters, frequency drives, weighing terminals, remote I/O and
other devices over Modbus TCP, next to the S7 PLCs. Their values are ordinary tags: logging,
alarms, trends, displays, scripts and rights work the same as for a tag in a PLC.

Serial devices (Modbus RTU) work through a Modbus gateway. So do other systems for which
there is a gateway to Modbus TCP. DALI lighting can also work [without a gateway](dali.md).

## Add a device

In the engineering screen, on the tab **PLCs**, choose **New** and set **Kind of device** to
*Modbus TCP*.

![Settings of a Modbus device](images/modbus-device.png)

| Setting | Meaning |
|---|---|
| IP address | Address or host name of the device or gateway, `:port` when it is not 502 |
| Unit (slave) | Unit for addresses that do not name one. With its own network connection often 1 or 255 |
| 32-bit numbers | Order of the bytes over two registers. Try another one when a REAL or DINT shows a senseless value while an INT is right |
| Timeout | How long to wait for an answer. Give a slow serial gateway more than its own timeout |
| Pause between requests | For gateways that cannot keep up |
| Registers per request | 125 unless the manual of the device gives a lower number |
| Read along | Registers between two tags that may be read along. More makes fewer requests; 0 is always safe |

Scan groups work as for a PLC. Do not read a serial device faster than it can answer: at
9600 baud count on some tens of milliseconds per request. The diagnostics page shows how long
a cycle takes.

## Addresses

An address goes in the same field as a STEP 7 address: on an attribute of a template, on an
object, or in the I/O list. Parameters work too: `HR{base+2}`.

| Address | Meaning |
|---|---|
| `HR100` | Holding register 100 (read and write) |
| `IR100` | Input register 100 (read only) |
| `CO5` | Coil 5 (read and write) |
| `DI5` | Discrete input 5 (read only) |
| `HR100.3` | Bit 3 of register 100; 0 is the lowest bit |
| `40101` | The same as `HR100` |
| `3/HR100` | Register 100 of unit 3, behind a gateway |
| `HR100(INT*0.1)` | The device holds an INT; the value in Skipper is that times 0.1 |
| `IR40(ULINT*0.001)` | A 64-bit counter in Wh, shown in kWh |

**Counting from 0 or from 1.** `HR100` counts from 0, as the protocol does. The notation with
an area digit in front (`40101`, `30001`, `400101`) counts from 1. Manuals differ: some give
the number from 0, some from 1. When every value looks like that of its neighbour, the
addresses are one off.

**Data types.** The data type of the attribute says how the registers are read: INT and WORD
take one register, DINT, DWORD, REAL and TIME two, `STRING[n]` one per two characters, and
BOOL a coil, a discrete input or a bit of a register. When the device holds another format,
put that in brackets: `INT`, `UINT`, `DINT`, `UDINT`, `REAL`, `LINT`, `ULINT` or `LREAL`, with
a factor if needed. Skipper itself has no 64-bit types: a REAL has about 7 digits, so choose
DINT for an energy counter that must be exact.

A value that does not fit the type, or that is not a number (some meters use that for "not
measured"), gets bad quality.

## Writing

Only holding registers and coils can be written, and the attribute must allow it. All checks
for writing to a PLC apply: rights, confirmation, simulation only, and the audit trail. See
[operating.md](operating.md).

- A number over several registers is written in one request, so the device never gets half.
- A value with a factor is rounded to what the register can hold: 23.04 with `INT*0.1`
  becomes 23.0.
- For a bit of a register Skipper asks the device to change only that bit. Many devices
  cannot do that. Skipper then reads the register, changes the bit and writes it back; if the
  device itself changes another bit in the same few milliseconds, that change is lost. Prefer
  a coil, or a register of its own, for commands.

## When something does not answer

- **Not connected:** nothing at this address answers, or it takes the connection but does not
  answer any request. Check the IP address, the port and the unit.
- **One unit behind a gateway does not answer:** its tags get bad quality and Skipper tries it
  again every 10 seconds. The other units keep being read at their normal speed.
- **A single tag is bad:** the device refuses that address. Skipper finds out which one it is
  and keeps reading its neighbours.
- Many devices accept only one or a few connections. If another system reads the device too,
  that may be the reason that Skipper cannot connect. With redundancy, only the active server
  connects.

In a [simulation environment](omgevingen.md) a Modbus device is simulated, as a PLC is; its
real address is never used.

## Not supported

Modbus RTU or ASCII directly on a serial port, Modbus over UDP, and Modbus/TCP Security (TLS).
Modbus has no passwords: anyone who can reach the device can write to it, so keep these
devices in a network of their own.
