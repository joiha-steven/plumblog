---
name: throwaway-site
description: Make a disposable plumblog site on Cloudflare for a drill (theme push, restore, deploy or rollback check), run the test, then delete the Worker, D1, R2, Turnstile widget and folder and verify each is gone. Use whenever a check needs a real Cloudflare site other than the demo.
---

# Throwaway site on Cloudflare

Used for theme-push, restore and interrupted-deploy drills. It creates billable resources on
the owner's account: get the owner's OK first (a PM-relayed approval counts). Never point anything at the demo (`plumblog-test`,
demo-plumblog.stevensdesk.com), not even a read; it is someone else's measurement target.

## 1. Build what you deploy

From the repo (or worktree) root:

```sh
scripts/build-bundle "$SCRATCH/bundle"         # worker + assets + migrations, as a release ships
cargo build --release -p plumblog-cli          # $(scripts/target-dir)/release/blog
```

A source-built `blog` refuses to deploy without `--bundle <dir>` (`release.dev_build`).

## 2. Create the site

Name it `plumblog-drill-<topic>` (lowercase, unique). `scripts/drill-teardown` refuses any other name.
Export CLOUDFLARE_API_TOKEN from the owner's secret store; never print it. Use an empty folder
outside the repo: `blog setup` writes `site.local.toml` and prints the owner's one-time setup
code, so send its output to a file and never paste it.

```sh
mkdir "$SCRATCH/site" && cd "$SCRATCH/site"
B=$(<repo>/scripts/target-dir)/release/blog
$B setup --name plumblog-drill-<topic> --lang en > setup.log 2>&1
$B deploy --bundle "$SCRATCH/bundle" > deploy.log 2>&1; grep -E "Smoke|Deployed" deploy.log
```

No `--domain`: the site lives at `https://plumblog-drill-<topic>.<subdomain>.workers.dev`
(printed as "Site address"). Setup creates:
- D1 `plumblog-drill-<topic>`;
- R2 `plumblog-drill-<topic>-media`;
- the Worker (workers.dev on) and its secrets, and the plugin Worker and D1 `<name>-jobs`;
- the Turnstile widget `plumblog-plumblog-drill-<topic>`.

## 3. Run the drill

Run `blog` commands from the site folder. Watch the Worker while you test:

```sh
<repo>/tools/node_modules/.bin/wrangler tail plumblog-drill-<topic> --format json > tail.jsonl &
```

Then check logs (`theme.*`, `deploy.*` lines), outcomes and `cpuTime` in `tail.jsonl`.
Read the page itself (`curl -s <site>/ | grep ...`), not just the smoke line. Send
requests with a generic User-Agent (`-A plumblog-drill`) and no personal data.

Theme push (#110):
1. `$B theme new demo-theme`, then edit it.
2. `$B theme check demo-theme`.
3. `$B theme push demo-theme --bundle "$SCRATCH/bundle"`.
4. Look for `theme.pushed_loaded` in the tail, and the edited value in the page's inlined CSS.
5. `$B theme rollback`.

Trap: to change the accent, edit the `[options.accent]` default. It overrides `[colors.*] accent`.

Restore (code-1's drill):
1. `$B restore <backup.sql> --yes --allow-other-site --bundle "$SCRATCH/bundle"`. It took about 7 s for 928 rows. It resets sign-in data and tokens to the backup.
2. Media: `$B restore --media --from <old-folder>/backups --yes` (byte-checked, re-run safe); no failed object.
3. Compare with the source on the same URLs: status, `<title>`, a shasum of `<main>` with hosts stripped, and media answering 200.

Interrupted deploy (#650; local test deploy/interrupted.rs): add a migration, cut `$B deploy` after it
applied: the old version must still answer 200; re-run finishes, applies nothing twice. Same for cron.

Analytics salt (#233; local R2 is miniflare, so these are proved only here):
1. With the Worker's R2 binding (a throwaway route or `wrangler r2 object put` cannot send it), put
   `stats/salt/<today>` twice with `onlyIf: new Headers({"if-none-match": "*"})`: the first returns
   an object, the second must return null and leave the first's bytes in place.
2. Put with `onlyIf: {etagMatches: <old etag>}` after the object changed: must return null.
3. Enable the `stats` plugin, `blog deploy` (STATS is bound only while it is on), open a post, then check the tail: no `stats.import_failed`, and
   the hit was written (`blog stats` or the Analytics Engine SQL API). This proves the deployed
   `stats.mjs` module part loads by `import()` on real Cloudflare.
4. Deploy with the plugin on binds STATS on real Cloudflare (dataset `plumblog_<site_id>` = Worker's `PLUMBLOG_SITE_ID`, after the first hit); `blog stats connect` with a read-only token (Account Analytics Read only) answers 200.
5. A token with Workers Scripts Edit but no Account Analytics Read: `blog stats connect` shows the permission message (note 401 vs 403 on the real SQL API); and on an account that has never used Analytics Engine, `blog deploy` accepts the `analytics_engine` binding.

Plugin markers (#233; the fake only follows the docs):
1. List markers with more than one page on real R2: put 1,001 objects `plugins/on/drill-<n>`
   (`wrangler r2 object put ... --remote`), run `$B deploy`, then check that every one is gone
   and only enabled plugins keep a marker. Note whether the last page carried a `cursor`.

D1 daily limit (#252, not done yet): once, capture D1's real "daily row read/write limit" error
text and HTTP status (e.g. fill the Free quota on the drill site), and update the matcher
`d1::daily_limit` and its test if the text differs from the documented one.

Keep logs worth keeping where the owner keeps measurements, never in the repo, and never name that place in the repo, a PR or an issue.

## 4. Delete everything and verify

From the repo root, with CLOUDFLARE_API_TOKEN exported:

```sh
scripts/drill-teardown plumblog-drill-<topic>
```

It names the account it works in, and refuses to run if the token sees more than one account
and `CLOUDFLARE_ACCOUNT_ID` is unset. It does the following:
1. Empties R2 through the REST API (the page store adds objects of its own) and deletes the bucket.
   A pass that deletes nothing stops with `LEFT: R2 objects ...`.
2. Deletes the Worker, D1, the Turnstile widget and the API tokens named `plumblog <name> ...` or `<name> ...` (name a token you make for a drill so; a token that cannot list them prints `skipped:`).
3. Prints `gone:` or `LEFT:` for each one, and exits 1 if anything is left.

A KV "Authentication error [code: 10000]" from `wrangler delete` is harmless. If any line reads
`LEFT:`, fix the cause and run the script again; it is safe to repeat.

Then:
- `curl -s -o /dev/null -w '%{http_code}' <site>/` should give 404;
- `rm -rf "$SCRATCH/site"` (it holds the setup code).

Record in the issue:
- what ran, with version ids;
- what the page showed;
- every `gone:` line.
