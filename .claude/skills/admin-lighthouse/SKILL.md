---
name: admin-lighthouse
description: Measure the admin's Lighthouse performance (mobile and desktop) on the real build with a signed-in session. Use for any admin load-speed issue or before claiming "Lighthouse 100" for the admin.
---

# Admin Lighthouse on the real build

Measured this way in #84, #91 and #85. Run everything from the repo (or worktree) root.
Never use `scripts/worker-test --serve` for this: it serves the MOCK admin build.

## 1. Build and serve the real Worker

```sh
scripts/admin-build                              # real client -> target/admin (+ target/admin.preload)
wb=$(scripts/worker-build); T=$(scripts/target-dir); export PLUMBLOG_ADMIN_PRELOAD=$PWD/target/admin.preload
(cd crates/worker && "$wb" --release --no-opt --out-dir ../../target/worker-dev \
  -- --features contract-tests --target-dir $T/contract-tests)
scripts/worker-entry target/worker-dev           # wrangler.dev.toml's main is entry.mjs
scripts/assemble-assets target/worker-dev/assets target/admin   # real admin, not admin-dev
tools/node_modules/.bin/wrangler d1 migrations apply DB --local --config tools/wrangler.dev.toml --persist-to target/worker-dev/state
nohup tools/node_modules/.bin/wrangler dev --config tools/wrangler.dev.toml \
  --persist-to target/worker-dev/state --ip 127.0.0.1 --port 8790 > /tmp/wr.log 2>&1 &
timeout 90 bash -c 'until curl -s localhost:8790/healthz >/dev/null; do sleep 2; done'
```

Forgetting `PLUMBLOG_ADMIN_PRELOAD` silently drops the shell's modulepreload links (score 99).
After any Rust or admin change, rebuild all steps and restart wrangler.

## 2. Owner, session cookie, about 26 posts

Setup needs a setup code and a client-stretched password, so instead insert the owner and a
session straight into the local D1, then create posts through the API with that cookie.
The cookie is `__Host-plumblog_session=<43 chars>`; D1 stores its SHA-256.

```js
// seed.mjs: node seed.mjs   (cwd = repo root)
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
const tok = "A".repeat(43), T = Date.now();
const h = createHash("sha256").update(tok).digest("hex");
const sql = `INSERT OR REPLACE INTO settings (key,value_json,updated_at) VALUES ('site_id','"perf-site"',${T});
INSERT OR REPLACE INTO users (id,login,slug,display_name,role,password_hash,disabled_at,created_at,updated_at) VALUES (1,'Owner','owner','Owner','owner','p1$1000$AAAA$AAAA',NULL,${T},${T});
INSERT OR REPLACE INTO sessions (token_hash,user_id,created_at,expires_at) VALUES ('${h}',1,${T},${T + 29 * 864e5});`;
execFileSync("tools/node_modules/.bin/wrangler", ["d1","execute","DB","--local","--config","tools/wrangler.dev.toml","--persist-to","target/worker-dev/state","--command",sql.replace(/\n/g," ")], {stdio:"inherit"});
const base = "http://127.0.0.1:8790", hd = { cookie: `__Host-plumblog_session=${tok}`, "content-type": "application/json", origin: base };
const words = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor".split(" ");
for (let i = 1; i <= 26; i++) {
  const markdown = Array.from({ length: 60 }, (_, j) => words[(i + j) % words.length]).join(" ") + ".";
  const r = await fetch(base + "/api/v1/posts", { method: "POST", headers: hd,
    body: JSON.stringify({ lang: "en", slug: `perf-post-${i}`, title: `Perf post number ${i}`, markdown, kind: i % 5 === 0 ? "page" : "post" }) });
  if (!r.ok) { console.log(i, r.status, await r.text()); break; }
  if (i % 3 === 0) { const p = await r.json();   // every third one published, the rest drafts
    await fetch(`${base}/api/v1/posts/${p.id}`, { method: "PATCH", headers: hd, body: JSON.stringify({ expected_version: p.version, status: "published" }) }); }
}
```

