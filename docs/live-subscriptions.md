# Live values per display

A process display (`/hmi`) only receives the tags it shows. It uses `/api/ws?scoped=true`.
The plain `/api/ws` still sends every value; the live table and the editor use it.

The client sends its whole selection:

```json
{"tags":["TA100100.Level","PU100200.Running"],"revision":1}
```

The revision goes up within one connection. The server replaces the selection and answers
with `{"revision":1,"snapshot":[...]}`, followed by `updates` with the same revision. An
empty list stops everything. The client ignores older revisions. A client that falls behind
gets a new snapshot of its own selection.

`web/hmi-live.js` collects the tags: what the renderer reads through `ctx.value()`, plus the
tags an element depends on. Each display, faceplate and popup owns its tags. A shared tag is
followed until the last owner closes. The synoptic in a faceplate belongs to that faceplate.
An owner keeps a tag once it has been read, also for a hidden layer or tab. Code that shows a
value in a display must read it through `ctx.value()`, otherwise the value never arrives.

When the connection drops, the values stay on the screen and are marked as bad. After
reconnecting the selection is sent again. Alarms do not come this way, see
[alarms.md](alarms.md).

Limits: 50,000 tags per connection, 1,024 bytes per tag name, 2 MiB per message. A wrong
selection gives an error and leaves the old one in place. Values are sent at most ten times
per second; a client that blocks for ten seconds is disconnected.
