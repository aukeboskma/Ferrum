# Workstations and e-mail
<!-- screens: /stations /mail -->

## Operator PCs

The **Skipper client** for Windows shows Skipper full screen on all monitors of a PC. On
*Workstations* (`/stations`) you choose what each monitor shows.

1. Put `skipper-client.exe` in a fixed folder, such as `C:\Skipper\`, and start it.
2. Choose the server it finds, or type in the address.
3. Log in on one monitor. The PC then appears on the page *Workstations*.
4. Click a monitor there and choose its layout and what it shows: a display, the alarms, a trend.

The PC follows within 15 seconds after you save.

![Setting up the monitors of a workstation](../../images/workstations.png)

**Sound for unacknowledged alarms** is a setting per PC. A new version of the client you hand out to
all PCs on the same page.

## E-mail about alarms

On *E-mail* (`/mail`) you decide who gets which mails.

1. Fill in the mail server and click **Send test mail**.
2. Click **+ New rule** and fill in the addresses.
3. Choose what it is about: alarms up to a priority, [events](events.md) that take too long, or
   messages of Skipper itself, such as a lost PLC.
4. Choose when: always, or for example only in the evening and at night.

Two settings prevent too many mails: *only when it lasts this long*, and *only when nobody has
acknowledged it*.

**Sent mails** on the page shows what was sent and what did not arrive at the mail server.

> When the network or Skipper itself is down there is no mail either. Do not use mail as the only
> protection for people or product.

More: [Workstations](../../workstations.md) · [E-mail](../../mail.md).
