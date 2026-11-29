# Work log

What got done, day by day, newest first. Short: the why behind a choice belongs in the decision
log of `docs/ARCHITECTURE.md`, the detail in the PR or issue. Update it when a work session ends.

## 2026-11-30

Done:
- **Analytics, collection (part 2 of 6).** Bundled plugin `stats` (off by default) puts an
  895 B gzip beacon at the end of reader pages (Do Not Track and GPC respected by default); `POST
  /_pb/hit` is answered in `entry.mjs` without wasm or D1 and writes to Analytics Engine; the daily
  salt is an R2 object (`stats/salt/<day>`, created by a conditional put, Cache API in front),
  never in a backup. Feed GETs count readers by user agent. Bundling a plugin no longer adds D1
  reads per page (theme and plugin options are one read). Migration 0013 adds `stats_daily`.
  Open: provisioning, rollup (deletes old salts), read API, admin screen.

## 2026-11-29

Done:
- **Highlight and underline.** `==text==`, `=={green}text==`, `=={pink}text==`, `++text++`;
  editor button with three color pots, `/` menu, Shift+Mod+H and Mod+U; spring draws them flat in
  writer, hand-drawn in book and magazine. Open: `scripts/admin-dev` fails on main, its mock build
  is over the 35 KiB shell budget (37.8 KiB) before this change.
- **First production deploy done (#23 closed).** The demo at https://demo-plumblog.stevensdesk.com
  runs main. Backup (928 rows, 246 files) and a restore drill passed on a throwaway site (deleted
  after); README "deploy your own" dry read passed. Final Lighthouse, 3 runs per page: desktop 100
  on all 8 pages; mobile 100 on homes, tag and search, series 99-100, image posts 94-98 (#175);
  a11y and best practices 100; CLS at most 0.005; observed LCP 0.34-0.78 s.
- **Default theme renamed `minimal` -> `spring` (#184).** Migration 0009 copies saved options; the
  demo kept its colours, checked before and after the deploy.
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
  - Own-width size for small originals (#174); in-browser AVIF done (#13 closed).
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
  - Flaky route tests fixed (#171); load-proof timing test (#176, #119 closed).
  - `main` is branch-protected: PRs need a green `check`.
- **Docs.**
  - README, guides and GitHub About rewritten, plain and honest (#178).
  - AGENTS.md: public repo, demo and landing rules; this work log (#185).
  - Skills `deploy-demo`, `reader-lighthouse` (#177), `throwaway-site`, `land-pr` (#182);
    `scripts/drill-teardown` refuses non-drill names and non-loopback API overrides (#183).
- **Public repo hygiene.** No secret locations in the repo, PRs or issues; 23 old texts scrubbed.

In progress:
- Day-long cron check on the demo (ends about 22:00 UTC); summary goes in the next entry.

Open:
- #179 comments can't be approved (bug).
- #180 webhooks can't be created.
- #181 restore doesn't bring back media.
- #168 lower the CI test cap once shard times settle.
- #160 MathML DOM size (optional).
- README: say that a site folder outside the repo deploys with `--bundle`.
- Logo and social preview image: the owner is making them; then README screenshots and a small
  "how it runs" diagram.
