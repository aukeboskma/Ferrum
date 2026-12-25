# Style of the screens

How the screens of Skipper look, for whoever adds or changes one. The shared part is
`apps/skipper-runtime/web/style.css`; every page loads it before its own `<style>`.
`scripts/tests/style.test.cjs` checks the rules marked with ✔.

[Process displays](procesbeelden.md) follow ISA-101: calm, grey, and colour only where it means
something. Nothing here adds decoration to them. Their colours come from the
[theme](theme-colours.md): one colour per meaning. The colours of alarms, of
[environments](omgevingen.md) and of [workspaces](workspaces.md) are fixed as well.

## Rules

| Rule | How |
|---|---|
| Use the shared colours ✔ | `var(--text)`, `--muted`, `--line`, `--panel`, `--bg`, `--accent`, `--good`, `--warn`, `--bad`. All greys have the same blue tint. A page defines only a colour that no other page has. |
| Light and dark ✔ | A new colour gets both. Filled with white text: `--accent-fill`, never `--accent`. |
| On a process display | HTML inside a display gets the class `on-display`. A display is light, also when the browser is dark. |
| Buttons on one line | `.btn`, with `.sec`, `.danger` or `.small`. They are equally high and their text does not wrap. |
| Few alignment lines | The heading, the text and the first column of a table in a panel start at the same place, 12px from the edge. |
| No small thin text ✔ | 12px or more, in normal weight or heavier. |
| Keep the focus ring ✔ | No `outline:none`. Whoever works with the keyboard has to see where they are. |
| Nothing scrolls sideways | A page fits from 390px wide. A wide table scrolls inside its own box (`overflow-x:auto`). The editors in *Engineering* need a real screen. |
| Full height in `svh` ✔ | `100svh`, not `100vh`: on a tablet the bar of the browser covers the rest. |
| Tinted shadows ✔ | `rgb(var(--shade) / .2)`, not black. |
| Code and digits ✔ | `var(--mono)` for addresses, formulas and logs. Digits in tables are equally wide and a zero has a slash, so that it differs from the letter O. |
| Say it in words | A state is never only a colour: there is a word or a symbol with it. |

## Checking a screen

Look at it in light and dark, at 1440, 800 and 390 pixels wide, and go through it with the Tab key.
