# Workstations: several monitors, any resolution

An operator PC shows Skipper full screen on all its monitors with the **Skipper client** for
Windows. The client has no screens of its own: it opens the ordinary web screens. An update of
the server therefore reaches every PC by itself. What each monitor shows is set up in Skipper.

![Setting up the monitors of a workstation](images/workstations.png)

## Installing the client

You need Windows 10 or 11, 64 bit, with the WebView2 Runtime of Microsoft (part of Windows 11
and of most installations of Windows 10; the client says so when it is missing).

1. Put `skipper-client.exe` in a fixed place, for example `C:\Skipper\`. It is one file, without
   an installer. It comes from the workflow *Windows client* on GitHub (artifact
   `skipper-client-windows`). It is not signed yet, so Windows warns the first time.
2. Start it. Under *Found on this network* it lists the servers that answer; choose *Add* for the
   screen server, or for both when there are two. Is it not there? Type in the address, such as
   `https://scada-a:8443`, one per line. See [Finding the servers](#finding-the-servers).
3. With a self-signed certificate the client shows its fingerprint. Compare it with the log of
   the server and approve it:

   ```bash
   journalctl -u skipper-runtime | grep fingerprint
   ```

4. Log in on one monitor. The other monitors follow, and so they do when you log out.

Settings of the client: name of the workstation (the computer name by default), start with
Windows, keep the monitors on, and *locked*. On a locked workstation only an engineer gets
*Close* and *Client settings* in the menu ☰. Without a server you get in with
`skipper-client.exe --setup`. Locking prevents mistakes; it does not protect against somebody
with access to Windows itself.

## Finding the servers

When the settings open, the client asks one question on the network of the PC: which Skipper
servers are here? The servers answer by themselves (mDNS and DNS-SD, open standards; UDP port
5353). The client does not try addresses or ports, because old PLCs on the same network may not
withstand that. The question goes out twice, one second apart, and only when somebody opens the
settings or presses *Search again*.

- **Other VLANs.** The question does not cross a router. A server in another VLAN is not in the
  list: type in its address. With an mDNS reflector on the router or switch it does show up.
- **PLC servers** that leave the screens to a [screen server](schermserver.md) do not answer.
- **Trust.** Anybody on the network can answer, so the list is only a suggestion. The certificate
  is checked and approved as for an address that was typed in.
- **What a server tells**, without a login: host name, port, name and kind of the environment,
  and whether it is a screen server. When it starts it also announces itself with a few of these
  small packets. `discovery = false` under `[api]` in `runtime.toml` turns all of it off. A server
  whose `bind` is one address only answers on that network.
- **Address.** The list gives an IP address. With a certificate of your own CA that is only valid
  for a name, set `url = "https://scada-a.example:8443"` under `[api]`: clients then get that.
- **Firewall.** The server needs UDP 5353 open for the client. The firewall of Windows normally
  lets the answers through; a company policy may block them.

Both the server and the client need a version with this function.

## Setting up the monitors

Open *Workstations* (`/stations`, engineers) in the workspace *Administration*. A PC appears there
after its first login, with its monitors as they stand on the desk. Click a monitor:

| Setting | Meaning |
|---|---|
| Use for Skipper | off: the client leaves this monitor to Windows |
| Layout | whole monitor, two side by side, two on top of each other, one large and two small, four |
| Size | of texts and buttons: by resolution, or a fixed percentage |
| Alarm line | on or off for this monitor |
| Shows | per pane: a process display, the alarms, a (shared) trend or the live values |
| Chosen displays open on | a click on a button or tab in this pane opens the display in another pane or on another monitor |
| Tabs to other displays | off: the pane keeps its display |
| Header and footer | the standard screen layout, another one, or none; per pane |