Check: `curl -H "cookie: __Host-plumblog_session=AAAA...(43 A)" "localhost:8790/api/v1/posts?limit=3"`.

## 3. Run Lighthouse

Generic method (3 runs per form factor, medians, reading LCP phases, traps): skill
`joiha-dev:web-perf`. Its `scripts/lh-run.mjs` runs offline on the cached npx binary:

```sh
export LIGHTHOUSE_BIN=$(ls ~/.npm/_npx/*/node_modules/.bin/lighthouse | head -1)
B=http://127.0.0.1:8790
node <web-perf skill dir>/scripts/lh-run.mjs --header "Cookie: __Host-plumblog_session=$(printf 'A%.0s' {1..43})" \
  --url $B/admin/ --url $B/admin/pages --url "$B/admin/?status=draft" --url $B/admin/posts/1
```

Those four pages, both mobile and desktop, never desktop on `/admin/` alone. Roughly 25 s per
run: run the batch in the background and wait once. Use bash, not zsh, for loops.
`lh-run.mjs` deletes the raw reports; to read `network-requests` or the LCP element, run one page
by hand with `$LIGHTHOUSE_BIN <url> --output=json --output-path=/tmp/lh.json --extra-headers=...`.

## 4. Report

A before/after table per page (CLS must be 0); take "before" on main with the same seed. Biggest
win so far: removing 60 KB of unused font preloads moved LCP 1.8 s to 1.2 s.

## Admin findings and traps

- General depends on the machine's time zone: an alias such as `Asia/Saigon` takes a second
  lookup. Measure also with `TZ=America/New_York` before the Lighthouse command.
- SEO shows 54 by design (`noindex` on the admin).
- One request wave matters: the first wave is css, `app.js` (the static chunks merged by
  `tools/admin-merge.mjs` since #229), the locale and the icons. Each extra early request can
  cost a wave: preloading a screen's chunk from the Worker made People 100 -> 99 (#229), and
  starting a screen's reads at boot (`startEarly`) made Settings 0.2 s slower. Measure each.
- Lantern counts every request that ends before the observed LCP (about 150 ms real), so work a
  screen starts right after its first paint (chips, zone, counts) still costs; `afterPaint`
  (ui.ts) moves it behind the LCP.
- The core locale chunk `i18n/<lang>.js` is modulepreloaded from the HTML head (`admin.rs`); its
  cost was size, not discovery (13.4 KB gzip set a ~1.36 s LCP floor, #229). It is now ~2.3 KB
  and each lazy screen loads its area file `i18n/<lang>/<area>-<hash>.js` beside its chunk
  (`loadArea`). Posts/Pages/Drafts add no request.
- A chunk on the LCP path over 3 TCP segments (4380 B with 6 requests active) costs one more
  150 ms round trip. Transfer = gzip + ~250 B of headers, so the real gzip limit is ~4130 B
  (`scripts/admin-build` warns). Appearance's options chunk (4.5 KB) sat over it (LCP 1.54 s);
  People's (3.5 KB) did not (1.40 s). Check `transferSize` of the last request before LCP.
- The editor page (`/admin/posts/<id>`, `vi`) has a cliff at `app.js` ~21,900 B transferred
  (gzip + ~450 B of headers): past it the shell ends one round trip later (+150 ms LCP, #587),
  because the preloaded fonts share the bandwidth.
- To see or test a threshold: run Lighthouse with `-G` (artifacts in `latest-run/`), load them
  with `LanternLargestContentfulPaint` (`computed/metrics/lantern-largest-contentful-paint.js`),
  print `nodeTimings`, or edit one request's `encodedDataLength` in the devtools log; 5 runs per
  side, medians.
- A Settings section whose chunk and first API read start only after the Settings chunk runs
  adds 155 ms per hop: start both from `main.ts` with `me`, as People and Webhooks do (#223).
- Editor FCP is noisy (1.1 s or 2.2 s between identical runs); judge it over 3+ runs.
- Shut the server down by the PID you started (`kill $!` right after the `&`), never a
  `pgrep`/`pkill` pattern: other sessions run the same command line.
