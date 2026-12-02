# Admin: one budget for everything a cold editor open downloads

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Budgets.

**Decision.** `scripts/admin-build` fails when a cold open of the editor downloads more than
179,200 bytes gzip: the shell (with its core text), the editor entry and every chunk it imports
statically, the stylesheet, and the largest editor text area. Measured 172,452 when set.

**Why.**
- The editor shares chunks with the shell, so the per-chunk line (110 KB) no longer bounded what
  the editor costs. The total grew 0.5-1 KB with each editor PR (#308, #309, tables) and nothing
  would have stopped it.
- The ~6.7 KB margin covers the planned editor work (fading marks, focus and phone fixes,
  outline). Raising it is a decision of its own, in the PR that needs it.

**Not chosen.** Measuring in Lighthouse only: it moves with the network model and machine load,
while byte counts are stable and checked on every build.
