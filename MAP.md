# MAP

Where things live. What to build and why: `docs/ARCHITECTURE.md` (index of `docs/architecture/`).
Rules for working here: `AGENTS.md`.

| Path | What |
|---|---|
| `crates/model` | Types, ids, error codes, permissions |
| `crates/{markdown,i18n,auth,syslog,webhook,render,cache,mail,typography}` | Pure logic, no I/O |
| `crates/store` | Storage trait + in-memory impl |
| `crates/worker` | The Worker: `src/` routes, D1/R2/fetch, MCP; `js/` lazy modules (update, backup, packages, stats, jobs: `jobs-api.mjs` + `update-jobs*.mjs`, the plugin Worker's deploy); `entry.mjs` is the isolate entry |
| `crates/cli` | The `blog` command |
| `plugin-worker/` | The second Worker `<name>-jobs`: runtime for plugins' server parts (contract: `docs/architecture/plugin-server.md`) |
| `crates/worker/src/plugin_events/` | The blog Worker's side of it: events out, the permissioned API, plugin results |
| `crates/comments`, `crates/release` | Comments engine; release helpers |
| `crates/strip-wasm` | Browser copy of the location scrub |
| `web/admin`, `web/icons` | Admin UI source (build: `scripts/admin-build`; dev: `scripts/admin-dev`) |
| `themes/spring` | The default theme; `plugins/<name>` default plugins |
| `locales/` | UI text per language (the only non-English files) |
| `guides/` | Instructions an AI reads to run a blog (served over MCP) |
| `migrations/` | Numbered D1 schema files |
| `budgets/`, `changes/` | Size-cap increases; release-note bullets (one new file each) |
| `docs/decisions/` | One file per decision, `YYYY-MM-DD-<slug>.md` |
| `tools/` | Node tests (`worker-test`, `admin-test`, ...) and helpers |
| `scripts/` | `check` (the one check), test runners, deploy and drill helpers |
| `.claude/skills/` | Repeatable workflows: `land-pr`, `ui-review`, `deploy-demo`, `release`, ... (plumblog specifics only; the generic method is linked from the `joiha-*` plugin skills) |

## Commands you will use

- `scripts/check --fast` is what the commit hook runs. `scripts/check` is CI's. Output is one
  line when green; the failing lines and log tail when red. `--verbose` streams everything;
  the full log is always `target/check.log`.
- Worktrees share the main checkout's Cargo `target/` through the untracked `.claude/worktrees/.cargo/config.toml`
  (`[build] target-dir`); scripts and JS tests resolve it with `scripts/target-dir` / `tools/target-dir.mjs`, never `./target`.
  Per-worktree scratch (admin build, worker-test output, `check.log`) stays in the worktree's `target/`.
- `cargo test -p plumblog-<crate>`; `scripts/worker-test --only=<file>`; `scripts/admin-test <file>`.

## Reading less

Find before you read: `grep -n` for the symbol, then read just that line range. Do not `cat`
whole files over 200 lines; ask a `tim-trong-code` agent for anything that spans more than 3 files.
