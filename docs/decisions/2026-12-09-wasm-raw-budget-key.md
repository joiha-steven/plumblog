# The Worker wasm raw cap grows through budgets/

Date: 2026-12-09.

Context: main's raw wasm was 1,062 B under the fixed 4 MiB cap, so every PR that added code failed
`worker wasm raw ... > budget 4194304` and had no way to raise it (decision 2026-12-07-wasm-cap-budget
did this for gzip only).

Decision: raw is the `wasm-raw` key of `scripts/budget`, handled exactly like `wasm-gzip`. The base
stays 4 MiB; growth is one `budgets/` line with a `# why:`; a failure prints the line to add.

Rejected:
- Raising the base: AGENTS.md forbids editing a base number.
- Blocking PRs until removals land: stalls all work on one unrelated cleanup.
