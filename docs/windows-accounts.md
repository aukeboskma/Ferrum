# Logging in with Windows accounts

Users log in to Skipper with their Windows name and password. Groups in Active Directory
decide the role. An engineer sets this up on *Windows accounts* (`/directory`, link on
*Users*); there is nothing in a configuration file.

![Windows accounts](images/windows-accounts.png)

## Setting up

You need from the administrator of the domain:

1. **The name of the domain**, in full: `example.lan`.
2. **One or more domain controllers**, by the name in their certificate. When the first does
   not answer, Skipper tries the next.
3. **An encrypted connection:** LDAPS (port 636) or StartTLS (port 389). Skipper never sends a
   password without encryption. The Skipper servers must be able to reach that port.
4. **The certificate of the authority** that signed the certificate of the domain controllers
   (a `.pem`, `.crt` or `.cer` file), when the domain has its own authority.
5. **A group per role**, for example `SCADA-Operators` for *operator* and `SCADA-Engineers`
   for *engineer*. Members by way of another group count too. Who is in more than one gets
   the highest role.

Skipper needs no service account in the domain: it asks the domain controller with the account
that logs in. **Test** tries the settings with a real account before you save them, and tells
the groups that it found and those that do not exist.

## How it works

- The name can be typed as `jan`, `EXAMPLE\jan` or `jan@example.lan`. It is one user in the
  audit trail.
- Rights per user and per function work as for other users, on [*Rights*](operating.md). So
  do the password and the second person for critical commands.
- **Skipper's own users come first.** A name on *Users* is never looked up in the domain, also
  when that user is switched off. Keep at least one engineer there: that account works when no
  domain controller can be reached.
- A login counts for 12 hours (to be set). After that Skipper asks for the password again. So
  an account that is switched off in Windows, or taken out of a group, keeps its role for at
  most that long. Changing the domain, the servers or the groups on this page ends all
  logins with a Windows account at once.
- Who is logged in stays logged in when the domain controller goes down; logging in anew is
  then impossible, and the screen says so.
- Skipper does not store Windows passwords. Scripts that use HTTP Basic authentication need a
  user of Skipper itself.

Users type their name and password; Skipper does not take over the Windows login by itself. On
a shared control room PC that would register every action in the name of whoever started
Windows.

A new [environment](omgevingen.md) takes over the settings of this page, but not who is
logged in.

## Testing without a domain

`scripts/test-ad.sh` starts a domain controller (Samba) with a few accounts, for the test
`directory::tests::domain_controller` or to try the page.
