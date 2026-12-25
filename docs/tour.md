# Tour

The button **Tour** in the footer of every screen explains what is on it, one part at a time. The
screen turns grey except for that part, with one or two sentences beside it.

![The tour points at the menu of the demo plant](images/tour.png)

- **Two tours:** *This screen*, and *Skipper in general* about the bars that every screen has. On
  a workstation, in *Objects and displays* and in a screen layout there is also one for every
  screen that is open inside it.
- **Per user:** a step about something that is not on the screen is left out. An operator gets no
  step about a button that only an engineer has.
- **Never by itself:** operators may share an account, so Skipper cannot tell who is new.
- **Safe:** under the grey nothing can be clicked and the keys of the screen do not work. The alarm
  line keeps its colours and does work. Using it ends the tour, and so does a new alarm.

## Adding steps

The steps are in `apps/skipper-runtime/web/tour-steps.js`:

```js
{ id: 'batches', screen: '/batches', name: 'nav.batches', steps: [
  ['search', ['.top:has(> #q)']],
  ['list', ['#list']],
] },
```

1. A step has a name and CSS selectors. The first one that is in view counts.
2. Its texts are `tour.on.batches.search.title` and `.text` in `web/locales/en.json` and `nl.json`.
   Say in one or two sentences what somebody can do with it, with the names on the screen.
3. Two to six steps per screen are enough. The rest belongs in the [help](help/README.md), and
   the last step has a link to it.

`scripts/tests/tour.test.cjs` checks that every screen has steps, that every step has its texts in
both languages, and that what it points at still exists. The tour itself is `web/tour.js`.
