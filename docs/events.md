# Events with a reason

A condition that Skipper watches, such as a machine that stands still. Every period in which it
is true becomes an event, with its begin, end and duration. An operator chooses the reason, and
an overview shows which reason costs the most time.

![Events and the time per reason](images/events.png)

## Make a condition

1. Click **Formula…** in the trend tool and type a condition, for example
   `PA100100.Power < 1` or `not PA100100.Running and TA100100.Level > 10`.
   See [calculations.md](calculations.md) for what a formula can do.
2. Open **Keep as a tag**, give a name and tick **Register events**.
3. Say after how many seconds a period counts, and which list of reasons goes with it. Several
   conditions can share a list.
4. Save, and deploy in Engineering.

This makes an object of the template `EventCondition` with the tag `<name>.Active`. On a template
of your own it works as well: next to a formula in the address field are the seconds and the
list. Without seconds an attribute has no events. Every object of the template then has them.

The begin and the end are as exact as the interval of the formula, 10 seconds unless you say
otherwise. A period does not end because values are missing for a while; when the condition
turns out to be false afterwards, it ended when they went missing.

## Choose the reason

On **Events** (`/events`, also a button in the trend tool) an `operator` clicks **Choose a reason**, also while the event is still
going on. A comment is optional. Who chose what, and what it was before, is in the audit trail.

![Choose a reason](images/event-reason.png)

An `engineer` fills the lists with **Reasons…**, one reason per line. `Technical > Pump fault`
puts it in the group *Technical*. A reason that you take off a list stays with the events that
have it.

The overview adds up the time within the chosen period, and follows the search field. **Excel**
gives all events of the period.

## In the trend

![An event in the trend](images/event-trend.png)

Above the lines is a bar for each event that has to do with a pen: of the tag itself, of another
tag of its object, or with a condition that uses the pen. It shows the reason; without one it is
hatched. Click a bar to zoom in on it. From the list, click the tag to see an event in the trend. The **Phases** switch hides these bars too.

## Over the past, and late values

Events follow from the stored results of the condition. [Calculate it over the
past](calculations.md#over-the-past) and you have the events of that time as well. When values
reach the history late, the events are corrected. A reason stays with the event that covers most
of the same time. An event that turns out not to have happened disappears from the list.

## E-mail

Put an alarm on the attribute with the condition, and choose in the mail settings who gets it
([mail.md](mail.md)). The alarm comes when the condition becomes true, unless it has a delay.

## Reports

The data warehouse has the view `rpt.event`, with the unit, batch, work order, product and shift
of each event ([datawarehouse.md](datawarehouse.md#events-with-a-reason)).

In the history database the events are in the table `event` and the reasons in `event_reason`.
