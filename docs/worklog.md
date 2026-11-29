# Work log

What got done, day by day, newest first. Short: the why behind a choice belongs in the decision
log of `docs/ARCHITECTURE.md`, the detail in the PR or issue. Update it when a work session ends.

## 2026-11-29

Done:
- **Demo is live as production** at https://demo-plumblog.stevensdesk.com, running main.
  Backup and restore drill passed on a throwaway site (deleted after); README "deploy your own"
  dry read passed.
- **Speed.**
  - Cron gate: idle runs 1-3 ms (#157).
  - Search results cached at the edge: median 1 ms, none over 10 ms (#165).
  - Cold render stays at ~40-55 ms, recorded as a decision (#163, #124 closed).
  - Cover image loads before fonts (#173).
  - Mobile Lighthouse is 100 except the three image-heavy posts (94-98), a simulation artefact; observed LCP under 1 s (#175).
- **Images.**
  - AVIF/WebP sizes made in the browser (#142, #162).
  - `<picture>` for body images and covers (#156, #158).
  - "Make sizes" for old pictures (#164).
  - Library picker in the editor (#167).
  - Own-width size for small originals (#174).
  - Admin media tiles (#166, #172).
- **Safety.**
  - Users API guards (#139).
  - Atomic restore reset (#117).
  - Setup language fix (#127).
  - Theme tag smoke check (#118).
  - Theme push carries fonts (#153, #110 verified on a throwaway site).
- **CI and checks.**
  - Two CI shards, ~11 min (#169, #170).
  - Machine-wide check lock (#155).
  - Flaky route tests fixed (#171).
  - `main` is branch-protected: PRs need a green `check`.
- **Docs.**
  - README, guides and GitHub About rewritten, plain and honest (#178).
  - AGENTS.md: sites, secrets and how changes land.
  - Skills `deploy-demo` and `reader-lighthouse` (#177).
- **Public repo hygiene.** No secret locations in the repo, PRs or issues; 23 old texts scrubbed.

In progress:
- Final Lighthouse on the demo, then close #23 and #13.
- Load-proof timing test (#119).
- Rename the default theme `minimal` to `spring`, with an upgrade path for existing sites.
- Skills `throwaway-site` and `land-pr` (#176).

Open:
- #179 comments can't be approved (bug).
- #180 webhooks can't be created.
- #181 restore doesn't bring back media.
- #168 lower the CI test cap once shard times settle.
- #160 MathML DOM size (optional).
