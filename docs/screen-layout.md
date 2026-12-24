# Screen layout: a fixed menu around the process displays

A screen layout reserves fixed areas on the operator screen: a header, a footer, and a strip on
the left or right. You draw what is in them, usually a menu and a submenu. They stay where they
are while the operator navigates; only the middle changes.

![A header with the menu, a footer with the submenu](images/screen-layout.png)

Without a layout the operator screen keeps the tabs of Skipper.

## Setting it up

Open *Screen layout* (`/hmi/layout`, engineers) in the workspace *Engineering*, or from the menu
*Special* of the display editor.

1. Add a layout. It starts with a header of 80 and a footer of 60 pixels high; change the sizes
   or switch areas on and off.
2. Choose *New* at an area. This makes an empty display with exactly the size of the area.
   *Draw* opens it in the display editor.
3. Draw the buttons and give each a click action (see below). Save and release the menu.
4. Choose *Save and release*. An operator screen shows the layout after it is reloaded.

*Preview* shows the last saved version, with menus that are not released yet.

| Setting | Meaning |
|---|---|
| Screen width and height | room below the bars of Skipper; about 1920 × 1000 on a 1920 × 1080 monitor |
| Standard for all operator screens | the layout that operators get; only one layout has this mark |
| Show the list of displays and layers | the list on the left, off by default |
| Fixed alarm line at the top | the alarm line of Skipper above the layout, on by default; see below |
| Shows | the display in the area |
| Process area | another display in the area while a display of that process area is open |

On a workstation every pane can have another layout, or none: *Workstations*, field *Header and
footer* (only released layouts are listed). If that layout is removed later, the pane shows the
standard one.

The areas keep their share of the screen at every resolution. The page shows the size left for
the process displays, and a new display in the editor gets that size. An existing display of
1920 × 1080 still fits, but smaller and with empty strips beside it.

## Menu and submenu

The quickest way to a menu is the element *Menu*: one element with buttons in up to three levels,
alarm marks and a search box, see [menu.md](menu.md). You can also draw the buttons yourself, as
below.

Click actions for the buttons of a menu:

| Action | Effect |
|---|---|
| Open another process display | in the middle |
| Open alarms, trend or live values | in the middle, the menu stays |
| Show a menu in a fixed area | only the submenu changes, the process display stays |
| Back, forward, home | as on any display |

There are two ways to change the submenu, and they work together:

- **By process area.** Fill in *Area* at the properties of your displays (such as `Tanks`), and
  choose at the footer which submenu belongs to `Tanks`. The footer is then always right, also
  after *Back* or a jump from another display. A display without an area leaves the submenu as
  it is.
- **By a button** with *Show a menu in a fixed area*.

Skipper marks the button of what is open, and puts a dot on a button when there is an alarm on
its display. A button that is the only one of its menu for a process area counts for all
displays of that area.

Texts in a fixed area may contain `{time}`, `{date}` and `{display}` (title of the open display).

Faceplates and popups open in the middle, so the menu stays within reach. If the display of an
area is missing or not released, the tabs of Skipper come back.

## The alarm line in the header

To have the alarm line in your own header instead of in the bar at the top:

1. Open the display of the header with *Draw* and place the element *Alarm line* on it. A width
   of about 1000 and a height of 40 pixels suits all its parts. Save and release.
2. That is enough: the bar at the top makes room for an alarm line of the whole plant.

Switch *Fixed alarm line at the top* off when the bar must never be there, for example when the
line shows one area only or stands on some of the displays. Without the element, operators then see
no alarm line on this screen. Screens without the layout, such as *Batches*, keep the bar. When the
display of an area is missing or not released, the bar comes back.

On a workstation the bar belongs to the monitor: switch *Alarm line* off for that monitor on
`/stations`.

## Format

A layout is a document of kind `layout` in `hmi_doc`, with versions and a release like a display.

```json
{ "title": "Control room", "default": true, "sidebar": false, "width": 1920, "height": 1000,
  "areas": [
    { "id": "top", "size": 80, "display": "Menu" },
    { "id": "bottom", "size": 60, "by_area": [{ "area": "Tanks", "display": "Menu Tanks" }] } ] }
```

`"alarm_line": false` leaves out the fixed alarm line. `id` is `top`, `bottom`, `left` or `right`. The header and footer take the full width.
