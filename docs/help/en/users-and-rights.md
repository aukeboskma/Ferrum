# Users and rights
<!-- screens: /users /rights /directory -->

## Adding a user

1. Open *Users* (`/users`) and click **+ New user**.
2. Fill in the name and a password of at least 8 characters.
3. Choose the role:

| Role | May |
|---|---|
| Viewer | look only |
| Operator | operate the plant, see trends, recipes and parameters |
| Maintenance | operate devices by hand, reset faults, suppress alarms and simulate feedback; no phases, recipes or parameters |
| Supervisor | what an operator may, and change recipes and parameters and write messages |
| Engineer | everything |

Give everybody an account of their own. Otherwise the audit trail does not tell who did something.

Somebody left? Switch the account off, or delete it. It works at once, also when that person is still
logged in.

![Users](../../images/users.png)

## Who may do what

*Rights* (`/rights`) shows per function, such as operating valves or changing recipes, which roles
may do it. **Add exception for user** makes a difference for one person.
Under **Confirmation at least** you choose whether a password or a second person is needed.

A change works within ten seconds.

## Windows accounts

On *Windows accounts* (`/directory`) you link groups in Active Directory to a role. People then log in
with their Windows name and password. **Test** tries the settings before you save them.

> Always keep one engineer on the page *Users* itself. That account also works when the Windows domain
> cannot be reached.

More: [Commands and rights](../../operating.md) · [Windows accounts](../../windows-accounts.md).
