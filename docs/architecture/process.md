# Documentation, roadmap, decision log

## Documentation

Which Markdown files may exist, and how long each may be, is enforced by `scripts/check` (the list lives there, not here). `README.md` is for people; `AGENTS.md` and `guides/` are for AI agents. `docs/threat-model.md` lists what plumblog protects, from whom, each entry point's control and the test that proves it, and the open gaps as issues; a PR that adds an entry point or changes a control
updates it. Generated references (CLI, API, theme variables, settings) come from code.

## Roadmap

Work is tracked as GitHub Issues grouped in one milestone per phase; this list only names the phases. One issue = one session = one PR; `scripts/check` and CI green, reviewed, then merged. Each phase ends with a demo Hung can click through.

0. Design prototypes merged (spring theme, admin prototype).
1. Foundations: module crates, shared types, error and log conventions, dependency-graph check, local Worker test harness.
2. In parallel: markdown + i18n; storage + migrations + `blog setup`/`blog deploy`; reader rendering (theme runtime, cache, spring templates).
3. Auth, API, system log; real admin and editor; media upload (AVIF).
4. MCP, theme options and plugins, search, comments, webhooks, feeds and SEO.
5. Release pipeline, guides, first real deploy on a custom domain, production measurements.

## Decision log

One file per decision in `docs/decisions/`, named `YYYY-MM-DD-<slug>.md`; newest last when sorted.

Every decision file dated 2026-12-11 or later has a line `Status: Accepted` or `Status: Superseded by <file>.md` in its first 8 lines (`scripts/check`, step "decision files"). When a decision reverses an earlier one, mark the earlier file `Superseded by` in the same PR.
