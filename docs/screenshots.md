# Screenshots

Every user can make a screenshot of what is on the screen, and send it on.

![All screenshots](images/screenshots.png)

## Making one

Use the camera button at the top right of any screen, or the key **F8**. **Print Screen** works
too, unless Windows keeps that key for its own snipping tool. With an open dialog the button
cannot be clicked; use F8.

- The picture shows the whole page as you see it, with open faceplates. On a
  [workstation](workstations.md) it is the whole monitor with all its panes.
- A strip below the picture tells the environment, the display, the user and the time, so the
  receiver knows what it is about.
- A panel in the corner offers *E-mail*, *Copy* (paste it in a mail or chat), *Download* (PNG), a note,
  and *Delete*. It disappears by itself; the screenshot is saved already.

*Copy* needs HTTPS (or `localhost`); browsers do not allow it otherwise.

## Looking back

*Screenshots* (`/screenshots`) in the menu shows them all, newest first, on every workstation.
Search in title, note and user, or show only your own. In a screenshot you can also copy a link
for a colleague who has access to Skipper, and open the screen it was made of.

Everybody who can log in sees all screenshots. Only the maker or an engineer changes the note
or deletes one; deleting is in the audit trail.

## Mailing

*E-mail* in the panel, or in an opened screenshot, sends it from Skipper with your message, the
picture as an attachment, and a link when the address of the screens is filled in. This is for
operators and engineers; viewers do not see the button.

An engineer sets up the mail server once, on the page [*E-mail*](mail.md). Without it the window
says so. You may mail to the domain of the sender address (`example.com` in `scada@example.com`)
and what is below it. An engineer allows more domains on the same page, at *Screenshots may also
go to these domains*; `*` allows every address.

- The answer of the mail server comes at once. Wrong addresses stay in the window to correct.
  Skipper does not try again by itself.
- Addresses used in the last 90 days are offered while typing.
- At most 10 addresses at a time, and 60 per user per hour.
- Every mail is in the audit trail and in the list of sent mails (without the picture).
- The receiver cannot answer the user: the sender is the address of Skipper.

## Storage

Screenshots are in the history database (table `screenshot`), about 0.2 to 1 MB each. Nothing is
deleted automatically. At 4 GB in total Skipper refuses new ones until old ones are deleted.
When the history database is away, the panel says so; *Copy* and *Download* still work.

The browser draws the page again to make the picture, because a web page may not photograph the
screen without asking each time. Other windows on the PC are therefore never in it.
