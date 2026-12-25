# Working in this repository

The rules for this repository are in [CLAUDE.md](CLAUDE.md). They hold for every coding
agent and every person; read them first. They are kept in one place so they cannot differ.

## Verification and handover

- Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace` and `node --test scripts/tests/*.test.cjs`. Set `SKIPPER_TEST_PG`,
  otherwise the database tests are skipped.
- Every way to write to the PLC passes the same checks as `POST /api/write`
  ([docs/operating.md](docs/operating.md)): simulation-only, rights and confirmation.
- Screen texts go in `web/locales/en.json` and `nl.json` ([docs/i18n.md](docs/i18n.md)).
- How a screen looks: use the shared colours and buttons ([docs/ui-style.md](docs/ui-style.md)).
- Never run write tests against a production PLC. Use the simulator or a dedicated test PLC.
- Changes made without access to the remote repository: state the commit they are based on,
  and say that later commits and open branches were not checked.
