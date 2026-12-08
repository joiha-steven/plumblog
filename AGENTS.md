# AGENTS.md

How to work on plumblog. What to build, and why, is in `docs/ARCHITECTURE.md`; read the section
you are touching. The owner does not read code: report with evidence (output, screenshots, scores).

## Commands

```sh
scripts/check                      # the full check: CI runs it, not you; the commit hook runs `scripts/check --fast` (quick rules, fmt, clippy + tests of the touched crates)
cargo test -p plumblog-<crate>     # fast loop
scripts/worker-test --only=a.test.mjs  # one Worker test file (names in tools/worker-test/); never the whole suite locally: CI runs it. Real Worker over HTTP (wrangler dev, local D1/R2; tests read state via node:sqlite, wrangler only for migrations); tests in tools/worker-test/
scripts/admin-test X.test.mjs        # one admin test, with the DOM-assert preload; never run `node --test` on them bare (a failed DOM assert ate 12 GB); never the whole dir locally
scripts/webkit-smoke               # the admin in WebKit (Safari's engine): its own CI job, part of the required `check`; WebKit installed once with `npx playwright-core install webkit` in tools/
scripts/perf                       # real CPU budgets as a table; never gates (--strict does, on a quiet machine)
cargo run -p plumblog-cli -- guide # the `blog` CLI
```
Never bypass or weaken `scripts/check`. If a rule is wrong, change it in the same commit and say why.

## Rules

- English everywhere except `locales/`. Comments say why, not what.
- No user-facing string in code or templates, English included (use locale keys); no reader layout in code (page structure belongs to theme templates).
- Core stays minimal. A feature that is not essential to a working blog belongs in a theme or plugin.
- New dependency: only in the workspace `Cargo.toml`, with a `# why` comment that beats writing the code.
- Decisions go in `docs/ARCHITECTURE.md` (the section) plus one new file `docs/decisions/YYYY-MM-DD-<slug>.md` (one file per decision, so parallel PRs never conflict on a shared log); progress in `docs/worklog.md`, written once a day by the PM, never in a feature PR (every PR appending to it caused merge conflicts and re-runs of the full check); no other notes, plans or reports as files.
- Parallel sessions share this machine: kill only processes you started (never `pkill workerd`/`wrangler`), never `git stash`, run one full check at a time, delete your `target/` when idle.
- Files <= 800 lines, TS/JS functions <= 150 (`scripts/check-code-length`; old offenders in `tools/code-length.txt` may only shrink; never edit the list to lower it, the PM batches that).
- Small, scoped changes: no renames or refactors outside the task. Generate references from code; never hand-write them. Errors are never silent: a plain message for the user, enough in the log for the next agent.
- A workflow done 3+ times becomes a skill: `.claude/skills/<name>/SKILL.md`, English, <= 120 lines. Update an existing skill instead of adding a near-duplicate.
- Guides and this file: short, precise, no repetition; say each thing once, in one place.
- `README.md`: written for people. Plain words, honest about what works and what doesn't.

## Where things go

| Adding | Goes in |
|---|---|
| Types, ids, error codes, permissions | `crates/model` |
| Markdown, i18n, auth, system log, outgoing webhooks, theme runtime, cache rules (page keys, `Cache-Control`/`ETag`, 304; no I/O) | `crates/{markdown,i18n,auth,syslog,webhook,render,cache}` |
| The admin's browser copy of the location scrub | `crates/strip-wasm` |
| Storage trait or in-memory impl | `crates/store` |
| Routes, D1/R2/fetch, MCP (the only server crate with I/O) | `crates/worker` |
| A `blog` command | `crates/cli` |
| Instructions for an AI running a blog | `guides/<topic>.md` |
| UI text | `locales/<lang>.toml` |
| Schema change | new numbered file in `migrations/` |
| A default plugin | `plugins/<name>/` |
| A release-note bullet | one new file `changes/<group>/YYYY-MM-DD-<slug>.md` (never edit `CHANGELOG.md`) |
| A size-cap increase | new file in `budgets/` (never edit the base number) |

## Sites, secrets, landing

- This repo is public: never write where a secret is kept (or any personal path) into the repo, a PR or an issue.
- The demo (https://demo-plumblog.stevensdesk.com) is production: deploy with `deploy-demo`, never restore over it; drills use `throwaway-site`.

## Done means

- The PR's CI `check` green (`main` is protected: every change lands as a PR, skill `land-pr`). Do not run the full `scripts/check` or the whole `scripts/worker-test` locally: push and read CI.
- Bug fix: a test that failed before and passes after.
- UI change: screenshots at 375, 768, 1440 px in light and dark; Lighthouse 100.
- Feature: "do this, see that" steps, including empty, offline and no-permission cases.
