# The Worker wasm gzip cap grows through budgets/

Date: 2026-12-07. Approved by the owner.

Problem: the wasm gzip cap was the one gzip cap left as a hard constant. Open PRs came within about
300 B of it, and CI measures 300-800 B above local builds, so a change that fits locally can fail in
CI. Raising it meant editing a shared line in `scripts/check`.

Decision: it is the `wasm-gzip` key of `scripts/budget` (decision 2026-12-06-budget-files). The base
stays 1,572,864 B (1.5 MiB); only how it grows changes: one `budgets/` file with a `# why:` line per
PR. The 4 MiB raw cap stays a constant.
