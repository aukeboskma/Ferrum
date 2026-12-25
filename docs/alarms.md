# Alarms

Alarms follow ISA-18.2. You define them on the attributes of a template (limit with
deadband, or a bit) with a priority from 1 (most urgent) to 999, the scale of AVEVA System
Platform. An alarm that returns to normal before anyone acknowledged it stays in the list
until someone does. When it comes in again in the meantime, the list keeps one row with a
count (*12×*), and one acknowledgement counts for all of them.

## Priorities and colours

The screens group the priorities in classes, each with a colour. **Priorities…** on the alarm
page (engineers) sets the limits, the colours and, if you like, a name per class: 1 to 8
classes. Standard are 1–250, 251–500, 501–750 and 751–999. Open screens follow within ten
seconds. The marks on symbols show the number of the class, 1 being the most urgent.

Earlier versions had the priorities 1 to 4. They became 100, 300, 600 and 900: the first
start converts the model and the alarm history once. An import file in which no alarm has a
priority above 4 is converted while it is imported. With more than one
server, update all of them, also those of other pairs, before the next deploy: the old version
cannot read priorities above 255 and still writes the old numbers.

## Alarm line

Every operator screen (operate, process displays, trend, parameters) has an alarm line at the
top, in the colour of the alarm:

- the number of alarms per class; click one for the alarm page with that filter;
- the newest alarm that nobody acknowledged yet; when there are none, the newest one. On a
  process display and on the operate screen, a click on the object opens its faceplate;
- **Acknowledge** for the alarm in the line, and ▲ ▼ to step through the others. After 30
  seconds the line returns to the newest one;
- **Alarm list** opens a window with the active alarms over the screen. You can move it and
  change its size, and from there open the full alarm list.

![Window with active alarms over a process display](images/alarm-popup.png)

When the connection is lost the line turns purple and says that the list is not up to date.

## Alarm page

![Alarm page inside a screen layout](images/alarm-page.png)

`/alarms` has three lists:

