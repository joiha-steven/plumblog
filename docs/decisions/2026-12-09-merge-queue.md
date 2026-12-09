# A merge queue so only a tested tree lands on main (issue #602)

Context: `check` tests a PR merged with the main it started from; `fresh` re-runs only text and
path rules. Two PRs green alone can break main together (#586 and #582, fixed by #591).

Findings (2026-12-09):
- GitHub's merge queue is for public repos **owned by an organization** (GitHub Docs, "Managing a merge
  queue"). This repo is owned by a user account (`joiha-steven`), which has no organizations, so the queue
  cannot be turned on here until the repo is transferred to an organization.
- The fallback, "require branches to be up to date" (strict), is available now. Measured on the last
  62 merged PRs: a merge landed after the PR's last green run started 1.1 times per PR on average
  (median 1, worst 8). At about 40 PRs a day that is about 45 extra full `check` runs (14.5 min median,
  19 min p90, six shards plus WebKit) and about 45 extra "merge main and push" turns by a session, because
  auto-merge does not update a stale branch. The queue costs 0.5 to 1 run per merge (groups of up to 5)
  and no session turns.

Decision: move the repo to a GitHub organization (a free one) and turn on a merge queue ruleset with
`check` and `fresh` required. Until then, apply strict on branch protection. The workflows already
answer `merge_group` (`check.yml`, `fresh.yml`); both are harmless without a queue. Skills `land-pr` and
`pm-review` describe both flows. The owner applies the settings (commands in the PR for #602).
