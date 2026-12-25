# Events with a reason
<!-- screens: /events -->

An event is a period in which something was the case, for example that a machine stood still. You
choose the reason, and Skipper adds up which reason costs the most time.

![Events and the time per reason](../../images/events.png)

## Choosing a reason

1. Open *Events* (`/events`). Tick **Only without a reason** to see what is still open.
2. Click **Choose a reason**. That is possible while the event is still going on.
3. Add a comment if you like.

In the trend an event is a bar above the lines. Without a reason it is hatched.

## For engineers

1. Click **Formula…** in the [trend tool](trends.md) and type a condition, such as
   `PA100100.Power < 1`.
2. Open **Keep as a tag**, give it a name and tick that events are registered. Say after how many
   seconds a period counts and which list of reasons goes with it.
3. Save and deploy.

**Reasons…** on the page *Events* changes the lists. To get a mail when a standstill takes too long,
see [Workstations and e-mail](workstations-and-mail.md).

More: [Events in detail](../../events.md).
