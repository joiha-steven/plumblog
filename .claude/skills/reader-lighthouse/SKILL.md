---
name: reader-lighthouse
description: Measure reader pages (home, posts, tag, series, search) with Lighthouse on the public demo, mobile and desktop, and read what limits LCP. Use for any reader speed issue, before claiming "Lighthouse 100" for the reader, and for before/after numbers on a theme or render change.
---

# Reader Lighthouse on the demo

Measured this way for #23, #159, #161, #173 and #175. For the admin, use `admin-lighthouse`
(local build with a seeded session). To get a build onto the demo, use `deploy-demo`.

## Before

- **Know the version.** `curl -s -D - -o /dev/null https://demo-plumblog.stevensdesk.com/healthz | grep -i x-plumblog-version`.
  For a before/after, the two versions differ only by the change measured.
- **Quiet machine.** Do not run while a `scripts/check` is running (`ls /tmp/plumblog-check.lock`
  shows one) or while you build: CPU load moves TBT and the simulated LCP.
- **Quiet site.** Tell sessions measuring on the demo that you are running, and do not deploy
  in the middle of a batch.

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
new=$(curl -s $B/sitemap.xml | grep -o '<loc>[^<]*</loc><lastmod>[^<]*' | awk -F'[<>]' '{print $7, $3}' \
  | sort -r | awk '{print $2}' | sed "s|^$B||" | grep -v '^/$')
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

The keyless PageSpeed API (`pagespeedonline.googleapis.com/.../runPagespeed`) runs out of daily
quota quickly (429). Local Lighthouse 12 is the default; same scoring, the machine's own network:

```bash
for p in $PAGES; do
  for ff in mobile desktop; do for r in 1 2 3; do
    n=$(echo "$p" | tr '/?=' '___'); pre=""; [ $ff = desktop ] && pre="--preset=desktop"
    npx -y lighthouse@12 "$B$p" --only-categories=performance,accessibility,best-practices,seo $pre \
      --form-factor=$ff --output=json --output-path=/tmp/lh-$ff$n-$r.json --chrome-flags="--headless=new" --quiet
  done; done
done
```

About 25 s a run: run the batch in the background and wait once. Use bash for the loops.

## Read

```bash
python3 - <<'E'
import json, glob
for f in sorted(glob.glob('/tmp/lh-*.json')):
    d = json.load(open(f)); a = d['audits']; c = d['categories']
    ph = a['largest-contentful-paint-element']['details']['items']
    ph = ' '.join(f"{x['phase']}={round(x['timing'])}" for x in ph[1]['items']) if len(ph) > 1 else ''
    obs = a['metrics']['details']['items'][0]['observedLargestContentfulPaint']
    print(f[8:-5].ljust(36), ' '.join(f"{k[:4]}={round(v['score']*100)}" for k, v in c.items()),
          'LCP', round(a['largest-contentful-paint']['numericValue']), 'obs', obs,
          'CLS', a['cumulative-layout-shift']['numericValue'], ph)
E
```

- **LCP phases** (`largest-contentful-paint-element`, second item):
  - TTFB: the Worker and the edge.
  - Load delay: the gap before the LCP request starts. Check its position in `network-requests`.
  - Load time: the image's bytes.
  - Render delay: fonts or main-thread work. A text LCP always shows it, because Lantern counts the font swap.
- **Simulated vs observed.** The score uses Lantern's simulated LCP (1.6 Mbps, 150 ms RTT, 4x
  CPU). `observedLargestContentfulPaint` is what this run really saw. Report both.
- `network-requests` gives the start, end, priority and size per request. Check that the cover is
  the first request after the document, and what loads at the same time.
- Audits worth reading on a dip: `uses-responsive-images`, `modern-image-formats`,
  `image-size-responsive` (best-practices), `render-blocking-insight`, `dom-size`.

## Known results (2026-11-29, main 694d043)

- Desktop: perf 100 on all 8 pages. a11y 100 everywhere. CLS 0 everywhere.
- Mobile: 100 on the homes, list pages and search.
- Mobile, image-heavy posts: 94-98. This is a Lantern bandwidth-sharing artefact (decision log, #175).
  - The cover is already the first request (#173), and observed LCP is 0.4-1.0 s.
  - Preloading fewer fonts was measured and changed nothing.
  - Do not chase it without new evidence; the revisit triggers are in #175.

## Report

For each page: the 3 scores, the simulated LCP, the observed LCP, and CLS (it must be 0). For a
change, a before/after table on the same pages. Name the demo version ids and say "local
Lighthouse 12" when PSI was not used.
