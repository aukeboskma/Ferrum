# Working in this repository

Several pull requests are usually open at once. Keep them mergeable in any order:

- **Base every pull request on `main`**, never on another pull request's branch.
- **Never edit `CHANGELOG.md`.** Add one file per pull request in `changelog.d/`
  (see `changelog.d/README.md`). CI rejects a new entry in `CHANGELOG.md` unless the version
  in `Cargo.toml` changes too (a release); correcting existing lines is possible.
- **Do not append to the end of a shared list.** In `README.md`, `docs/handleiding.md`,
  `web/locales/*.json`, `Cargo.toml` and lists of modules or routes, put the new line next
  to the related or alphabetically neighbouring one.
- **Put new functionality in its own file** (module, docs page) and keep the hook in shared
  files such as `main.rs`, `api.rs` and `config.rs` to a few lines. Do not reformat or
  reorder code you are not changing.
- **Conflict in `Cargo.lock`:** take the version from `main` and run `cargo check`; do not
  merge it by hand.
- Before asking for a merge, merge the latest `origin/main` into the branch and check
  against the other open pull requests:
  `git merge-tree --write-tree origin/<other-branch> HEAD`.

## No company names

This repository is public. Do not write names of suppliers, customers, plants or their
products (other than Siemens, AVEVA and open standards) in code, docs, screenshots, branch
names, commit messages or pull requests. Use made-up tags in examples and tests (`PLC1`,
`TA100100`), not tags from a real plant. CI runs `scripts/names.py`; it cannot read images,
so check screenshots yourself.
