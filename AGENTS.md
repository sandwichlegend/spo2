## Two versions

This is the `blood` branch, where the server and commands are written in Blood. `main` has the same in Rust. A change to the socket protocol, the saved files or what a command prints goes to both. Never merge this branch into `main`; bring changes to `app/`, `site/` and `docs/` over from there.

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on `sandwichlegend/spo2`, via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
