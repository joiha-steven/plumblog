# A merge queue so only a tested tree lands on main (issue #602)

Status: Accepted

Decided 2026-12-09 by the owner: **status quo** (option 3). No merge queue and no strict protection; settings stay as they are (`check` and `fresh` required, strict off). The options below are kept as the record, and as the way back if main breaks often.

Context: `check` tests a PR merged with the main it started from; `fresh` re-runs only text and
path rules. Two PRs green alone can break main together (#586 and #582, fixed by #591).

Findings (2026-12-09):
- GitHub's merge queue is for public repos **owned by an organization** (GitHub Docs, "Managing a merge
  queue"). This repo is owned by a user account (`joiha-steven`), which belongs to no organization, so the
  queue cannot be turned on until the repo is transferred to one.
- The fallback, "require branches to be up to date" (strict), works now. Cost, an approximation: for the
  last 62 merged PRs (`gh run list -w check -L 300` and `gh pr list --state merged -L 300`, 2026-12-01..09)
  a merge landed after the PR's last green run started 1.1 times per PR on average (median 1, worst 8).
  That counts main moves, not reruns: one `update-branch` covers several. Strict's real cost is update,
  then re-run (14.5 min median, 19 p90), then main moves again. At about 40 merges a day (2.5 an hour) a
  15-minute run is overtaken about half the time, so roughly 1.5 to 2 runs per PR, about 35 to 50 extra
  full `check` runs a day. On a 69-merge day (4 an hour) it is 100 or more, and merges queue behind
  the 4 an hour ceiling that serial runs allow. Every update is also a session turn, because auto-merge
  does not update a stale branch.
- The queue costs 0.5 to 1 `check` run per merge (groups of up to 5), and no session turns.

Options:
1. **Recommended: transfer the repo to a (free) organization and add a merge-queue ruleset** with `check`
   and `fresh` required. Transfer cost: `joiha-steven/plumblog` is hard-coded in `crates/cli/src/release/fetch.rs`,
   `crates/worker/js/update-fetch.mjs` (already shipped in deployed Workers, which would depend on GitHub's
   redirect from the old name), the Deploy button in `README.md`, `release.yml`, `docs/install.md`, the admin
   update screens and `tools/update-counter`; local remotes and Actions secrets move with the repo.
2. **Now, no move: strict.** Cheaper to adopt, costlier to run (above).
3. Status quo plus a "main red" fixup PR at once (what #591 did).

Settings (the owner applies them; the workflows already answer `merge_group`, harmless without a queue):
- Strict on: `gh api -X PATCH repos/joiha-steven/plumblog/branches/main/protection/required_status_checks -F strict=true`
  Roll back: the same with `-F strict=false`. Today: strict false, contexts `check` and `fresh`.
- Queue, after a transfer (ORG = the new owner): create the ruleset
  `gh api -X POST repos/ORG/plumblog/rulesets --input ruleset.json` with
  `{"name":"main merge queue","target":"branch","enforcement":"active",
  "conditions":{"ref_name":{"include":["refs/heads/main"],"exclude":[]}},
  "rules":[{"type":"merge_queue","parameters":{"check_response_timeout_minutes":45,
  "grouping_strategy":"ALLGREEN","max_entries_to_build":5,"max_entries_to_merge":5,
  "merge_method":"MERGE","min_entries_to_merge":1,"min_entries_to_merge_wait_minutes":1}},
  {"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,
  "required_status_checks":[{"context":"check"},{"context":"fresh"}]}}]}`.
  Roll back: `gh api repos/ORG/plumblog/rulesets` for the id, then `gh api -X DELETE repos/ORG/plumblog/rulesets/<id>`.
  Keep the classic protection.

## Playbook: main is red

Two PRs green alone can break main together. Because the owner kept the status quo, the answer is a fast fix, not a gate:

1. Open one PR titled `Main red: <what>` the moment a run on `main` fails, and tell the PM. It fixes only the failure.
2. Fix the cause: trim the text, repair the test, or revert the change that tipped it. Never raise a cap or limit to get green (a size cap moves only with a `budgets/` file and a `# why:` line when the growth is wanted, not to hide a break).
3. Every open PR goes green again by merging `main` in (never rebase or force-push); a clean merge needs no new review.
4. If the break came from two PRs together, say which, so the next one checks for the overlap (`fresh` only re-runs text and path rules).

Skills `land-pr` and `pm-review` describe both flows.
