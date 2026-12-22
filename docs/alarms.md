# Alarms

Alarms follow ISA-18.2. You define them on the attributes of a template (limit with
deadband, or a bit) with a priority from 1 (highest) to 4. An alarm that returns to normal
before anyone acknowledged it stays in the list until someone does.

![Alarm page](images/alarm-page.png)

## Alarm banner

Every operator screen (operate, process displays, trend, parameters) has a banner at the top:

- the number of alarms per priority; click one for the alarm page with that filter;
- the most urgent alarm: not acknowledged first, then by priority, then the newest. A blinking
  dot means it is not acknowledged. On a process display and on the operate screen, a click
  on the object opens its faceplate;
- ▲ ▼ to step through the other alarms. After 30 seconds the banner returns to the most
  urgent one;
- **Acknowledge**, and **Alarm list**, which folds out the whole list.

When the connection is lost the banner turns purple and says that the list is not up to date.

## Alarm page

`/alarms` has three lists:

| List    | What                                                                       |
|---------|----------------------------------------------------------------------------|
| Current | All alarms that are not normal, without the shelved ones                   |
| Shelved | Alarms that somebody hid for a while: who, why and until when              |
| History | Every transition from the journal, for a period, newest first              |

On the left are the counts per area and unit of the plant model, or per section (the first
four digits of a tag such as `PV100101`). A click filters all three lists. Other filters are
priority, state, event and text; text also finds translated messages. The filters are in the
address, so you can bookmark or share a view.

While the mouse is over the list, the rows keep their place for up to ten seconds, so a new
alarm never moves another row under the pointer just before a click.

## Shelving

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
| `POST /api/alarms/shelve`   | `{items, reason, minutes}` or `until` instead of `minutes`   |
| `POST /api/alarms/unshelve` | `{items}`                                                   |
| `GET /api/alarms/history`   | `from`, `to`, `q`, `object`, `section`, `priority`, `event`, `limit`; next page with `before` and `before_id` |

Acknowledging and shelving need the operator role.

## In your own screen

`/alarms.js` keeps the list up to date and draws it. The table shows the alarms of the given
objects and everything below them:

```html
<script src="/i18n.js"></script><script src="/session.js"></script><script src="/alarms.js"></script>
<script>
  I18n.init().then(() => FerrumAlarms.list(document.querySelector('#box'), { objects: ['TA100100'] }));
</script>
```

Only the rows in view are drawn, and the runtime sends changes at most four times a second.
