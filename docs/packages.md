# Packages: change visuals, test them, publish them together

A package collects changes to several visuals (displays, symbols, faceplates and menus).
You test them with live values while operators keep working with the old ones. After approval
everything changes for all operators at once, and they get a message about it.

![A package with two changed displays](images/packages.png)

## From change to production

| Status | What it means |
|--------|---------------|
| **open** | Work in progress. The newest saved version of every visual counts. |
| **in review** | Submitted. The versions are fixed; what is saved later does not go along. |
| **approved** | Ready to publish. |
| **published** | All operators have the new versions. |
| **rolled back** | Operators have the versions of before the package again. |

1. Change a visual in the editor and save it with *Put in package*, or collect visuals on the
   page *Packages* (`/packages`) with *Add visuals*.
2. Write the message for the operators, and per visual what changes for them.
3. *Test*, and record the result with *Tested: good* or *Not good*.
4. *Submit for approval*. Somebody else approves or rejects it, with their own password.
5. *Publish to operators*.

The package shows per visual what was added, changed and removed since the version operators
have, and warns when it uses objects that are not deployed or visuals that operators do not have.

A visual is in one active package at a time, and cannot be released or removed on its own
meanwhile. Visuals outside a package are released from the editor as before.

### Approval by a second person

Whoever made or edited the package, submitted it, or saved one of its versions cannot approve
it. An engineer can turn this off under *Settings*, for a site with one engineer. It
cannot be turned off when the rights page asks for a second person for approving.

### Publishing and rolling back

Publishing is all or nothing: every visual and the message go in one database transaction. Open
displays refresh by themselves, within about ten seconds. An operator with a faceplate or dialog
open keeps it; the display refreshes after it is closed, or with *Refresh now*.

*Roll back* asks for a reason and gives operators the previous versions, with a message. It is
refused when one of the visuals was released again after the package.

## Testing

![A display in test mode](images/package-test.png)

*Test* opens the process displays in a tab with the versions of the package. The purple bar says
so all the time. Only that tab is in test mode; workstations never are. *Compare with operators*
switches to what operators see now.

**Operating in a test works on the real PLC**, unless the environment is a
[simulation](omgevingen.md). In a normal environment all commands from the test tab are therefore
blocked, including those of scripts that run when a display opens. You can allow them in the bar,
which then warns in red. The rights, confirmations and audit trail are the usual ones, and the
audit trail names the package.

The valve drawing chosen per object has no versions, so it cannot be changed in test mode.

## Objects and templates are not in a package

They are deployed on their own. A server reads and writes a PLC with one version of an object, so
a new version cannot run next to the old one for a test, as a drawing can. Test objects in a
separate test or simulation environment, deploy them, and then publish the visuals that use them.

The deploy screen has a field for a message to the operators; Skipper adds the changed objects.

## Messages for operators

![An operator gets the message](images/notices.png)

A message appears in the corner of the operator screens, and the button next to *Log out*
shows how many are unread. *Got it* marks it as read, for that user only. A message
counts as unread for 14 days.

*Messages* (`/notices`) keeps them all. Search by object, display or text to see what changed
and when. Engineers can write a message themselves and withdraw one.

## Rights

Set them on the page *Rights* ([operating.md](operating.md)). Engineers have all four; operators
get them only when you give them.

| Function | Allows |
|----------|--------|
| `package.edit` | make, change, submit, publish and roll back packages |
| `package.approve` | approve or reject, publish and roll back |
| `package.test` | test a package |
| `notice.write` | write and withdraw messages |

Everything done with a package or message is in the audit trail.