| List    | What                                                                       |
|---------|----------------------------------------------------------------------------|
| Current | All alarms that are not normal, without the shelved ones                   |
| Shelved | Alarms that somebody hid for a while: who, why and until when. Only when [shelving](#shelving) is switched on |
| History | One row per alarm, or every event, for a period, newest first              |

On the left is the tree of areas from the plant model, with the number of alarms in the colour
of the most urgent one; it blinks while one is not acknowledged. An alarm belongs to the area
that its object hangs under, and counts in every area above it. An area can hold other areas.
The other choice is per section (the first four digits of a tag such as `PV100101`). A click
filters all three lists. Other filters are priority, state, event and text; text also finds
translated messages. The filters are in the address, so you can bookmark or share a view.

With a [screen layout](screen-layout.md) the page opens between the fixed menu and footer.

While the mouse is over the list, the rows keep their place for up to ten seconds, so a new
alarm never moves another row under the pointer just before a click.

## On your own displays

The display editor has three alarm elements, which can stand on any display and in the fixed
areas of a screen layout:

| Element       | Shows                                         | Settings                               |
|---------------|-----------------------------------------------|----------------------------------------|
| `alarm_line`  | The alarm line, with the window behind it     | `ack`, `counts`                        |
| `alarm_list`  | The active alarms as a table                  | `ack`, `show` (`unacked`), `columns` (`short`, `full`), `colored`, `follow`, `shelve` (standard off) |
| `alarm_areas` | The tree of areas with its marks              |                                        |

![Display with the three elements](images/alarm-visuals.png)

All three have `object` (an area or object: only its alarms and those below it; empty is the
whole plant) and `size` (font size). A click in the tree filters the lists on the same display,
except those with `follow` off. When an alarm line for the whole plant is on the screen, the
one at the top makes room for it. A [screen layout](screen-layout.md#the-alarm-line-in-the-header)
can also switch the one at the top off.

With several server pairs, a server shows the alarms of its own PLCs. A
[screen server](schermserver.md) shows those of all pairs together, and sends an
acknowledgement to the pair that has the alarm.

## One number per alarm

Every time an alarm comes in it gets a number. Its acknowledgement, shelving and return carry
the same number, so the history shows one row per alarm: when it came in, who acknowledged it
and when, when it was gone, and how long that took. A click on the row shows the events.

The database keeps this itself, in the table `alarm_occurrence` of the history database, so a
report reads it without joining events:

```sql
SELECT tag, message, raised_at, acked_at, acked_by, cleared_at, active_for, unacked_for
  FROM alarm_occurrence WHERE raised_at >= now() - interval '1 day' ORDER BY active_for DESC;
```

| Case                                            | What happens                                  |
|-------------------------------------------------|-----------------------------------------------|
| Acknowledged after it was gone                  | Same number; `ended_at` is the acknowledgement |
| Comes in again before anyone acknowledged it    | A new number each time. One acknowledgement fills `acked_at` and `acked_by` of all of them; `ack_event` points at it |
| Restart, takeover, or a PLC that moves to another pair while it is active | Same number |
| Removed from the model while active             | `ended_at` is filled, `cleared_at` stays empty |

`alarm_event.occurrence` holds the number of each event. The table `alarm_event` is otherwise
unchanged. An existing history gets its numbers at the first start, once.

## Shelving

Shelving is switched off until an engineer switches it on with **Shelving…** on the alarm page.
That holds for the whole plant and every screen follows within ten seconds. While it is off
there are no buttons for it, and the API refuses it. An `alarm_list` on a display also needs its
own option `shelve`.

Switching it off takes every alarm off the shelf, so none stays hidden: it is back in the list
within ten seconds, and the history has an `unshelved` with the name of the engineer. A server
that cannot read the switch keeps its last position. The *Shelved* tab stays as long as any alarm
is on the shelf. Without a configuration database shelving cannot be switched on.

Shelving hides an alarm for a while, for example during maintenance. It needs a reason and an
end: 15 minutes to 24 hours, or a date and time at most 7 days ahead. A shelved alarm:

- is not in the list, the banner or the marks on displays and tabs;
- is still evaluated, and its transitions still go to the history;
- returns by itself when the time is over, or earlier with **Unshelve**. If it came and went
  in the meantime it is still waiting for acknowledgement.

Shelving and unshelving are in the alarm history and in the audit trail. The end of the time
is only in the history. Shelves are stored next to the alarm list in the history database
(`alarm_shelf`), so they survive a restart and a takeover by the other node.

## API

| Route                       | What                                                        |
|-----------------------------|-------------------------------------------------------------|
| `GET /api/alarms`           | Current list; `?shelved=true` includes the shelved alarms    |
| `GET /api/alarms/ws`        | WebSocket: the whole list, then only the changed rows        |
| `POST /api/alarms/ack`      | `{tag, alarm}` or `{items: [{tag, alarm}]}`, `comment`       |
| `PUT /api/alarms/shelving`  | `{"on": true}`; engineers. `GET` gives the position        |
| `POST /api/alarms/shelve`   | `{items, reason, minutes}` or `until` instead of `minutes`   |
| `POST /api/alarms/unshelve` | `{items}`                                                   |
| `GET /api/alarms/history`   | `from`, `to`, `q`, `object`, `section`, `priority`, `class`, `event`, `limit`; next page with `before` and `before_id` |
| `GET /api/alarms/occurrences` | The same filters without `event`; one row per alarm         |
| `GET /api/alarms/occurrences/{id}` | The events of one alarm                                |
| `GET`, `PUT /api/alarms/classes` | Priority classes `[{to, color, name}]`, most urgent first; `PUT` for engineers |

Acknowledging and shelving need the operator role.

## In your own screen

`/alarms.js` keeps the list up to date and draws it. The table shows the alarms of the given
objects and everything below them:

```html
<script src="/i18n.js"></script><script src="/session.js"></script><script src="/alarms.js"></script>
<script>
  I18n.init().then(() => SkipperAlarms.list(document.querySelector('#box'), { objects: ['TA100100'] }));
</script>
```

Only the rows in view are drawn, and the runtime sends changes at most four times a second.
