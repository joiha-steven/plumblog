# AGENTS.md

How to work on plumblog. Where files live: `MAP.md`. What to build, and why, is in `docs/architecture/` (the index `docs/ARCHITECTURE.md` says which file covers what); UI and design rules in `docs/design.md`; read the file you are touching. The owner does not read code: report with evidence (output, screenshots, scores).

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

## Rules

- English everywhere except `locales/`. Comments say why, not what. No user-facing string in code or templates, English included (use locale keys); no reader layout in code (page structure belongs to theme templates).
- Core stays minimal. A feature that is not essential to a working blog belongs in a theme or plugin.
- New dependency: only in the workspace `Cargo.toml`, with a `# why` comment that beats writing the code.
- Decisions go in the `docs/architecture/` file they affect plus one new file `docs/decisions/YYYY-MM-DD-<slug>.md` with a `Status: Accepted` (or `Superseded by <file>.md`) line (one file per decision, so parallel PRs never conflict on a shared log); progress in `docs/worklog.md`, written once a day by the PM, never in a feature PR (every PR appending to it caused merge conflicts and re-runs of the full check); no other notes, plans or reports as files.
- Parallel sessions share this machine: kill only processes you started (never `pkill workerd`/`wrangler`), never `git stash`, run one heavy build or test at a time, worktrees share the main checkout's Cargo target dir (`.claude/worktrees/.cargo/config.toml`; resolve it with `scripts/target-dir`, never hard-code `./target` for Cargo output), so parallel builds queue on Cargo's lock; delete your worktree's own `target/` scratch when idle.
- Files <= 800 lines, TS/JS functions <= 150 (`scripts/check-code-length`; old offenders in `tools/code-length.txt` may only shrink; never edit the list to lower it, the PM batches that).
- Small, scoped changes: no renames or refactors outside the task. Generate references from code; never hand-write them. Errors are never silent: a plain message for the user, enough in the log for the next agent.
- A workflow done 3+ times becomes a skill: `.claude/skills/<name>/SKILL.md`, English, <= 120 lines. Update an existing skill instead of adding a near-duplicate. Guides, skills and this file: short, precise, each thing said once, in one place.
- `README.md`: written for people. Plain words, honest about what works and what doesn't.
- This repo is public: never write where a secret is kept (or any personal path) into the repo, a PR or an issue.
- The demo (https://demo-plumblog.stevensdesk.com) is production: deploy with `deploy-demo`, never restore over it; drills use `throwaway-site`.

## Where things go (core, theme or plugin: decide by the table in `docs/decisions/2026-12-13-plugin-worker.md`)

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

## Done means

- The PR's required statuses `check` and `fresh` green; merge main in only on a conflict or a red `fresh` (`main` is protected: every change lands as a PR, skill `land-pr`). Push and read CI; never the full check locally. Never bypass or weaken `scripts/check`; if a rule is wrong, change it in the same commit and say why.
- Bug fix: a test that failed before and passes after. Feature: "do this, see that" steps, including empty, offline and no-permission cases. UI change: skill `ui-review` (shots at its widths, light and dark, en and vi; zoom; Lighthouse 100). Screenshots are for layout: `scale: 0.5` unless a detail needs full size; read text with `get_page_text`/`read_page`, never shoot a page to read it.
- Docs in the same PR: the `docs/architecture/` file, the guide, the README line and a `changes/` file for what an owner would notice.

## Repeat mistakes (each came back in recent PRs; the fix is the check or skill named)

- A size cap guessed: copy the line the failing check prints (`scripts/budget --over`), from CI's run on a merge with current main (skill `land-pr`, size caps).
- Two PRs green alone, red together: merge main and push; a rerun re-tests the old merge (skill `land-pr`, CI; the required `fresh` status).
- English text in code: a locale key in every language (`scripts/check`: "no English literals", "locale keys").
- A guide with no real `blog ...` line in a fence, or over 60 lines: `guide_commands_are_real` (runs on commit) and "doc length limits".
- A markup or class change breaking pinned tests: grep for the old markup first (skill `ui-review`, before the full check).
