# When something is wrong

Look at the **name of the environment** at the top right first. In a simulation the values are not
real.

## On the screen

| What you see | What it means | What to do |
|---|---|---|
| The alarm line is purple | This screen has no connection with the server; the list is old | Check the network of this PC. It comes back by itself |
| A red bar *No connection to …* | A server pair does not answer. The values of its PLCs are old and you cannot operate them | Warn an engineer |
| Values are marked as not good | Skipper cannot read the PLC or the address | Engineer: open `/diagnostics` |
| *Status of this server* or *This server shows no screens* | You opened the address of a server that only reads PLCs | Open the address of the screen server; the status page links to it |
| A display is missing | It was not released yet | Ask an engineer |
| A command is refused | The message says why | See [A button is grey or refuses](displays.md#a-button-is-grey-or-refuses) |
| *Too many wrong attempts* | Five wrong passwords | Wait five minutes |

**Not sure whether a command arrived?** Look at the plant first. Skipper never repeats a command by
itself.

## For engineers

### A PLC gives no values

1. `/diagnostics`: is there a connection? When only some tags are bad, the address of those tags is
   wrong or the data block is not in the PLC.
2. Is the PLC switched on in Skipper (*Enabled*), and did you deploy after the last change?
3. Check the address, rack and slot. An S7-300 usually has slot 2, an S7-400 slot 3.
4. Can the server reach the PLC? For S7 that is TCP port 102. From another VLAN the firewall has to
   allow it.
5. Is every connection of the PLC in use? Close other programs that are connected.

### I changed something and see nothing of it

| You changed | Still needed |
|---|---|
| an object, template or PLC | save **and** deploy |
| a display, symbol or faceplate | save **and** release |
| a display in a package | publish the package |
| a formula | save and deploy |

### A script does nothing

Open `/system` and search for the name of the script. The line that went wrong is there. A script that
took too long is switched off until the next deploy.

### There is a gap in the trend

A grey hatched area: no server was collecting at that time. `/system` tells why. A straight line is no
gap: the value did not change by more than the deadband.

## Asking for help

Make a [screenshot](messages-and-screenshots.md) with **F8**. The display, the time and the environment
are on it. Say what you did just before.
