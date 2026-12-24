# E-mail about alarms

Skipper mails alarms, and messages about itself, to who must know. An engineer sets it up on
*E-mail* (`/mail`, link in `/ide`).

![E-mail](images/mail.png)

## Mail server

Name, port, encryption and sender address; a user name and password when the server asks for
them. **Send test mail** uses what is on the screen, before you save it.

An internal mail relay that accepts mail from the Skipper servers without a password is the
simplest. A password only goes over an encrypted connection. It is stored readable in the
configuration database, because the mail server asks for it, so use an account that is only for
this. The page never shows it, and asks for it again when the server or the user changes.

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
| Skipper itself | Connection with a PLC lost, system alarms (VMs, services, limits; see [systeembewaking.md](systeembewaking.md)), another server took over, a script failed |
| Days and hours | 17:00 to 07:00 goes through the night; the night belongs to the day it starts |
| At most one mail per | What comes in between goes together in the next mail |

- An alarm is mailed once for as long as it is in the alarm list, also when it comes and goes
  (*12×*). With *Also when it is over* it is mailed again when it returns.
- Alarms that come together go in one mail; Skipper waits ten seconds for that.
- [Shelved](alarms.md) alarms are not mailed, nor are alarms from before the rule was made
  or changed to other alarms.
- Every address gets its own mail, so a wrong one does not stop the others.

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
