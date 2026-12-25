# Process displays and operating
<!-- screens: /hmi /#objects /#live /station -->

*Process displays* (`/hmi`) shows the plant as a drawing with live values.

![Process display with a faceplate](../../images/process-display.png)

## Looking around

- Choose a display in the list on the left or in the menu of your plant.
- A display normally shows the whole picture and stays in place. On some displays the engineer
  has switched on scrolling and zooming. There you zoom with the scroll wheel or the buttons
  **−**, **Fit** and **+**, and you drag the background to move the picture.
- Under **Layers** you switch parts of the drawing on and off, such as the tag names.
- **Tags** (Alt+T) shows the name of every object and tag. Click a name to copy it.

## Operating a valve, motor or unit

1. Click the symbol. Its *faceplate* opens: a window with values, buttons, alarms and a trend.
2. Click the command you need, such as open or close.
3. Confirm when Skipper asks for it.

![Control tab of a valve](../../images/operate-valve.png)

Clicking with the right mouse button on a symbol shows a menu with its commands.

Some commands ask for more than a click:

| Skipper asks for | When |
|---|---|
| nothing | ordinary commands |
| a confirmation | commands you should not give by accident |
| your own password | critical commands |
| your password and a second person | very critical commands. The second person needs the same right |

Every command is recorded with your name, the old and the new value. Refused commands too.

## A button is grey or refuses

| What it says | What it means |
|---|---|
| Operating works in a simulation environment only | The command is not released for the real PLC. Ask an engineer |
| You do not have the right for this | Ask an engineer for the right |
| Conditions not met | An interlock in the PLC blocks the start. The faceplate shows which condition |
| The state has changed in the meantime | Somebody else or the PLC was faster. Look again and repeat if needed |

Interlocks are in the PLC. Skipper shows them and cannot pass them by.

## When a value cannot be trusted

A value that is not good is marked. Most often the connection with the PLC is gone. The last known
value stays on the screen, but it is old. See [When something is wrong](troubleshooting.md).

## Objects and live tags

- *Objects* (`/#objects`) shows the plant as a tree. On the right are the values, alarms and parts of
  the object you choose. Handy when it is not on a display.
- *Live tags* (`/#live`), in the workspace *Engineering*, is the list of all tags with their value and
  quality.

## An operator PC with several monitors

There the button ☰ at the top right has the help, the screenshots and **Reload this monitor**. An
engineer sets what each monitor shows, see [Workstations and e-mail](workstations-and-mail.md).
