# Diagnostics

Open **Diagnostics** in the workspace *Administration*, or `/diagnostics`. It needs the engineer role, changes
nothing and refreshes every two seconds.

- **PLC connections and scan groups:** state, connections, overruns and item errors per PLC.
  Per scan group the wanted and actual interval, the duration, the last finished scan and the
  last scan in which every item was read well. One wrong address is enough to let that last
  time run up.
- **Historian and buffering:** connection, samples written, the queue in memory and on disk,
  and samples lost. The button tests connecting and `SELECT 1`, not the writing speed.
- **MQTT publishing:** broker, topics, messages offered, deadband and the last error. A
  standby node does not publish.
- **Browser connections:** connections, and what process displays receive
  ([live-subscriptions.md](live-subscriptions.md)).

A PLC value that does not change gives no update. The driver therefore measures the scan
times itself; the age of a value says nothing about the connection.

Counters start at zero when the runtime starts. The queues of alarms and audit events are not
shown yet. The same data is at `GET /api/diagnostics`.
