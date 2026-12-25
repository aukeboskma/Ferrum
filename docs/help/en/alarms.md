# Alarms
<!-- screens: /alarms -->

## The alarm line

At the top of the screens is the most recent alarm that nobody acknowledged yet, in the colour of its
priority. The numbers beside it count the alarms per class; class 1 is the most urgent.

- **Acknowledge** says: I have seen it. ▲ and ▼ go to the other alarms.
- Click the object to open its faceplate.
- **Alarm list** opens a window with all active alarms over your screen.

A **purple** line means that the connection is gone. The list is then not up to date.

![Window with active alarms over a process display](../../images/alarm-popup.png)

## Acknowledging

Acknowledging does not solve anything in the plant. It only shows that somebody knows about it.

| State | What it means |
|---|---|
| active, unacknowledged | It is going on and nobody has responded yet |
| active, acknowledged | It is going on and somebody knows |
| returned, unacknowledged | It is over, but nobody saw it. It stays in the list until somebody acknowledges it |

*12×* means that the alarm came twelve times. One acknowledgement counts for all of them.

## The alarm page

*Alarms* (`/alarms`) has the lists **Current** and **History**, and **Shelved** when an engineer
switched [shelving](#shelving-an-alarm) on. Choose an area on the left and filter on priority, state or text. A filter is in the address, so you can bookmark it.

![Alarm page](../../images/alarm-page.png)

In **History** there is one row per alarm: when it came, who acknowledged it and how long it took.
Click a row for the details. **Excel** saves the list.

## Shelving an alarm

During maintenance an alarm can be in the way. **Shelve…** hides it for a while. This is switched off
until an engineer switches it on, so you may not have the button.

1. Choose the alarm, or tick several.
2. Fill in the reason and how long: 15 minutes to 24 hours, or until a moment at most 7 days ahead.
3. It comes back by itself, or earlier with **Unshelve**.

The alarm goes on being recorded. Alarms of Skipper itself (area *System*) cannot be shelved: solve
the cause, or let an engineer change the limit.

## For engineers

- You make an alarm on an attribute of a template: a limit or a bit, with a priority of 1 (most
  urgent) to 999. See [Your first object](first-object.md).
- **Shelving…** on the alarm page switches shelving on or off for the whole plant. Switching it off
  puts all shelved alarms back in the list. An alarm list on your own display has its own option
  *Button to shelve*, off for a new list.
- **Priorities…** on the alarm page sets the classes and their colours.
- You can also put an alarm line or list on your own displays.

More: [Alarms in detail](../../alarms.md).
