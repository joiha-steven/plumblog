---
name: reader-lighthouse
description: Measure reader pages (home, posts, tag, series, search) with Lighthouse on the public demo, mobile and desktop, and read what limits LCP. Use for any reader speed issue, before claiming "Lighthouse 100" for the reader, and for before/after numbers on a theme or render change.
---

# Reader Lighthouse on the demo

Generic method (quiet machine, same version, 3 runs per form factor, medians, LCP phases,
simulated vs observed, traps): skill `joiha-dev:web-perf`. This file adds the demo, the page pick
and what is already known. For the admin, use `admin-lighthouse`; to get a build onto the demo,
`deploy-demo`.

## Before

- Version: `curl -s -D - -o /dev/null https://demo-plumblog.stevensdesk.com/healthz | grep -i x-plumblog-version`.
- Quiet machine: no `scripts/check` running (`ls /tmp/plumblog-check.lock`) and no build.
- Quiet site: tell sessions measuring on the demo that you are running; no deploy mid-batch.

## Pages

The demo's content changes, so pick pages by role from the live site, never by a fixed list:

| Role | Why | Pick |
|---|---|---|
| home | text LCP | `/` |
| long post with images | LCP is the cover | most `<img` (at least 1) among all posts, newest first |
| post with code | code blocks, highlighting | first with a `<pre` among all posts, newest first |
| a tag, a series | list pages | first link on `/tag` and `/series` |
| search | SEO 66 is the intended `noindex` | `/search?q=<a word of a title>` |

Newest = by `<lastmod>` in `/sitemap.xml`. This sets `$PAGES` (one path per line):

```bash
B=https://demo-plumblog.stevensdesk.com
new=$(curl -s $B/sitemap.xml | grep -o '<loc>[^<]*</loc><lastmod>[^<]*' | sed -E 's|<loc>([^<]*)</loc><lastmod>(.*)|\2 \1|' \
  | sort -r | sed 's|^[^ ]* ||' | sed "s|^$B||" | grep -v '^/$')
long=; most=0; code=
for p in $new; do h=$(curl -s "$B$p"); n=$(grep -o '<img' <<<"$h" | wc -l)
  [ "$n" -gt "$most" ] && most=$n && long=$p; [ -z "$code" ] && grep -q '<pre' <<<"$h" && code=$p; done
tag=$(curl -s $B/tag | grep -o 'href="/tag/[^"]*' | head -1 | cut -c7-)
series=$(curl -s $B/series | grep -o 'href="/series/[^"]*' | head -1 | cut -c7-)
word=$(echo "$new" | head -1 | grep -oE '[a-z]{4,}' | head -1)
PAGES=$(printf '%s\n' / "$long" "$code" "$tag" "$series" "/search?q=$word" | grep .); echo "$PAGES"
```

If a role has no page on the demo, say so in the report instead of substituting one silently.

## Run

```bash
args=(); for p in $PAGES; do args+=(--url "$B$p"); done
node <web-perf skill dir>/scripts/lh-run.mjs "${args[@]}" --categories performance,accessibility,best-practices,seo
```

About 25 s a run: run the batch in the background and wait once. `lh-run.mjs` keeps no raw
report and no observed LCP; for a page that dips, run it by hand
(`npx -y lighthouse@12 "$B$p" --output=json --output-path=/tmp/lh-<name>.json`, add
`--preset=desktop` for desktop) and print phases and observed LCP:

```bash
python3 - <<'X'
import json, glob
for f in sorted(glob.glob('/tmp/lh-*.json')):
    d = json.load(open(f)); a = d['audits']
    ph = a['largest-contentful-paint-element']['details']['items']
    ph = ' '.join(f"{x['phase']}={round(x['timing'])}" for x in ph[1]['items']) if len(ph) > 1 else ''
    obs = a['metrics']['details']['items'][0]['observedLargestContentfulPaint']
    print(f[8:-5].ljust(36), 'LCP', round(a['largest-contentful-paint']['numericValue']), 'obs', obs, ph)
X
```

## Known results (2026-11-29, main 694d043)

- Desktop: perf 100 on all 8 pages. a11y 100 everywhere. CLS 0 everywhere.
- Mobile: 100 on the homes, list pages and search.
- Mobile, image-heavy posts: 94-98. This is a Lantern bandwidth-sharing artefact (decision log, #175).
  - The cover is already the first request (#173), and observed LCP is 0.4-1.0 s.
  - Preloading fewer fonts was measured and changed nothing.
  - Do not chase it without new evidence; the revisit triggers are in #175.

## Report

As in `joiha-dev:web-perf`, plus the demo version ids.
