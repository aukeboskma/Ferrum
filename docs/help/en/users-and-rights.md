# Users and rights
<!-- screens: /users /roles /rights /directory -->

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

## Roles per department

An operator may operate the whole plant. To arrange that per department, make roles of your own on
*Roles* (`/roles`).

1. Click **+ New role** and give it a name, for example *Operator intake*.
2. Choose which role it is based on. The new role gets the same functions.
3. Choose what the role may do in the rest of the plant, and save.
4. In the table, choose per area what the role may do, and click **Save**.
5. On *Users*, give somebody this role. It is at the bottom of the list of roles.

| Choice | Meaning |
|---|---|
| Operate | give commands, acknowledge and shelve alarms, change recipes of those units; if the role has that function |
| View only | see everything, but no button works |
| Not visible | no objects, values, alarms, trends, batches and recipes of that area |

The choice for an area counts for everything below it. One tank has to be different? Fill in its name at
*Object* and click **Add place**. A display with only objects that somebody may not see disappears from the menu.

The fixed roles, such as *Operator*, can be set per area too. An engineer always sees and operates
everything. A command that asks for a second person needs somebody who may operate there as well.

![Roles](../../images/roles.png)

## Who may do what

*Rights* (`/rights`) shows per function, such as operating valves or changing recipes, which roles
may do it. Your own roles are there too; without a choice of their own they follow the role they are based on.
**Add exception for user** makes a difference for one person.
Under **Confirmation at least** you choose whether a password or a second person is needed.

A change works within ten seconds.

## Windows accounts

On *Windows accounts* (`/directory`) you link groups in Active Directory to a role. People then log in
with their Windows name and password. **Test** tries the settings before you save them.

> Always keep one engineer on the page *Users* itself. That account also works when the Windows domain
> cannot be reached.

More: [Commands and rights](../../operating.md) · [Windows accounts](../../windows-accounts.md).
