# Drawing displays
<!-- screens: /hmi/edit /hmi/layout /packages -->

You draw displays, symbols and faceplates in the editor. Open a display from *Objects and displays*
(`/ide`), or go to `/hmi/edit`.

## A display in five steps

1. Click **New…** and give the display a name.
2. Drag an object onto it. It gets the symbol and the faceplate of its template. Drag an attribute for
   a value.
3. Draw pipes, texts and buttons with the tools on the left. The properties of what you select are on
   the right.
4. Click **Test**. You see the display with live values, or with values that you choose, such as a
   valve with a fault. Nothing is written to the PLC.
5. **Save…** keeps a version. **Release…** gives it to the operators.

Operators only see released displays. You can go on working on a next version without them noticing.
An older version is under **Versions**.

In the editor, F1 shows the keyboard shortcuts. This help is under the button **?** and in the menu
*Help*.

![Symbol library](../../images/symbol-library.png)

## One colour for each situation

Click a colour in the properties or in the toolbar. You choose a *meaning*, such as *Active / running /
open*, *Fault* or *Product*. The same situation then has the same colour everywhere.

- **Format › Theme colours…** changes the colours for the whole plant. Every open display changes at once.
  You can also add colours of your own, for example for a product.
- **Format › Replace fixed colours…** helps with an older display. It lists the fixed colours in it and
  suggests a theme colour for each one. Check the list, replace, save and release.

More: [Theme colours](../../theme-colours.md).

## A fixed menu

*Screen layout* (`/hmi/layout`) keeps a header and footer in place while the operator goes to other
displays.

1. Add a layout and choose **New…** at the header.
2. Draw the element *Menu* in it and add the buttons.
3. Release the menu, and then **Save and release** the layout.

![A menu with three levels](../../images/menu.png)

## Several changes at once: packages

With a *package* (`/packages`) you collect changes to several displays, and give them to the operators
at the same moment.

1. Save a display with **Put in package**.
2. **Test** it. Operators keep the old version.
3. **Submit for approval**. A colleague approves it.
4. **Publish to operators**. They get a message about what changed.

**Roll back** gives the operators the previous versions again.

> When testing a package outside a simulation you look at the real plant. Commands are blocked until
> you allow them yourself.

More: [Screen layout](../../screen-layout.md) · [Menu](../../menu.md) ·
[Packages](../../packages.md) · [Symbols](../../symbolen.md) (Dutch) ·
[Format of displays](../../procesbeelden.md) (Dutch).
