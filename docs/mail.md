# E-mail about alarms

Skipper mails alarms, [events](events.md) such as a line that stands still, and messages about
itself, to who must know. An engineer sets it up on
*E-mail* (`/mail`, workspace *Administration*).

![E-mail](images/mail.png)

## Mail server

Name, port, encryption and sender address; a user name and password when the server asks for
them. **Send test mail** uses what is on the screen, before you save it.

An internal mail relay that accepts mail from the Skipper servers without a password is the
simplest. A password only goes over an encrypted connection. It is stored encrypted
in the configuration database; the key is in a file on the servers. The page never shows the
password, and asks for it again when the server or the user changes.

- **With `skipper-fleet`** every server gets the same key by itself.
- **A server that works alone** makes `/var/lib/skipper/secret.key`. Include it in your backup.
- **Several servers without `skipper-fleet`** need the same key file, readable for Skipper only:
  `openssl rand -hex 32 > /etc/skipper/secret.key`, and in `runtime.toml`

  ```toml
  [secrets]
  key_file = "/etc/skipper/secret.key"
  ```

  Without it the password stays readable in the database, and the page says so.

A password from an older version is encrypted as soon as the server has a key. Backups from before
that still hold it readable: change the password if others can reach those. When the key is lost,
or a backup goes to another installation, type the password again.

Microsoft 365 is ending sending with a user name and password. Skipper has no other way to log
in there (OAuth) yet: use a relay.

## Rules

A rule says who gets which mails:

| Setting | Meaning |
|---|---|
| Priority | Alarms from 1 up to this one |
| Objects | Only these and everything below them |
| Only when it lasts | Not for an alarm that is over within so many minutes |
| Only when nobody acknowledged it | For example: after 10 minutes, to the manager |
| Also when it is over | A second mail when the alarm has gone |
| Events | See [below](#events) |
| Skipper itself | Connection with a PLC lost, system alarms (VMs, services, limits; see [systeembewaking.md](systeembewaking.md)), another server took over, a script failed |
| Days and hours | 17:00 to 07:00 goes through the night; the night belongs to the day it starts |
| At most one mail per | What comes in between goes together in the next mail |

- An alarm is mailed once for as long as it is in the alarm list, also when it comes and goes
  (*12×*). With *Also when it is over* it is mailed again when it returns.
- Alarms that come together go in one mail; Skipper waits ten seconds for that.
- [Shelved](alarms.md) alarms are not mailed, nor are alarms from before the rule was made
  or changed to other alarms.
- Every address gets its own mail, so a wrong one does not stop the others.

## Events

An [event](events.md) is a period in which a condition is true, such as a line that stands still.
Tick **Events** in a rule to mail them:

![A rule for events](images/mail-events.png)

| Setting | Meaning |
|---|---|
| Only when it lasts this long | Counted from the begin of the event. An event never counts before the number of seconds in its condition |
| Only when nobody has chosen a reason | For example: after 30 minutes, to the shift leader |
| Also when it is over | A second mail with the duration and the reason |
| These conditions | None ticked: all of them, also those that are made later |

- The mail has the begin, the duration so far, the reason if there is one, and a link to the page
  Events. Every event is mailed once per rule, also when another server takes over.
- Days and hours look at when the event began, as with alarms.
- Events from before the rule was made or changed are not mailed. Nor is a finished event that
  Skipper hears of more than an hour late, for example from a calculation over the past.
- *Priority* and *Objects* are for alarms only.

## Screenshots

Operators and engineers mail [screenshots](screenshots.md) over the same mail server. *Screenshots
may also go to these domains* says where to, next to the domain of the sender.

## When something is down

- **Mail server:** Skipper keeps trying for 24 hours, first after half a minute and later every
  half hour. The table on the page shows what was sent, what waits and why.
- **Skipper server:** the active server of a pair sends. After a switchover the other one goes on
  where the first was: what waited is sent, and what was mailed is not mailed again. When a
  server stops in the middle of sending, one mail can arrive twice.
- **Skipper as a whole, or the network:** then there is no mail. Do not use mail as the only
  protection for people or product.

Sent mails stay for 90 days in the history database (`mail_out`). A new
[environment](omgevingen.md) starts without a mail server and rules, so a simulation mails
nobody until an engineer sets that up.
