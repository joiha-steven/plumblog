# A test file not in shards.json still runs

Status: Accepted

Every feature PR that added a worker test also edited `tools/worker-test/shards.json`, so PRs
conflicted with each other and with every rebalance. Now `shards.mjs` `shardMap` puts a file that
is not listed on the test shard (never shard 1) with the smallest total time, in name order, the
lowest number on a tie, assuming 60 s. Every CI job computes the same answer from the same
files. `shards.test.mjs` checks that the shards together run every file exactly once, listed or
not. Only `rebalance.mjs` writes `shards.json`; the PM runs it now and then.
