# Workspaces

The screens of Skipper are divided over five workspaces. The header has the colour and the
name of the workspace you are in, and next to it only the screens of that workspace.

![The button at the top left opens the list of workspaces](images/workspaces.png)

| Workspace | Colour | Screens | For |
|---|---|---|---|
| Operation | grey | Process displays, Alarms, Manual entry, Objects, Messages | everybody |
| Analysis | teal | Trend, Batches, Events, Screenshots, Audit | everybody; Audit for engineers |
| Recipes | plum | Recipes, Parameters, Change sets | everybody |
| Engineering | blue | Objects and displays, I/O list, Calculated values, Packages, Screen layout, Live tags | engineers; Packages also with a right on packages |
| Administration | black | Dashboard, System, Logs, Diagnostics, PLCs per server pair, Environments, Simulation load, Users, Rights, Windows accounts, Workstations, E-mail | engineers; Dashboard, System and Environments open for everybody with a link |

- **Always in view:** the bar and the alarm line below it stay in place while a screen scrolls.
- **Switching:** the button at the top left. Ctrl+click opens a workspace in its own tab.
- **Start:** `/` opens the workspace where you were last in this browser, the first time
  Operation.
- **Rights** do not change. The menu leaves out what you may not open; the server still checks
  every screen and every command.
- **Engineering on its own server:** with an [engineering server](ontwikkelserver.md) (Dutch) the
  screen servers have no workspace Engineering, and no *PLCs per server pair*.
- **Workstations** (`/station`) have no workspace bar: the monitor shows what was set up for it,
  with your own menu ([screen-layout.md](screen-layout.md), [workstations.md](workstations.md)).

A workspace is not an [environment](omgevingen.md) (production, test, simulation). The name of
the environment stays in the header, on the right. The colours of the workspaces keep clear of
those of alarms and of environments.

## Adding a screen

1. Add a line to `WORKSPACES` in `apps/skipper-runtime/web/workspaces.js`: address and text key.
2. Put `<script src="/workspaces.js"></script>` right after the `</header>` of the page. The
   header itself has no links to other screens.
3. Load `/style.css` before the `<style>` of the page and follow the [style rules](ui-style.md).
4. Name the address in a page of the [help](help/README.md), in every language, so that the
   button **?** has something to open.
5. A page or API for engineering also goes in the lists of `apps/skipper-runtime/src/engineering.rs`,
   which closes it on a screen server when there is an engineering server.
6. Add its steps to the [tour](tour.md), so that the button *Tour* explains it.

`scripts/tests/workspaces.test.cjs` checks that every page has a place and every name a text.
