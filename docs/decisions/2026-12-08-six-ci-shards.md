# Six CI jobs: five Worker test shards

`check` ran five jobs: shard 1 (the rest of `scripts/check`, then `scripts/perf`) and four Worker
test shards. On 2026-12-07 shard 4 took 530 s of its 600 s cap on main (a stale `shards.json`
gave it 1582 s of files against 1204 s on shards 2 and 3), and PR runs on a ~10% slower runner
hit the cap and failed twice on #496 alone.

The Worker test files now sum to ~5280 s, run 3 at a time per shard (4-core runners). Even
rebalanced, four test shards would sit at ~444 s, 74% of the cap, and past 80% on a slow runner.
Five sit at ~353 s, except the shard holding `migrations.test.mjs`: that one file takes 405 s, so
its shard can be no faster (67%; why it is so slow is its own issue).

`shards.test.mjs` now checks what matters, each test shard's wall time as `run.mjs` runs it
(`rebalance.mjs` `wallTime`: longest first, 3 slots), against 75% of the cap. It used to check
only that the shards' summed times were within 10% of each other. Packing by wall time instead of
sums was tried and came within 6 s, so `rebalance.mjs` keeps sums. It takes `--shards <n>` to
change the job count with the workflow. Public-repo runners are free, so the extra job costs
parallel minutes only.
