# Demo plant

A small made-up plant on two simulated PLCs, with displays: a menu, an overview, three P&ID
displays (intake, pasteuriser, storage) and a trend display for each. `deploy/fleet` installs it
when there is a VM with the role `plc-sim`; see `docs/beheer-vm.md`.

| File | What |
|---|---|
| `demo-plant.json` | Devices, templates and objects, for `skipper import` |
| `demo-displays.json` | Displays, faceplates, the screen layout and the texts of the batch steps, for `skipper-runtime --load-displays` |
| `model.py`, `displays.py` | Make these two files |

The JSON files are generated. Change the scripts and run them:

```bash
python3 -B model.py && python3 -B displays.py
```

The behaviour of the valves, pumps and the pasteuriser is in
`apps/skipper-runtime/examples/demo_plc/plant.rs`. To try it on one machine:

```bash
cargo run -p skipper-runtime --example units_demo_plc -- deploy/examples/demo-plant/demo-plant.json 127.0.0.1:10103
```

Start it a second time on port 10104 for `PLC2`.

What there is to see:

- The tanks fill and empty in turn; valves, pumps and flow lines follow.
- *Batches* (`/batches`): the pasteuriser makes a batch in 14 minutes and starts the next one a
  minute later; a tank has a batch from filling until it is empty. Batches of the same two hours
  share a work order. The numbers come from `demo_plc/batches.rs`.
- Every 15 minutes a device goes into fault, for a minute and a half or until you reset it.
- Lower the setpoint of `TIC150160` below 71.5 °C: the pasteuriser raises an alarm and sends the
  milk back to the balance tank.
- Hold on `WW150100` or on a phase of a tank: the area gets a yellow frame in the menu.
