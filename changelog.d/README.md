# Changelog entries

Every pull request adds its own file here instead of editing `CHANGELOG.md`. Two pull
requests then never write in the same place, so merging one does not break the other.

Name the file after the subject, e.g. `https-runtime.md`. Entries are in Dutch, like
`CHANGELOG.md`:

```markdown
### Toegevoegd
- HTTPS in de runtime (`[api] tls = true`).
```

Headings: `Gewijzigd`, `Toegevoegd`, `Verouderd`, `Verwijderd`, `Opgelost`, `Beveiliging`.

`scripts/changelog.py show` prints everything that is waiting for the next release;
`scripts/changelog.py release X.Y.Z` moves it into `CHANGELOG.md` and removes the files.
