## Two versions

`main` is Rust and the one people run. The `blood` branch holds the same server and commands in Blood. A change to the socket protocol, the saved files or what a command prints goes to both, and `engine/tests/parity.rs` compares them. Never merge `blood` into `main`.

## Public repository

Everything pushed or posted to GitHub is public. Before you push, open a pull request, take a picture or cut a release, read "Keep private details out" in `docs/releasing.md`. Its push hook must be on: `git config core.hooksPath .githooks`. Never skip the hook. Take out what it finds.

## Builds

Every worktree makes its own build, which takes 1.5 GB or more. When your work in a worktree is finished, run `cargo clean` in `app`, `engine` and `bundle` there. When you build outside the checkout's own `target`, such as in a scratchpad or `/tmp`, delete that build folder before you finish. Keep the logs, screenshots and measurements you took from it.

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on `sandwichlegend/spo2`, via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
