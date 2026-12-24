# Menu for the operator screens

The element *Menu* shows the menu of the operator screens in up to three levels, all visible at
once. Put it in the header of a [screen layout](screen-layout.md): it then stays in place while
the operator navigates.

![Menu with three levels, alarm marks and a unit in held](images/menu.png)

## Setting it up

1. Open *Screen layout*, set the header to 144 pixels and choose *New* at the header.
2. In the display editor choose the tool *Menu* and click on the display. The menu gets the full
   width and a height of 144.
3. Add the buttons in the properties on the right. *Add* puts a button after the chosen one,
   *Add below* one level lower, the arrows change the order.
4. Give each button a text and choose what it opens. Save and release.

Skipper adds no buttons by itself; the menu shows what you put in it. With two levels the menu
needs 98 pixels, with one level 52. It scales to the height you give it.

| Field of a button | Meaning |
|---|---|
| Opens | a process display, or a screen of Skipper such as `/alarms`, `/trend` or `/recipes` |
| Icon | picture before the text |
| Available to | others see the button with a lock and cannot click it |
| Line before it | separates groups on the first level, such as areas and tools |
| Extra objects | objects that count for the marks without being on the display |

A button that opens nothing is a group: it opens the display where the operator was last in that
group, or else the first button below it. Clicking a group that is already open goes to its own
display or its first button.

*Available to* only blocks the button. What someone may do on a screen depends on their role
([operating.md](operating.md)). To open another website, make a display with the element
*Web page* and let the button open that display.

Texts are translated like other texts in the editor: choose the language at the top right and
fill in the translation.

## Marks on the buttons

- **Alarm.** The number and colour are the priority class of the most urgent alarm on the
  displays below the button. It blinks until all alarms there are acknowledged.
- **Held.** The button gets a yellow frame while a unit on those displays is held. Hovering shows
  which. Skipper reads the attribute `AnyPhaseHeld`; fill in another name at *Held attribute* if
  your units use one.

Both count for all levels, so a mark is also visible while another area is open. A display that
has no button of its own counts for the button that all displays of its process area share.

## Search

The search box finds buttons, released displays and the objects on them. Enter opens the first
result, the arrow keys choose another one.

## Format

```json
{ "id": "e1", "type": "menu", "x": 0, "y": 0, "w": 1920, "h": 144, "title": "Plant 1",
  "items": [
    { "id": "m1", "text": "Intake", "icon": "process", "items": [
      { "id": "m2", "text": "Tanks", "target": "Tanks", "objects": ["T101"] } ] },
    { "id": "m3", "text": "Alarms", "icon": "alarm", "sep": true, "target": "/alarms" },
    { "id": "m4", "text": "Engineering", "target": "/eng", "for": "engineer" } ] }
```

`search: false` and `clock: false` hide the search box and the clock, `held` is the attribute for
the yellow frame. The server refuses a menu with more than three levels, a double `id`, or an
address of another server.