*Sound for unacknowledged alarms* plays on monitor 1 until the alarms up to that priority
[class](alarms.md#priorities-and-colours) are acknowledged. After saving, the workstation follows within 15 seconds, without anybody there.
Changes are in the audit trail.

Monitors are numbered from left to right as they are placed in Windows (*Settings > System >
Display*); monitors above each other from top to bottom. Without a set-up monitor 1 shows the
start display, 2 the alarms and 3 the trend.

A display pane with *Tabs to other displays* on shows the fixed header and footer of a
[screen layout](screen-layout.md): the standard one, or the one chosen at *Header and footer*.

## Resolutions

- A process display always fits its pane and keeps its proportions; it is drawn as vectors, so
  it stays sharp on 4K.
- The rest of the screens is made for 1920 × 1080 (or upright 1080 × 1920). *By resolution*
  makes texts and buttons larger or smaller for each pane, so they stay readable on a 4K
  monitor at 100%.
- Every monitor may have its own scale in Windows.
- On an ultrawide monitor, two or three panes use the width better than one display.

## Two servers

The client tries every server every two seconds. When the current one does not answer for six
seconds, or is the standby node for longer than twenty seconds, all monitors go to the other
one. The client does not go back by itself. If no server answers, every monitor says so instead
of showing old values.

- **A server that hangs** still accepts connections. So the client also asks a small question
  every ten seconds. Two questions in a row without an answer within four seconds count as down;
  the change then takes up to about half a minute.
- **Login.** You stay logged in when both servers use the same configuration database, as screen
  servers and a redundant pair do. The client only takes the login along to a server in its own
  settings, and never from HTTPS to HTTP. With separate databases you log in again.
- **Certificate.** Every server has its own. When you approve the one of the server in use, or save
  the settings, the settings window also asks about the others. Was a certificate replaced later?
  Then the monitors keep working, the list on *Workstations* says for that PC which certificate is
  not approved, and opening the settings of the client shows it. The client never approves one by
  itself. With certificates of your own CA that Windows trusts there is nothing to approve.

## Updating the client

The client updates itself from the Skipper server, so this also works without internet. A new
client is only needed when the client itself changes; new screens come from the server anyway.

1. Get the new `skipper-client.exe` (see [Installing the client](#installing-the-client)).
2. Open *Workstations*, choose the file under *Update of the client*, enter your password and
   choose *Hand out to all PCs*. The list shows per PC whether it is up to date.

Every client asks its server once a minute. It updates by itself just after it starts, or when
nobody has been logged in for a minute. If somebody is logged in, the first monitor says that a new
version is ready: *Update now* or *Later* (asks again after 8 hours). All monitors of that PC are
black for about ten seconds.

- **It does not start?** When the new client does not open its windows within a minute, the old one
  comes back and does not try that file again. The reason is in the list and in `client.log`.
- **Back to an older version:** hand out the older file. Versions from before this function cannot
  be handed out.
- **Trust:** the client only takes a file over HTTPS, from its own server with the certificate you
  approved, and checks its SHA-256. The program is not code-signed: whoever has the password of an
  engineer decides what runs on the operator PCs. Every upload is in the audit trail.
- **Folder:** the Windows user must be allowed to write in the folder of the client. In
  `C:\Program Files` that is normally not so; use for example `C:\Skipper\`.
- **First time:** a client from before this function has to be replaced by hand once.

## In a browser

The same page works without the client, for example on Linux:
`/station?station=NAME&screen=2`, with Edge or Chrome in kiosk mode. You then place the windows
yourself, and sound needs one click first.

## When something is wrong

The client writes `%LOCALAPPDATA%\Skipper\client.log`: monitors, chosen server, certificates and
pages that did not load. The settings are in `%APPDATA%\Skipper\client.json`.

## From the Ferrum client

Skipper used to be called Ferrum. Close the old client, start `skipper-client.exe` once and
delete `ferrum-client.exe`. The new client takes over the servers, the approved certificates and
starting with Windows.

## Building

`cargo build --release -p skipper-client` on Windows, with
`RUSTFLAGS="-C target-feature=+crt-static"` for one file without a separate C runtime.
`apps/skipper-client/tests/smoke.py` runs the result against test servers; CI does both.
