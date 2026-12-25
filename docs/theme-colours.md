# Theme colours

In a process display a colour has a meaning. The theme fixes one colour for each meaning, for the
whole plant. Whoever draws a display, symbol or faceplate chooses the meaning, not the colour, so
"running" is the same green everywhere.

The look is calm and light grey, as in ISA-101. Only an active device is green, in a soft tint, so
that a fault or an alarm stands out.

## The colours

| Name | Meaning | Standard |
|---|---|---|
| `active` | Active / running / open | `#52a56d` |
| `requested` | Requested | `#c2dfca` |
| `inactive` | At rest / closed | `#f7f8f9` |
| `paused` | Paused / held | `#6b86b0` |
| `fault` | Fault | `#d4202a` |
| `manual` | Manual | `#2f6fb5` |
| `bad` | Value not reliable | `#c040c0` |
| `background` | Background | `#d9dde0` |
| `sheet` | Drawing sheet | `#e8eaec` |
| `field` | Value field | `#f5f6f7` |
| `border` | Border | `#aab1b7` |
| `equipment` | Equipment | `#dfe2e5` |
| `shade` | Equipment, darker | `#b3bac0` |
| `level` | Level | `#8f99a3` |
| `line` | Outline | `#444b53` |
| `text` | Text | `#1d2329` |
| `muted` | Text, less important | `#4d5761` |
| `product` | Product | `#357884` |
| `product_done` | Product, treated | `#3f649c` |
| `cip` | Cleaning (CIP) | `#8f5f93` |
| `water` | Water | `#5b84bd` |
| `hot_water` | Hot water | `#a86a35` |
| `steam` | Steam | `#7f8890` |
| `signal` | Signal | `#5c6670` |

In a document a theme colour is its name with `@`: `"fill": "@active"`. A fixed colour
(`#123456`) stays possible.

The colours of alarm priorities are not in the theme. You set them on the
[alarm page](alarms.md), and they are the same on every screen.

## In the editor

- **Choosing.** The colour fields and the toolbar show the colours by meaning. *Other colour* gives a
  fixed colour.
- **Changing the theme.** *Format › Theme colours…*, for engineers. The change is written to the audit
  trail. Open displays change at once, other nodes within about ten seconds. There is no release step.
- **Own colours.** Add a name in the same window, for example `volle_melk`, and use it as
  `@volle_melk`. A display that uses a deleted colour shows the colour of an unreliable value, so
  that you notice.
- **Older displays.** *Format › Replace fixed colours…* lists the fixed colours in the open document
  with a suggestion for each one. Nothing changes for operators until you save and release it.
  Standard symbols and faceplates follow the theme without this.

![Theme colours in the editor](images/theme-colours.png)

## For developers

| File | What |
|---|---|
| `web/hmi-theme.js` | Names, standard colours, `css()`, `hex()`, `suggest()` |
| `web/hmi-edit-theme.js` | Colour field, theme window and replacing in the editor |
| `src/theme.rs` | `GET /hmi/theme.js`, `GET` and `PUT /api/theme`, table `theme` in the configuration database |

The table holds only the colours that differ from the standard. In the browser each colour is a CSS
variable (`--hmi-active`), which is why a change needs no redraw. In drawing code use
`SkipperTheme.css('@active')`, never a hex value; `scripts/tests/theme.test.cjs` checks this.
