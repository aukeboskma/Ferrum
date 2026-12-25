# Help

The help of Skipper, for operators and engineers: [English](en/README.md) · [Nederlands](nl/README.md)

These files are also the help inside Skipper (`/help`, the button **?** and the key F1 on every
screen). There is one source, so a change here is in Skipper with the next version. It works
without internet: `apps/skipper-runtime/build.rs` puts the files in the program, with the technical
documentation in [`docs/`](..) and its pictures.

## Writing a page

- Every page exists in every language under the same name: `en/alarms.md` and `nl/alarms.md`.
- Put a link to it in `en/README.md` and `nl/README.md`, under one of the headings. That list is
  also the menu in Skipper.
- Name the screens the page is about in a comment below the title: `<!-- screens: /alarms -->`.
  The button **?** on those screens then opens it. Every screen has exactly one page.
- Link to other files as usual on GitHub: `trends.md`, `../../mail.md#rules`,
  `../../images/mail.png`. Skipper turns them into its own addresses.
- The address of a screen between backticks, such as `/alarms`, becomes a link in Skipper.
- Write for somebody at the screen: what you want to do, and which button that is, by the name on
  that button. How it is built belongs in `docs/`.

The tests check the languages, the contents, the screens and every link
(`cargo test -p skipper-runtime help::` and `node --test scripts/tests/workspaces.test.cjs`).
